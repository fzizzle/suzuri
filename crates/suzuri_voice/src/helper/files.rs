use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use futures::{
    AsyncReadExt as _,
    channel::mpsc::UnboundedSender,
    future::{self, Either},
};
use gpui::{BackgroundExecutor, FutureExt as _, Task};
use http_client::{
    AsyncBody, Builder, HttpClient, HttpRequestExt as _, RedirectPolicy, StatusCode,
    http::header::{CONTENT_RANGE, RANGE},
};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use suzuri_voice_helper::protocol::{EndpointConfig, Language, Start, VoiceFile};
use util::ResultExt as _;

/// The one list of what the speech program needs. The builds on GitHub read
/// it too, and another voice is another entry here and nothing else.
const LIST: &str = include_str!("speech_files.json");
/// The threads of the recogniser and of the voice, which never work together.
const THREADS: u32 = 2;
/// In bytes. A disk without this much room besides the files would soon keep no
/// note either.
const ROOM_TO_LEAVE: u64 = 100_000_000;
const READ_AT_ONCE: usize = 64 * 1024;
const REPORT_EVERY: Duration = Duration::from_millis(100);
/// The client of the app has no limit for a server that says nothing.
const SILENCE: Duration = Duration::from_secs(30);
const PAUSES: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
];

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SpeechFile {
    pub name: String,
    #[serde(flatten)]
    pub purpose: Purpose,
    /// Names a fixed version, so that the file can never change.
    pub url: String,
    pub bytes: u64,
    /// In small hexadecimal digits.
    pub sha256: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(tag = "purpose", rename_all = "snake_case")]
pub enum Purpose {
    Recogniser,
    Activity,
    LanguageGuess,
    Voice {
        language: Language,
        /// Brings the voice to -20 LUFS.
        gain_decibels: f32,
    },
    VoiceConfig {
        language: Language,
    },
    /// Where the voice comes from and under which license.
    VoiceCard {
        language: Language,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesState {
    Ready,
    /// In bytes. What an earlier download left behind counts.
    Missing {
        have: u64,
        of: u64,
    },
}

/// In bytes, over all files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub done: u64,
    pub of: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadProblem {
    Offline,
    NoSpace {
        /// How much room is needed, with `ROOM_TO_LEAVE`.
        bytes: u64,
    },
    /// What came is not what the list promises, twice.
    Damaged {
        name: String,
    },
    Refused {
        status: u16,
    },
    Disk(String),
}

impl From<io::Error> for DownloadProblem {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::NoSpace { bytes: 0 },
            _ => Self::Disk(error.to_string()),
        }
    }
}

/// The models on this computer. A file without ".part" in its name has been
/// checked in full, so later only its size is looked at.
#[derive(Clone, Debug)]
pub struct SpeechFiles {
    folder: PathBuf,
    list: Arc<[SpeechFile]>,
}

impl SpeechFiles {
    pub fn installed() -> Self {
        let list = serde_json::from_str(LIST)
            .context("the list of the speech files")
            .log_err()
            .unwrap_or_default();
        Self::at(paths::data_dir().join("speech"), list)
    }

    pub fn at(folder: PathBuf, list: Vec<SpeechFile>) -> Self {
        Self {
            folder,
            list: list.into(),
        }
    }

    /// Of all files together, in bytes.
    pub fn size(&self) -> u64 {
        self.list.iter().map(|file| file.bytes).sum()
    }

    /// Looks at the disk, so call it in the background.
    pub fn state(&self) -> FilesState {
        let have = self.list.iter().map(|file| self.have(file)).sum();
        if !self.list.is_empty() && self.list.iter().all(|file| self.is_there(file)) {
            FilesState::Ready
        } else {
            FilesState::Missing {
                have,
                of: self.size(),
            }
        }
    }

    pub fn start_message(&self, language: Language) -> Start {
        let path = |wanted: &dyn Fn(Purpose) -> bool| {
            self.list
                .iter()
                .find(|file| wanted(file.purpose))
                .map(|file| self.path(file))
        };
        let voices = self
            .list
            .iter()
            .filter_map(|file| {
                let Purpose::Voice {
                    language,
                    gain_decibels,
                } = file.purpose
                else {
                    return None;
                };
                Some(VoiceFile {
                    language,
                    model: self.path(file),
                    config: path(&|purpose| purpose == Purpose::VoiceConfig { language })?,
                    gain_decibels,
                })
            })
            .collect();
        Start {
            recogniser: path(&|purpose| purpose == Purpose::Recogniser).unwrap_or_default(),
            activity: path(&|purpose| purpose == Purpose::Activity).unwrap_or_default(),
            language_guess: path(&|purpose| purpose == Purpose::LanguageGuess),
            voices,
            language,
            endpoint: EndpointConfig::default(),
            threads: THREADS,
        }
    }

    /// Fetches what is missing. Dropping the task stops it, and the next call
    /// goes on from there.
    pub fn download(
        &self,
        http: Arc<dyn HttpClient>,
        progress: UnboundedSender<Progress>,
        executor: &BackgroundExecutor,
    ) -> Task<Result<(), DownloadProblem>> {
        let files = self.clone();
        let executor_in_task = executor.clone();
        executor.spawn(async move {
            fs::create_dir_all(&files.folder)?;
            let bytes = files.missing() + ROOM_TO_LEAVE;
            if bytes > ROOM_TO_LEAVE && room_in(&files.folder).is_some_and(|room| room < bytes) {
                return Err(DownloadProblem::NoSpace { bytes });
            }
            let have = files
                .list
                .iter()
                .map(|file| files.have(file))
                .collect::<Vec<_>>();
            let mut download = Download {
                http,
                executor: executor_in_task,
                progress,
                others: have.iter().sum(),
                of: files.size(),
                reported: None,
            };
            for (file, have) in files.list.iter().zip(have) {
                download.others -= have;
                if !files.is_there(file) {
                    let fetched = download.fetch(&files, file).await;
                    fetched.map_err(|problem| files.give_room_back(file, problem))?;
                }
                download.others += file.bytes;
            }
            download.report_now(0);
            Ok(())
        })
    }

    /// Removes every file whose content is not what the list says, and names
    /// them. For when the speech program cannot start.
    pub fn discard_damaged(
        &self,
        executor: &BackgroundExecutor,
    ) -> Task<anyhow::Result<Vec<String>>> {
        let files = self.clone();
        executor.spawn(async move {
            let mut damaged = Vec::new();
            for file in files.list.iter() {
                let path = files.path(file);
                let mut opened = match File::open(&path) {
                    Ok(opened) => opened,
                    Err(error) if error.kind() == ErrorKind::NotFound => continue,
                    Err(error) => return Err(error).context(file.name.clone()),
                };
                let (hasher, _) = hash(&mut opened).await.context(file.name.clone())?;
                if !matches(hasher, file) {
                    fs::remove_file(&path).context(file.name.clone())?;
                    damaged.push(file.name.clone());
                }
            }
            Ok(damaged)
        })
    }

    fn path(&self, file: &SpeechFile) -> PathBuf {
        self.folder.join(&file.name)
    }

    fn part_path(&self, file: &SpeechFile) -> PathBuf {
        self.folder.join(format!("{}.part", file.name))
    }

    fn is_there(&self, file: &SpeechFile) -> bool {
        size_of(&self.path(file)) == Some(file.bytes)
    }

    fn missing(&self) -> u64 {
        let missing = |file: &SpeechFile| file.bytes - self.have(file);
        self.list.iter().map(missing).sum()
    }

    /// On a full disk no note could be saved. So what has come of the file goes.
    fn give_room_back(&self, file: &SpeechFile, problem: DownloadProblem) -> DownloadProblem {
        if !matches!(problem, DownloadProblem::NoSpace { .. }) {
            return problem;
        }
        fs::remove_file(self.part_path(file)).log_err();
        DownloadProblem::NoSpace {
            bytes: self.missing() + ROOM_TO_LEAVE,
        }
    }

    fn have(&self, file: &SpeechFile) -> u64 {
        if self.is_there(file) {
            file.bytes
        } else {
            size_of(&self.part_path(file))
                .unwrap_or_default()
                .min(file.bytes)
        }
    }
}

/// How much can still be written there, in bytes, if that can be known.
#[cfg(unix)]
fn room_in(folder: &Path) -> Option<u64> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt as _};

    let folder = CString::new(folder.as_os_str().as_bytes()).ok()?;
    // SAFETY: zeros are a valid `statvfs`, which holds only numbers.
    let mut disk: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the length of the call.
    if unsafe { libc::statvfs(folder.as_ptr(), &mut disk) } != 0 {
        return None;
    }
    // The numbers are not equally long everywhere.
    #[allow(clippy::unnecessary_cast)]
    Some(disk.f_bavail as u64 * disk.f_frsize as u64)
}

#[cfg(not(unix))]
fn room_in(_: &Path) -> Option<u64> {
    None
}

fn size_of(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .ok()
        .filter(|metadata| metadata.is_file())
        .map(|metadata| metadata.len())
}

/// Of what is left to read. Also says how long that was.
async fn hash(file: &mut File) -> io::Result<(Sha256, u64)> {
    let mut hasher = Sha256::new();
    let mut length = 0;
    let mut buffer = vec![0; READ_AT_ONCE];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok((hasher, length));
        }
        hasher.update(&buffer[..read]);
        length += read as u64;
        // Lets go of the thread, and lets a dropped task end.
        smol::future::yield_now().await;
    }
}

fn matches(hasher: Sha256, file: &SpeechFile) -> bool {
    format!("{:x}", hasher.finalize()) == file.sha256
}

struct Download {
    http: Arc<dyn HttpClient>,
    executor: BackgroundExecutor,
    progress: UnboundedSender<Progress>,
    /// How much there is of all files but the one on its way.
    others: u64,
    of: u64,
    reported: Option<Instant>,
}

/// A file on its way, with the hash of what is there.
struct Part {
    file: File,
    hasher: Sha256,
    have: u64,
}

enum Interruption {
    /// Worth another try. The status is there if the server gave one.
    Lost {
        status: Option<u16>,
    },
    Problem(DownloadProblem),
}

impl From<DownloadProblem> for Interruption {
    fn from(problem: DownloadProblem) -> Self {
        Self::Problem(problem)
    }
}

impl From<io::Error> for Interruption {
    fn from(error: io::Error) -> Self {
        Self::Problem(error.into())
    }
}

impl Part {
    async fn open(path: &Path) -> io::Result<Self> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let (hasher, have) = hash(&mut file).await?;
        Ok(Self { file, hasher, have })
    }

    fn start_over(&mut self) -> io::Result<()> {
        self.file.set_len(0)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.hasher = Sha256::new();
        self.have = 0;
        Ok(())
    }
}

impl Download {
    async fn fetch(
        &mut self,
        files: &SpeechFiles,
        file: &SpeechFile,
    ) -> Result<(), DownloadProblem> {
        let part_path = files.part_path(file);
        for _ in 0..2 {
            let mut part = Part::open(&part_path).await?;
            if part.have > file.bytes {
                part.start_over()?;
            }
            self.complete(file, &mut part).await?;
            if matches(part.hasher, file) {
                part.file.sync_all()?;
                drop(part.file);
                fs::rename(&part_path, files.path(file))?;
                return Ok(());
            }
            log::warn!("The speech file {} came damaged", file.name);
            drop(part.file);
            fs::remove_file(&part_path)?;
        }
        Err(DownloadProblem::Damaged {
            name: file.name.clone(),
        })
    }

    /// Asks until all bytes are there, and gives up when nothing came five
    /// times in a row.
    async fn complete(
        &mut self,
        file: &SpeechFile,
        part: &mut Part,
    ) -> Result<(), DownloadProblem> {
        let mut pauses = PAUSES.iter();
        while part.have < file.bytes {
            self.report(part.have);
            let had = part.have;
            match self.receive(file, part).await {
                Ok(()) => {}
                Err(Interruption::Problem(problem)) => return Err(problem),
                Err(Interruption::Lost { status }) => {
                    if part.have > had {
                        pauses = PAUSES.iter();
                    }
                    let Some(pause) = pauses.next() else {
                        return Err(match status {
                            Some(status) => DownloadProblem::Refused { status },
                            None => DownloadProblem::Offline,
                        });
                    };
                    self.executor.timer(*pause).await;
                }
            }
        }
        Ok(())
    }

    /// One request for the rest of the file.
    async fn receive(&mut self, file: &SpeechFile, part: &mut Part) -> Result<(), Interruption> {
        let mut request = Builder::new()
            .uri(&file.url)
            .follow_redirects(RedirectPolicy::FollowAll);
        if part.have > 0 {
            request = request.header(RANGE, format!("bytes={}-", part.have));
        }
        let request = request
            .body(AsyncBody::empty())
            .map_err(|error| DownloadProblem::Disk(error.to_string()))?;

        let response = self
            .http
            .send(request)
            .with_timeout(SILENCE, &self.executor)
            .await;
        let response = match response {
            Ok(Ok(response)) => response,
            Ok(Err(error)) => return Err(lost(file, &format!("{error:#}"))),
            Err(_) => return Err(lost(file, "no answer")),
        };

        let status = response.status();
        if status == StatusCode::PARTIAL_CONTENT {
            let start = response
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|range| range.to_str().ok())
                .and_then(start_of_range);
            if start.is_some_and(|start| start != part.have) {
                part.start_over()?;
                return Err(lost(file, "another part than the one asked for"));
            }
        } else if status == StatusCode::RANGE_NOT_SATISFIABLE {
            part.start_over()?;
            return Err(lost(file, "the server does not have the rest"));
        } else if status.is_success() {
            part.start_over()?;
        } else if status.is_server_error()
            || status == StatusCode::TOO_MANY_REQUESTS
            || status == StatusCode::REQUEST_TIMEOUT
        {
            log::warn!("The server answered {status} for {}", file.name);
            return Err(Interruption::Lost {
                status: Some(status.as_u16()),
            });
        } else {
            return Err(DownloadProblem::Refused {
                status: status.as_u16(),
            }
            .into());
        }

        let mut body = response.into_body();
        let mut buffer = vec![0; READ_AT_ONCE];
        let mut last_bytes = self.executor.now();
        let mut silence = self.executor.timer(SILENCE);
        while part.have < file.bytes {
            let read = match future::select(body.read(&mut buffer), &mut silence).await {
                Either::Left((read, _)) => read,
                Either::Right(_) => {
                    let quiet = self.executor.now().saturating_duration_since(last_bytes);
                    if quiet >= SILENCE {
                        return Err(lost(file, "no more bytes"));
                    }
                    silence = self.executor.timer(SILENCE - quiet);
                    continue;
                }
            };
            let read = match read {
                Ok(0) => return Err(lost(file, "the answer ended early")),
                Ok(read) => read,
                Err(error) => return Err(lost(file, &error.to_string())),
            };
            last_bytes = self.executor.now();
            let wanted = (file.bytes - part.have).min(read as u64) as usize;
            let bytes = &buffer[..wanted];
            part.file.write_all(bytes)?;
            part.hasher.update(bytes);
            part.have += bytes.len() as u64;
            self.report(part.have);
        }
        Ok(())
    }

    /// Takes how much there is of the file on its way.
    fn report(&mut self, part: u64) {
        let now = self.executor.now();
        if self
            .reported
            .is_none_or(|reported| now.saturating_duration_since(reported) >= REPORT_EVERY)
        {
            self.report_now(part);
        }
    }

    fn report_now(&mut self, part: u64) {
        self.reported = Some(self.executor.now());
        // Nobody may be looking any more. The download goes on.
        self.progress
            .unbounded_send(Progress {
                done: self.others + part,
                of: self.of,
            })
            .ok();
    }
}

fn lost(file: &SpeechFile, reason: &str) -> Interruption {
    log::warn!("Fetching {} broke off: {reason}", file.name);
    Interruption::Lost { status: None }
}

/// Of a header such as "bytes 40-99/100".
fn start_of_range(range: &str) -> Option<u64> {
    let (start, _) = range.trim().strip_prefix("bytes")?.trim().split_once('-')?;
    start.parse().ok()
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{HashSet, VecDeque},
        pin::Pin,
        task::{Context, Poll},
    };

    use futures::{AsyncRead, channel::mpsc::unbounded};
    use gpui::TestAppContext;
    use http_client::{FakeHttpClient, Request, Response};
    use parking_lot::Mutex;
    use tempfile::TempDir;

    use super::*;

    /// What a server does for one request.
    enum Answer {
        /// The rest from the asked place, up to the given byte. Then it breaks off.
        Rest {
            until: usize,
        },
        /// The same, but then it says nothing more.
        RestThenSilence {
            until: usize,
        },
        All,
        Bytes(Vec<u8>),
        Status(u16),
        NoConnection,
    }

    struct Body {
        bytes: VecDeque<u8>,
        after: After,
    }

    enum After {
        End,
        Error,
        Silence,
    }

    impl AsyncRead for Body {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buffer: &mut [u8],
        ) -> Poll<io::Result<usize>> {
            // Few at a time, as from a slow connection.
            let count = self.bytes.len().min(buffer.len()).min(16);
            if count > 0 {
                for (byte, sent) in buffer.iter_mut().zip(self.bytes.drain(..count)) {
                    *byte = sent;
                }
                return Poll::Ready(Ok(count));
            }
            match self.after {
                After::End => Poll::Ready(Ok(0)),
                After::Error => Poll::Ready(Err(ErrorKind::ConnectionReset.into())),
                After::Silence => Poll::Pending,
            }
        }
    }

    struct Setup {
        files: SpeechFiles,
        folder: TempDir,
        contents: Vec<Vec<u8>>,
        http: Arc<dyn HttpClient>,
        /// The name of the file and the range of every request.
        requests: Arc<Mutex<Vec<(String, Option<String>)>>>,
        executor: BackgroundExecutor,
    }

    impl Setup {
        /// Files of 100 bytes each, and a server that gives these answers and
        /// after them always the whole rest.
        fn new(count: usize, answers: Vec<Answer>, cx: &TestAppContext) -> Self {
            let contents = (0..count)
                .map(|file| (0..100).map(|byte| (byte * 7 + file) as u8).collect())
                .collect::<Vec<Vec<u8>>>();
            let list = contents
                .iter()
                .enumerate()
                .map(|(index, content)| SpeechFile {
                    name: format!("file-{index}"),
                    purpose: Purpose::Recogniser,
                    url: format!("https://files.example/{index}"),
                    bytes: content.len() as u64,
                    sha256: format!("{:x}", Sha256::digest(content)),
                })
                .collect();
            let folder = tempfile::tempdir().expect("a folder");
            let requests = Arc::new(Mutex::new(Vec::new()));
            let answers = Arc::new(Mutex::new(VecDeque::from(answers)));
            let executor = cx.executor();
            let http = FakeHttpClient::create({
                let contents = contents.clone();
                let requests = requests.clone();
                let executor = executor.clone();
                move |request: Request<AsyncBody>| {
                    let range = request
                        .headers()
                        .get(RANGE)
                        .and_then(|range| Some(range.to_str().ok()?.to_string()));
                    let name = request.uri().path().trim_start_matches('/').to_string();
                    let content = name
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| contents.get(index).cloned())
                        .unwrap_or_default();
                    let answer = answers.lock().pop_front();
                    requests.lock().push((name, range.clone()));
                    let executor = executor.clone();
                    async move {
                        executor.timer(REPORT_EVERY).await;
                        let start = range
                            .and_then(|range| {
                                range
                                    .strip_prefix("bytes=")?
                                    .strip_suffix('-')?
                                    .parse::<usize>()
                                    .ok()
                            })
                            .unwrap_or_default();
                        let rest = |until: usize, after| {
                            let status = if start > 0 { 206 } else { 200 };
                            (status, start, content[start..until].to_vec(), after)
                        };
                        let (status, start, bytes, after) = match answer {
                            None => rest(content.len(), After::End),
                            Some(Answer::Rest { until }) => rest(until, After::Error),
                            Some(Answer::RestThenSilence { until }) => rest(until, After::Silence),
                            Some(Answer::All) => (200, 0, content, After::End),
                            Some(Answer::Bytes(bytes)) => (200, 0, bytes, After::End),
                            Some(Answer::Status(status)) => (status, 0, Vec::new(), After::End),
                            Some(Answer::NoConnection) => anyhow::bail!("no connection"),
                        };
                        let mut response = Response::builder().status(status);
                        if status == 206 {
                            response =
                                response.header(CONTENT_RANGE, format!("bytes {start}-99/100"));
                        }
                        Ok(response.body(AsyncBody::from_reader(Body {
                            bytes: bytes.into(),
                            after,
                        }))?)
                    }
                }
            });
            Self {
                files: SpeechFiles::at(folder.path().join("speech"), list),
                folder,
                contents,
                http,
                requests,
                executor,
            }
        }

        fn write(&self, name: &str, bytes: &[u8]) {
            let folder = self.folder.path().join("speech");
            fs::create_dir_all(&folder).expect("a folder");
            fs::write(folder.join(name), bytes).expect("written");
        }

        fn on_disk(&self) -> Vec<(String, Vec<u8>)> {
            let mut found = fs::read_dir(self.folder.path().join("speech"))
                .expect("a folder")
                .map(|entry| {
                    let entry = entry.expect("an entry");
                    (
                        entry.file_name().to_string_lossy().into_owned(),
                        fs::read(entry.path()).expect("a file"),
                    )
                })
                .collect::<Vec<_>>();
            found.sort();
            found
        }

        fn assert_complete(&self) {
            let expected = self
                .contents
                .iter()
                .enumerate()
                .map(|(index, content)| (format!("file-{index}"), content.clone()))
                .collect::<Vec<_>>();
            assert_eq!(self.on_disk(), expected);
            assert_eq!(self.files.state(), FilesState::Ready);
        }

        async fn download(&self) -> (Result<(), DownloadProblem>, Vec<Progress>) {
            let (sender, mut progress) = unbounded();
            let result = self
                .files
                .download(self.http.clone(), sender, &self.executor)
                .await;
            let progress = std::iter::from_fn(|| progress.try_recv().ok()).collect();
            (result, progress)
        }

        fn ranges(&self) -> Vec<Option<String>> {
            self.requests
                .lock()
                .iter()
                .map(|(_, range)| range.clone())
                .collect()
        }
    }

    fn from(byte: u64) -> Option<String> {
        Some(format!("bytes={byte}-"))
    }

    #[test]
    fn test_the_list_is_whole() {
        let list: Vec<SpeechFile> = serde_json::from_str(LIST).expect("the list");
        let count = |purpose: &dyn Fn(Purpose) -> bool| {
            list.iter().filter(|file| purpose(file.purpose)).count()
        };
        assert_eq!(count(&|purpose| purpose == Purpose::Recogniser), 1);
        assert_eq!(count(&|purpose| purpose == Purpose::Activity), 1);
        assert!(count(&|purpose| purpose == Purpose::LanguageGuess) <= 1);
        for wanted in [Language::English, Language::French] {
            assert_eq!(
                count(&|purpose| matches!(
                    purpose,
                    Purpose::Voice { language, gain_decibels }
                        if language == wanted && gain_decibels.abs() < 12.0
                )),
                1
            );
            let config = Purpose::VoiceConfig { language: wanted };
            assert_eq!(count(&|purpose| purpose == config), 1);
            let card = Purpose::VoiceCard { language: wanted };
            assert_eq!(count(&|purpose| purpose == card), 1);
        }
        for file in &list {
            assert_eq!(file.sha256.len(), 64, "{}", file.name);
            assert!(
                file.sha256
                    .chars()
                    .all(|digit| matches!(digit, '0'..='9' | 'a'..='f'))
            );
            assert!(file.url.starts_with("https://"));
            assert!(!file.url.contains("/resolve/main/"));
            assert!(!file.name.contains(['/', '\\']));
            assert!(file.bytes > 0);
        }
        let names = list.iter().map(|file| &file.name).collect::<HashSet<_>>();
        assert_eq!(names.len(), list.len());
    }

    #[test]
    fn test_the_speech_program_is_told_where_the_files_are() {
        let list = serde_json::from_str(LIST).expect("the list");
        let start = SpeechFiles::at("speech".into(), list).start_message(Language::French);
        assert_eq!(start.language, Language::French);
        assert_eq!(
            start
                .voices
                .iter()
                .map(|voice| voice.language)
                .collect::<Vec<_>>(),
            [Language::English, Language::French]
        );
        for voice in &start.voices {
            assert_eq!(
                voice.config,
                PathBuf::from(format!("{}.json", voice.model.display()))
            );
        }
        let paths = [&start.recogniser, &start.activity];
        for path in paths.into_iter().chain(&start.language_guess) {
            assert!(path.starts_with("speech") && path.extension().is_some());
        }
    }

    #[gpui::test]
    async fn test_downloads_and_checks(cx: &mut TestAppContext) {
        let setup = Setup::new(3, Vec::new(), cx);
        assert_eq!(setup.files.size(), 300);
        assert_eq!(
            setup.files.state(),
            FilesState::Missing { have: 0, of: 300 }
        );
        let (result, progress) = setup.download().await;
        assert_eq!(result, Ok(()));
        setup.assert_complete();
        assert_eq!(setup.ranges(), [None, None, None]);
        assert!(progress.len() >= 4, "{progress:?}");
        assert!(progress.is_sorted_by_key(|progress| progress.done));
        assert!(progress.iter().all(|progress| progress.of == 300));
        assert_eq!(progress.last().map(|progress| progress.done), Some(300));
    }

    #[gpui::test]
    async fn test_goes_on_where_it_stopped(cx: &mut TestAppContext) {
        let setup = Setup::new(1, Vec::new(), cx);
        setup.write("file-0.part", &setup.contents[0][..40]);
        assert_eq!(
            setup.files.state(),
            FilesState::Missing { have: 40, of: 100 }
        );
        let (result, progress) = setup.download().await;
        assert_eq!(result, Ok(()));
        setup.assert_complete();
        assert_eq!(setup.ranges(), [from(40)]);
        assert_eq!(progress.first(), Some(&Progress { done: 40, of: 100 }));
        assert_eq!(progress.last(), Some(&Progress { done: 100, of: 100 }));
    }

    #[gpui::test]
    async fn test_progress_starts_from_all_that_is_there(cx: &mut TestAppContext) {
        let setup = Setup::new(4, Vec::new(), cx);
        setup.write("file-1", &setup.contents[1]);
        setup.write("file-2.part", &setup.contents[2][..40]);
        setup.write("file-3", &setup.contents[3]);
        assert_eq!(
            setup.files.state(),
            FilesState::Missing { have: 240, of: 400 }
        );
        let (result, progress) = setup.download().await;
        assert_eq!(result, Ok(()));
        setup.assert_complete();
        assert_eq!(progress.first(), Some(&Progress { done: 240, of: 400 }));
        assert!(progress.is_sorted_by_key(|progress| progress.done));
        assert_eq!(progress.last(), Some(&Progress { done: 400, of: 400 }));
    }

    #[gpui::test]
    async fn test_starts_over_when_the_server_ignores_the_range(cx: &mut TestAppContext) {
        let setup = Setup::new(1, vec![Answer::All], cx);
        setup.write("file-0.part", &setup.contents[0][..40]);
        let (result, progress) = setup.download().await;
        assert_eq!(result, Ok(()));
        setup.assert_complete();
        assert_eq!(setup.ranges(), [from(40)]);
        assert!(progress.iter().all(|progress| progress.done <= 100));
    }

    #[gpui::test]
    async fn test_a_complete_part_is_not_asked_for_again(cx: &mut TestAppContext) {
        let setup = Setup::new(1, Vec::new(), cx);
        setup.write("file-0.part", &setup.contents[0]);
        assert_eq!(setup.download().await.0, Ok(()));
        setup.assert_complete();
        assert_eq!(setup.ranges(), []);
    }

    #[gpui::test]
    async fn test_stop_keeps_what_it_has(cx: &mut TestAppContext) {
        let setup = Setup::new(2, vec![Answer::RestThenSilence { until: 48 }], cx);
        let (sender, _progress) = unbounded();
        let task = setup
            .files
            .download(setup.http.clone(), sender, &setup.executor);
        setup.executor.advance_clock(REPORT_EVERY);
        setup.executor.run_until_parked();
        drop(task);
        setup.executor.run_until_parked();
        assert_eq!(
            setup.on_disk(),
            [("file-0.part".to_string(), setup.contents[0][..48].to_vec())]
        );
        assert_eq!(
            setup.files.state(),
            FilesState::Missing { have: 48, of: 200 }
        );

        assert_eq!(setup.download().await.0, Ok(()));
        setup.assert_complete();
        assert_eq!(setup.ranges(), [None, from(48), None]);
    }

    #[gpui::test]
    async fn test_a_damaged_file_is_fetched_once_more_then_reported(cx: &mut TestAppContext) {
        let wrong = || Answer::Bytes(vec![1; 100]);
        let setup = Setup::new(1, vec![wrong(), wrong()], cx);
        assert_eq!(
            setup.download().await.0,
            Err(DownloadProblem::Damaged {
                name: "file-0".to_string()
            })
        );
        assert_eq!(setup.ranges(), [None, None]);
        assert_eq!(setup.on_disk(), []);

        let setup = Setup::new(1, vec![wrong()], cx);
        assert_eq!(setup.download().await.0, Ok(()));
        setup.assert_complete();
    }

    #[gpui::test]
    async fn test_a_lost_connection_is_tried_again(cx: &mut TestAppContext) {
        let setup = Setup::new(
            1,
            vec![Answer::Rest { until: 40 }, Answer::NoConnection],
            cx,
        );
        assert_eq!(setup.download().await.0, Ok(()));
        setup.assert_complete();
        assert_eq!(setup.ranges(), [None, from(40), from(40)]);
    }

    #[gpui::test]
    async fn test_a_silent_connection_ends(cx: &mut TestAppContext) {
        let silent = |_| Answer::RestThenSilence { until: 0 };
        let setup = Setup::new(1, (0..9).map(silent).collect(), cx);
        let start = setup.executor.now();
        assert_eq!(setup.download().await.0, Err(DownloadProblem::Offline));
        assert_eq!(setup.ranges().len(), 5);
        let took = setup.executor.now() - start;
        assert!(took >= 5 * SILENCE + Duration::from_secs(15), "{took:?}");
    }

    #[gpui::test]
    async fn test_a_refusal_is_told(cx: &mut TestAppContext) {
        let setup = Setup::new(1, vec![Answer::Status(404)], cx);
        assert_eq!(
            setup.download().await.0,
            Err(DownloadProblem::Refused { status: 404 })
        );
        assert_eq!(setup.ranges().len(), 1);

        let busy = |_| Answer::Status(503);
        let setup = Setup::new(1, (0..9).map(busy).collect(), cx);
        assert_eq!(
            setup.download().await.0,
            Err(DownloadProblem::Refused { status: 503 })
        );
        assert_eq!(setup.ranges().len(), 5);
    }

    #[gpui::test]
    async fn test_files_that_are_there_are_left_alone(cx: &mut TestAppContext) {
        let setup = Setup::new(2, Vec::new(), cx);
        setup.write("file-0", &setup.contents[0]);
        setup.write("file-1", &setup.contents[1]);
        let (result, progress) = setup.download().await;
        assert_eq!(result, Ok(()));
        assert_eq!(setup.ranges(), []);
        assert_eq!(progress.last(), Some(&Progress { done: 200, of: 200 }));
    }

    #[gpui::test]
    async fn test_a_wrong_size_counts_as_missing(cx: &mut TestAppContext) {
        let setup = Setup::new(2, Vec::new(), cx);
        setup.write("file-0", &setup.contents[0]);
        setup.write("file-1", &setup.contents[1][..99]);
        assert_eq!(
            setup.files.state(),
            FilesState::Missing { have: 100, of: 200 }
        );
        assert_eq!(setup.download().await.0, Ok(()));
        setup.assert_complete();
        assert_eq!(setup.ranges(), [None]);
    }

    #[gpui::test]
    async fn test_discard_damaged_removes_only_the_bad_one(cx: &mut TestAppContext) {
        let setup = Setup::new(3, Vec::new(), cx);
        setup.write("file-0", &setup.contents[0]);
        setup.write("file-1", &[0; 100]);
        let damaged = setup.files.discard_damaged(&setup.executor).await;
        assert_eq!(damaged.expect("read"), ["file-1"]);
        assert_eq!(
            setup.on_disk(),
            [("file-0".to_string(), setup.contents[0].clone())]
        );
    }

    #[gpui::test]
    async fn test_a_full_disk_is_known_before_and_not_filled(cx: &mut TestAppContext) {
        let mut setup = Setup::new(2, Vec::new(), cx);
        setup.write("file-0.part", &[1; 30]);
        let offline = setup
            .files
            .give_room_back(&setup.files.list[0], DownloadProblem::Offline);
        assert_eq!(offline, DownloadProblem::Offline);
        assert_eq!(setup.files.missing(), 170);
        let full = io::Error::from(ErrorKind::StorageFull).into();
        assert_eq!(
            setup.files.give_room_back(&setup.files.list[0], full),
            DownloadProblem::NoSpace {
                bytes: 200 + ROOM_TO_LEAVE
            }
        );
        assert_eq!(setup.on_disk(), []);

        let mut list = setup.files.list.to_vec();
        list[1].bytes = 1 << 60;
        let folder = setup.folder.path().join("speech");
        setup.files = SpeechFiles::at(folder, list);
        let (result, progress) = setup.download().await;
        let bytes = 100 + (1 << 60) + ROOM_TO_LEAVE;
        assert_eq!(result, Err(DownloadProblem::NoSpace { bytes }));
        assert_eq!((progress.len(), setup.ranges().len()), (0, 0));
        assert_eq!(setup.on_disk(), []);
    }

    #[test]
    fn test_a_full_disk_is_told_apart() {
        assert_eq!(
            DownloadProblem::from(io::Error::from(ErrorKind::StorageFull)),
            DownloadProblem::NoSpace { bytes: 0 }
        );
        assert!(matches!(
            DownloadProblem::from(io::Error::from(ErrorKind::PermissionDenied)),
            DownloadProblem::Disk(_)
        ));
    }
}
