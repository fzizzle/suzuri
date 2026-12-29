//! Finding, provisioning, and running Pandoc.
//!
//! A Pandoc already on the PATH is always preferred: it is the user's own, it
//! is likely newer, and on a machine that writes papers it is usually there
//! already. Only when none is found does Suzuri fetch a pinned release into
//! its data directory, the same bargain the typeset preview strikes for Typst
//! and TeX Live.
//!
//! PDF output needs a typesetting engine of its own, and the default here is
//! Typst rather than LaTeX. Suzuri already provisions Typst for the live
//! preview, so a PDF export on a machine with no TeX installation costs
//! nothing extra, where routing through LaTeX would mean a TeX Live download
//! measured in hundreds of megabytes.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use github_releases::AssetKind;
use gpui::SvgRenderer;
use typeset_preview::Downloader;

use crate::output;
use crate::preprocess::{Drawing, Picture, STAND_INS, escape_text, split_destination};

/// Same ceiling as GPUI's local image reader (128 MiB).
const MAX_LOCAL_SVG_BYTES: u64 = 128 * 1024 * 1024;

/// The pinned Pandoc release, bumped deliberately rather than tracking latest.
const PANDOC_TAG: &str = "3.11";
const PANDOC_REPOSITORY: &str = "jgm/pandoc";

/// What an export produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Docx,
    Html,
    Latex,
    Epub,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Pdf => "pdf",
            Format::Docx => "docx",
            Format::Html => "html",
            Format::Latex => "tex",
            Format::Epub => "epub",
        }
    }

    /// The Pandoc writer to ask for, or `None` when the output extension
    /// already says it. PDF is the exception: it is not a writer but a
    /// pipeline, chosen by the engine.
    fn writer(self) -> Option<&'static str> {
        match self {
            Format::Pdf => None,
            Format::Docx => Some("docx"),
            Format::Html => Some("html"),
            Format::Latex => Some("latex"),
            Format::Epub => Some("epub"),
        }
    }

    /// Whether the output needs a document preamble. Word, EPUB, and PDF are
    /// whole documents by construction; HTML and LaTeX default to a fragment.
    fn standalone(self) -> bool {
        matches!(self, Format::Html | Format::Latex)
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Pdf => "PDF",
            Format::Docx => "Word",
            Format::Html => "HTML",
            Format::Latex => "LaTeX",
            Format::Epub => "EPUB",
        }
    }

    /// Whether local SVGs should be adapted for white paper before Pandoc sees
    /// them. HTML keeps the original file so the browser evaluates CSS rules
    /// itself; LaTeX leaves external image references alone.
    fn fits_pictures(self) -> bool {
        !matches!(self, Format::Html | Format::Latex)
    }
}

/// How the citation style reaches Pandoc's citeproc.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CslInput {
    /// A style serialized from the bundled archive, staged as a file for the
    /// run so Pandoc formats references in the style the preview renders.
    Xml(String),
    /// A `.csl` file of the note's own, handed over as it is.
    File(PathBuf),
}

/// Everything one conversion needs, resolved on the main thread so the
/// conversion itself can run in the background.
pub struct Conversion {
    pub format: Format,
    /// Markdown already rewritten into Pandoc's dialect.
    pub source: String,
    /// Pages whose drawing goes where `source` has an image for it.
    pub drawings: Vec<Drawing>,
    /// Local SVG pictures that may need fitting for white paper.
    pub pictures: Vec<Picture>,
    pub svg_renderer: SvgRenderer,
    pub output: PathBuf,
    /// The note's own folder: the working directory for the run, so relative
    /// image paths resolve the way they do in the preview.
    pub resource_directory: PathBuf,
    pub bibliography: Option<PathBuf>,
    /// The style citeproc formats with, when there is a bibliography.
    pub csl: Option<CslInput>,
    pub pdf_engine: String,
}

/// A Pandoc to run, and the Typst to hand it for PDF output.
pub struct Tools {
    pub pandoc: PathBuf,
    /// Absolute path to a PDF engine, when one had to be provisioned. Without
    /// it Pandoc looks the engine up on the PATH.
    pub pdf_engine: Option<PathBuf>,
}

/// What still has to be downloaded before an export of `format` can run, for
/// asking the user first rather than pulling tens of megabytes unannounced.
pub fn pending_download(format: Format, pdf_engine: &str) -> Option<&'static str> {
    let needs_pandoc =
        pandoc_on_path().is_none() && !provisioned_pandoc().is_some_and(|p| p.exists());
    let needs_typst = format == Format::Pdf
        && pdf_engine == "typst"
        && which::which("typst").is_err()
        && !typeset_preview::provisioned_typst_path().is_some_and(|path| path.exists());
    match (needs_pandoc, needs_typst) {
        (true, true) => Some("Pandoc and Typst"),
        (true, false) => Some("Pandoc"),
        (false, true) => Some("Typst"),
        (false, false) => None,
    }
}

/// The programs that `pending_download` names, for somebody who has never heard of them.
fn in_words(programs: &str) -> &'static str {
    match programs {
        "Typst" => "Typst, a small free program that sets pages",
        "Pandoc" => "Pandoc, a free program that turns notes into other documents",
        _ => "Pandoc and Typst, two free programs that turn notes into pages",
    }
}

/// Asks whether to fetch the `programs` that `what` cannot do without.
pub fn offer(what: &str, programs: &str) -> String {
    let them = if programs.contains(" and ") {
        "them"
    } else {
        "it"
    };
    let programs = in_words(programs);
    format!("{what} needs {programs}. Install {them} now?")
}

/// What is said when the `programs` did not come. Nearly always there is no network.
pub fn not_fetched(programs: &str) -> String {
    let programs = in_words(programs);
    format!("{programs}, could not be fetched. Is this computer online?")
}

fn pandoc_on_path() -> Option<PathBuf> {
    which::which("pandoc").ok()
}

/// Resolves the tools an export needs, downloading what is missing.
pub async fn ensure_tools(format: Format, pdf_engine: &str, http: Downloader) -> Result<Tools> {
    let pandoc = match pandoc_on_path() {
        Some(found) => found,
        None => ensure_pandoc(http.clone()).await?,
    };

    // Only Typst is provisioned. A user who names a LaTeX engine is naming a
    // TeX installation they already have, and silently substituting a
    // different engine would change how their document is typeset.
    let pdf_engine = if format == Format::Pdf && pdf_engine == "typst" {
        match which::which("typst") {
            Ok(found) => Some(found),
            Err(_) => Some(typeset_preview::ensure_typst_binary(http).await?),
        }
    } else {
        None
    };

    Ok(Tools { pandoc, pdf_engine })
}

fn tools_dir() -> PathBuf {
    paths::data_dir().join("export_tools")
}

fn pandoc_dir() -> PathBuf {
    tools_dir().join(format!("pandoc-{PANDOC_TAG}"))
}

/// The provisioned Pandoc, if one has been unpacked.
///
/// The archive's internal layout differs by platform and has changed between
/// releases, so the binary is discovered in the unpacked tree rather than
/// predicted from a path that a version bump would quietly invalidate.
pub(crate) fn provisioned_pandoc() -> Option<PathBuf> {
    find_binary(&pandoc_dir(), &executable_name("pandoc"), 4)
}

fn executable_name(stem: &str) -> String {
    format!("{stem}{}", std::env::consts::EXE_SUFFIX)
}

fn find_binary(directory: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    let entries = std::fs::read_dir(directory).ok()?;
    let mut directories = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_directory = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
        if is_directory {
            directories.push(path);
        } else if path.file_name().and_then(|found| found.to_str()) == Some(name) {
            return Some(path);
        }
    }
    if depth == 0 {
        return None;
    }
    directories
        .into_iter()
        .find_map(|child| find_binary(&child, name, depth - 1))
}

async fn ensure_pandoc(http: Downloader) -> Result<PathBuf> {
    if let Some(existing) = provisioned_pandoc() {
        return Ok(existing);
    }
    let (asset_name, kind) = pandoc_asset()?;
    let destination = pandoc_dir();
    std::fs::create_dir_all(&destination).with_context(|| format!("creating {destination:?}"))?;

    let release =
        github_releases::get_release_by_tag_name(PANDOC_REPOSITORY, PANDOC_TAG, http.http_client())
            .await?;
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == asset_name)
        .with_context(|| format!("no Pandoc release asset named {asset_name:?}"))?;

    github_releases::download_server_binary(
        http.executor(),
        http.http_client(),
        &asset.browser_download_url,
        None,
        &destination.join("unpacked"),
        kind,
    )
    .await
    .context("downloading Pandoc")?;

    provisioned_pandoc().with_context(|| {
        format!(
            "the downloaded Pandoc archive did not contain a {} binary",
            executable_name("pandoc")
        )
    })
}

/// The release asset for this platform. Pandoc names its architectures
/// differently per operating system, so this cannot be built from one triple.
fn pandoc_asset() -> Result<(String, AssetKind)> {
    use std::env::consts::{ARCH, OS};
    Ok(match (OS, ARCH) {
        ("macos", "aarch64") => (
            format!("pandoc-{PANDOC_TAG}-arm64-macOS.zip"),
            AssetKind::Zip,
        ),
        ("macos", "x86_64") => (
            format!("pandoc-{PANDOC_TAG}-x86_64-macOS.zip"),
            AssetKind::Zip,
        ),
        ("linux", "aarch64") => (
            format!("pandoc-{PANDOC_TAG}-linux-arm64.tar.gz"),
            AssetKind::TarGz,
        ),
        ("linux", "x86_64") => (
            format!("pandoc-{PANDOC_TAG}-linux-amd64.tar.gz"),
            AssetKind::TarGz,
        ),
        ("windows", _) => (
            format!("pandoc-{PANDOC_TAG}-windows-x86_64.zip"),
            AssetKind::Zip,
        ),
        (os, arch) => bail!("no prebuilt Pandoc for {os} on {arch}"),
    })
}

/// Pandoc's markdown, tuned to read a note the way the preview shows it.
/// `mark` carries `==highlight==` through, and the rest of Suzuri's syntax is
/// rewritten before Pandoc sees it. The preview is the editor, so every source
/// line stays its own line, and a bare URL is a link. Pandoc's own syntax that
/// the preview shows as plain text is turned off, so `x^2^`, `| a line`,
/// `Term` over `: definition`, `(@)`, and `{#id}` export as written.
/// `fancy_lists` stays on because `1)` lists need it.
pub(crate) const READER: &str = "markdown+mark+hard_line_breaks+autolink_bare_uris\
    -subscript-superscript-line_blocks-definition_lists-example_lists\
    -header_attributes-bracketed_spans";

/// Runs one conversion. Everything is made in a temporary directory, so a failed
/// export leaves the user's folder as it was. Only a finished document, with the
/// drawings that a LaTeX one names, is put at its place, where `may_write` is
/// asked first (see [`output::put`]). Says which files it wrote.
pub async fn convert(
    conversion: Conversion,
    tools: Tools,
    may_write: impl Fn(&Path) -> bool,
) -> Result<Vec<PathBuf>> {
    let staging = tempfile::tempdir().context("creating a temporary directory for the export")?;
    let made = staging.path().join("made");
    std::fs::create_dir(&made).context("making a folder for the document")?;
    let name = conversion
        .output
        .file_name()
        .context("the document has no name")?;
    let document = made.join(name);
    let input = staging.path().join("document.md");
    let drawing_folder = drawing_folder(conversion.format, &conversion.output);
    let source = stage_drawings(
        &conversion.source,
        &conversion.drawings,
        &conversion.resource_directory,
        staging.path(),
        drawing_folder.as_deref(),
    )?;
    let (source, has_staged_pictures) = stage_pictures(
        &source,
        &conversion.pictures,
        &conversion.resource_directory,
        staging.path(),
        conversion
            .format
            .fits_pictures()
            .then_some(&conversion.svg_renderer),
    )?;
    std::fs::write(&input, source).context("writing the document to convert")?;
    let resource_path = if conversion.drawings.is_empty() && !has_staged_pictures {
        conversion.resource_directory.clone().into_os_string()
    } else {
        // The note's folder is where Pandoc runs. Its own name may have the
        // character in it that separates two folders.
        std::env::join_paths([Path::new("."), staging.path()])
            .context("looking for pictures in the note's folder")?
    };

    let csl_path = match &conversion.csl {
        Some(CslInput::Xml(xml)) => {
            let path = staging.path().join("style.csl");
            std::fs::write(&path, xml).context("writing the citation style")?;
            Some(path)
        }
        Some(CslInput::File(path)) => Some(path.clone()),
        None => None,
    };

    let mut command = util::command::new_command(&tools.pandoc);
    command
        .arg("--from")
        .arg(READER)
        .arg("--output")
        .arg(&document)
        .arg("--resource-path")
        .arg(resource_path)
        .current_dir(&conversion.resource_directory);

    if let Some(writer) = conversion.format.writer() {
        command.arg("--to").arg(writer);
    }
    if conversion.format.standalone() {
        command.arg("--standalone");
    }
    if conversion.format == Format::Html {
        // A single file that still shows its figures is the shareable
        // artifact; a folder of loose assets is not.
        command.arg("--embed-resources");
    }
    if conversion.format == Format::Pdf && conversion.pdf_engine == "typst" {
        let filter = staging.path().join("quote.lua");
        std::fs::write(&filter, r#"function Pandoc(doc)
  table.insert(doc.blocks, 1, pandoc.RawBlock('typst', '#show quote.where(block: true): block.with(width: 100%, outset: (y: 3pt), stroke: (left: 1.2pt + luma(150)))'))
  return doc
end
"#).context("writing the PDF quote style")?;
        command.arg("--lua-filter").arg(filter);
    }
    if conversion.format == Format::Pdf {
        match &tools.pdf_engine {
            // Pandoc recognizes Typst by the program name it is given, and
            // only then keeps images reachable from Typst's project root.
            // Handed an absolute path it extracts media to a temp folder that
            // Typst, rooted at the note's folder, cannot see. So the
            // provisioned binary goes on the PATH and Pandoc gets the name.
            Some(engine) => {
                if let Some(directory) = engine.parent() {
                    command.env("PATH", path_with(directory));
                }
                let name = engine
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("typst");
                command.arg("--pdf-engine").arg(name);
            }
            None => {
                command.arg("--pdf-engine").arg(&conversion.pdf_engine);
            }
        }
    }
    if let Some(bibliography) = &conversion.bibliography {
        command
            .arg("--citeproc")
            .arg("--bibliography")
            .arg(bibliography);
        if let Some(csl_path) = &csl_path {
            command.arg("--csl").arg(csl_path);
        }
    }
    command.arg(&input);

    let output = command
        .output()
        .await
        .with_context(|| format!("running {}", tools.pandoc.display()))?;
    if output.status.success() {
        let mut finished = Vec::new();
        if let Some(folder) = drawing_folder {
            let kept = conversion.output.with_file_name(&folder);
            finished = drawings_made(&staging.path().join(&folder), &kept)?;
        }
        let beside = conversion
            .output
            .parent()
            .context("the document has no folder")?;
        finished.push((document, conversion.output.clone()));
        return output::put(&finished, beside, may_write);
    }
    bail!("{}", failure_message(&output.stderr, &output.stdout));
}

/// The folder beside a LaTeX document that holds its drawings. The document
/// only names them, where the other formats have them inside.
pub fn drawing_folder(format: Format, output: &Path) -> Option<String> {
    if format != Format::Latex {
        return None;
    }
    // Neither markdown nor LaTeX reads anything into these characters.
    let name = output
        .file_stem()?
        .to_string_lossy()
        .chars()
        .map(|character| match character {
            '.' | '-' => character,
            _ if character.is_alphanumeric() => character,
            _ => '-',
        })
        .collect::<String>();
    Some(format!("{name}-drawings"))
}

/// The drawings in the staging folder, if there are any, each with its place in `folder`.
fn drawings_made(staged: &Path, folder: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
    if !staged.exists() {
        return Ok(Vec::new());
    }
    let reading = || format!("reading the drawings for {}", folder.display());
    std::fs::read_dir(staged)
        .with_context(reading)?
        .map(|drawing| {
            let drawing = drawing.with_context(reading)?;
            Ok((drawing.path(), folder.join(drawing.file_name())))
        })
        .collect()
}

/// Writes the drawings the document shows to the staging folder, or to `folder`
/// in it. A page that has none leaves its name in the text, as it does in the
/// preview.
pub(crate) fn stage_drawings(
    source: &str,
    drawings: &[Drawing],
    note_directory: &Path,
    staging: &Path,
    folder: Option<&str>,
) -> Result<String> {
    let mut source = source.to_string();
    for drawing in drawings {
        let directory = drawing.directory.as_deref().unwrap_or(note_directory);
        match drawing.page.first_drawing(directory) {
            Ok(svg) => {
                let svg = suzuri_ink::resolve(&svg, &suzuri_ink::PageColors::white_paper())
                    .unwrap_or(svg);
                let mut file = staging.to_path_buf();
                if let Some(folder) = folder {
                    file.push(folder);
                    std::fs::create_dir_all(&file).context("making a folder for the drawings")?;
                    let image = drawing.image.replacen(
                        &drawing.file_name,
                        &format!("{folder}/{}", drawing.file_name),
                        1,
                    );
                    source = source.replacen(&drawing.image, &image, 1);
                }
                std::fs::write(file.join(&drawing.file_name), svg)
                    .context("writing a drawing of the document")?;
            }
            Err(reason) => {
                log::info!("exporting only the name of a page: {reason:#}");
                let name = escape_text(&drawing.page.file_name());
                source = source.replacen(&drawing.image, &name, 1);
            }
        }
    }
    Ok(source)
}

/// Puts each picture's name where the text has its stand-in. With a `renderer`,
/// local SVG pictures are adapted for white paper, and those whose bytes changed
/// are staged into `staging` as `suzuri-picture-N.svg`. Missing or unreadable
/// files stay as written, and the note's folder is never modified.
pub(crate) fn stage_pictures(
    source: &str,
    pictures: &[Picture],
    note_directory: &Path,
    staging: &Path,
    renderer: Option<&SvgRenderer>,
) -> Result<(String, bool)> {
    let paper = suzuri_ink::PageColors::white_paper();
    let mut staged_by_path: HashMap<PathBuf, Option<String>> = HashMap::new();
    let mut staged_count = 0usize;
    let mut output = source.to_string();

    for picture in pictures {
        let directory = picture.directory.as_deref().unwrap_or(note_directory);
        let (raw_path, title_suffix) = split_destination(&picture.destination);
        let clean_path = raw_path
            .split('#')
            .next()
            .unwrap_or(raw_path)
            .split('?')
            .next()
            .unwrap_or(raw_path);
        let decoded = percent_decode(clean_path);
        let file_path = if Path::new(&decoded).is_absolute() {
            PathBuf::from(&decoded)
        } else {
            directory.join(&decoded)
        };

        let staged_name = if let Some(cached) = staged_by_path.get(&file_path) {
            cached.clone()
        } else {
            let entry = match renderer.zip(read_regular_svg(&file_path, MAX_LOCAL_SVG_BYTES)) {
                Some((renderer, bytes)) => {
                    let fitted = suzuri_ink::fit(&bytes, &paper, renderer);
                    if fitted.svg != bytes {
                        staged_count += 1;
                        let name = format!("suzuri-picture-{staged_count}.svg");
                        std::fs::write(staging.join(&name), &fitted.svg)
                            .context("writing a fitted picture for export")?;
                        Some(name)
                    } else {
                        None
                    }
                }
                None => None,
            };
            staged_by_path.insert(file_path, entry.clone());
            entry
        };

        let destination = match staged_name {
            Some(name) => format!("{name}{title_suffix}"),
            None => picture.destination.clone(),
        };
        output = output.replacen(&picture.stands_in, &destination, 1);
    }
    if output.contains(STAND_INS) {
        bail!("A piece of the note was lost on the way, which is a fault of Suzuri.");
    }

    Ok((output, staged_count > 0))
}

fn read_regular_svg(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > max_bytes {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let capacity = usize::try_from(metadata.len()).unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    file.take(max_bytes + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > max_bytes {
        return None;
    }
    Some(bytes)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// The PATH with `directory` in front, so Pandoc finds a provisioned engine by
/// its bare name.
fn path_with(directory: &Path) -> std::ffi::OsString {
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let mut entries = vec![directory.to_path_buf()];
    entries.extend(std::env::split_paths(&existing));
    std::env::join_paths(entries).unwrap_or(existing)
}

/// Pandoc's own diagnostic, trimmed to something a toast can hold.
///
/// The last lines carry the actual complaint: a failing PDF engine prints its
/// whole log first, and leading with that buries the reason.
pub(crate) fn failure_message(stderr: &[u8], stdout: &[u8]) -> String {
    let mut combined = String::from_utf8_lossy(stderr).into_owned();
    if combined.trim().is_empty() {
        combined = String::from_utf8_lossy(stdout).into_owned();
    }
    if let Some(message) = frontmatter_message(&combined) {
        return message;
    }
    let lines: Vec<&str> = combined
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .collect();
    let tail = lines
        .iter()
        .rev()
        .take(6)
        .rev()
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    if tail.trim().is_empty() {
        "Pandoc failed without reporting a reason.".to_string()
    } else {
        tail.chars().take(600).collect()
    }
}

/// Pandoc reports invalid frontmatter against the staged copy in a temporary
/// folder, with the line counted from inside the block, which points nowhere
/// useful. The note's frontmatter is passed through untouched at the top of
/// that copy, so the block's line plus the line inside it is the note's line.
fn frontmatter_message(output: &str) -> Option<String> {
    let (_, after) = output.split_once("Error parsing YAML metadata at")?;
    let block_line: usize = number_after(after, "(line ")?;
    let (_, exception) = after.split_once("YAML parse exception at line ")?;
    let inner_line: usize = number_after(exception, "")?;
    let (_, after_column) = exception.split_once("column ")?;
    let reason = after_column
        .trim_start_matches(|character: char| character.is_ascii_digit())
        .trim_start_matches([',', ':'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if reason.is_empty() {
        return None;
    }
    Some(format!(
        "The frontmatter is not valid YAML at line {}: {reason}. \
         Put quotes around a value that contains a colon or starts with *, @, &, or a quote, \
         for example title: \"Review: A Study\".",
        block_line + inner_line
    ))
}

fn number_after(text: &str, prefix: &str) -> Option<usize> {
    let (_, rest) = text.split_once(prefix)?;
    let digits = rest
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..digits].parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::tool;
    use std::sync::Arc;

    #[test]
    fn a_missing_program_is_told_in_words() {
        assert_eq!(
            offer("Making a sheet", "Typst"),
            "Making a sheet needs Typst, a small free program that sets pages. Install it now?"
        );
        assert_eq!(
            offer("Exporting to PDF", "Pandoc and Typst"),
            "Exporting to PDF needs Pandoc and Typst, two free programs that turn notes into \
             pages. Install them now?"
        );
        assert_eq!(
            not_fetched("Typst"),
            "Typst, a small free program that sets pages, could not be fetched. Is this computer \
             online?"
        );
    }

    fn test_svg_renderer() -> SvgRenderer {
        SvgRenderer::new(Arc::new(assets::Assets))
    }

    fn exported(note: &str, directory: &Path) -> (String, tempfile::TempDir) {
        struct EmptyVault;
        impl crate::preprocess::Vault for EmptyVault {
            fn resolve(&self, _: &str, _: Option<&Path>) -> Option<PathBuf> {
                None
            }

            fn read(&self, _: &Path) -> Option<String> {
                None
            }
        }
        let output =
            crate::preprocess::preprocess(note, Some(directory), &EmptyVault, &Default::default());
        let staging = tempfile::tempdir().expect("a staging folder");
        let source = stage_drawings(
            &output.text,
            &output.drawings,
            directory,
            staging.path(),
            None,
        )
        .expect("the drawings are written");
        (source, staging)
    }

    fn drawing(color: &str) -> String {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 10'>\
             <rect width='20' height='10' fill='#fafafa'/>\
             <circle cx='5' cy='5' r='2' fill='{color}'/></svg>"
        )
    }

    /// A page that starts at the second of its two drawings.
    fn page_with_drawings() -> String {
        format!(
            "<script id=\"frames\" type=\"application/json\">\
             {{\"label\": \"a\", \"values\": [0, 1], \"start\": 1, \"svgs\": [\"{}\", \"{}\"]}}</script>",
            drawing("#112233"),
            drawing("#445566"),
        )
    }

    /// Goes through Pandoc, from a folder whose name has a colon where a name
    /// can have one: lists of folders are separated by it.
    #[test]
    fn the_drawings_of_a_page_are_there_after_the_export() {
        let Some(pandoc) = tool("pandoc") else {
            return;
        };
        let vault = tempfile::tempdir().expect("a vault");
        let week = vault
            .path()
            .join(if cfg!(windows) { "week 1" } else { "week: 1" });
        std::fs::create_dir(&week).expect("a folder in it");
        std::fs::write(week.join("page.html"), page_with_drawings()).expect("the page is written");
        let export = |format: Format, file_name: &str| {
            let processed = crate::preprocess::preprocess(
                "![](page.html)\n\nBetween\n\n![](page.html)\n",
                Some(&week),
                &crate::ProjectVault::for_directory(&week),
                &Default::default(),
            );
            let output = vault.path().join(file_name);
            let conversion = Conversion {
                format,
                source: processed.text,
                drawings: processed.drawings,
                pictures: processed.pictures,
                svg_renderer: test_svg_renderer(),
                output: output.clone(),
                resource_directory: week.clone(),
                bibliography: None,
                csl: None,
                pdf_engine: "typst".to_string(),
            };
            let tools = Tools {
                pandoc: pandoc.clone(),
                pdf_engine: None,
            };
            smol::block_on(convert(conversion, tools, |_| true)).expect("Pandoc converts the note");
            std::fs::read_to_string(&output).expect("reading the exported document")
        };

        let page = export(Format::Html, "paper.html");
        assert!(page.contains("svg"), "{page}");
        assert!(!page.contains("suzuri-drawing"), "{page}");
        let names = |directory: &Path| {
            let mut names = std::fs::read_dir(directory)
                .expect("a folder")
                .map(|entry| entry.expect("a file in it").file_name())
                .collect::<Vec<_>>();
            names.sort();
            names
        };
        // Nothing but the document is written.
        assert_eq!(names(vault.path()).len(), 2);

        let source = export(Format::Latex, "my 1st_paper.tex");
        let pictures = source
            .split('{')
            .filter_map(|text| text.split('}').next())
            .filter(|text| text.ends_with(".svg"))
            .collect::<Vec<_>>();
        assert_eq!(pictures.len(), 2, "{source}");
        for picture in pictures {
            let written = std::fs::read_to_string(vault.path().join(picture));
            let expected = drawing("#445566").replace("#fafafa", "#ffffff");
            assert_eq!(written.expect(picture), expected);
        }
        assert_eq!(names(&week), ["page.html"]);
    }

    #[test]
    fn a_page_is_exported_as_the_drawing_it_starts_with() {
        let vault = tempfile::tempdir().expect("a vault");
        std::fs::create_dir(vault.path().join(".obsidian")).expect("marked as one");
        let week = vault.path().join("week");
        std::fs::create_dir(&week).expect("a folder in it");
        std::fs::write(vault.path().join("a page.html"), page_with_drawings())
            .expect("the page is written");
        std::fs::write(week.join("old_page.html"), "<p>nothing</p>").expect("written too");

        let (source, staging) = exported(
            "<iframe src=\"file:///elsewhere/a%20page.html\"></iframe>\n\n![[old_page.html]]\n\n\
             ![](gone.html)\n",
            &week,
        );
        assert_eq!(
            source,
            "![](suzuri-drawing-1.svg)\n\nold\\_page.html\n\ngone.html\n"
        );
        let written = std::fs::read_to_string(staging.path().join("suzuri-drawing-1.svg"))
            .expect("the drawing is there");
        assert_eq!(written, drawing("#445566").replace("#fafafa", "#ffffff"));
    }

    #[test]
    fn every_format_has_a_distinct_extension() {
        let formats = [
            Format::Pdf,
            Format::Docx,
            Format::Html,
            Format::Latex,
            Format::Epub,
        ];
        let mut extensions: Vec<&str> = formats.iter().map(|format| format.extension()).collect();
        extensions.sort_unstable();
        let count = extensions.len();
        extensions.dedup();
        assert_eq!(extensions.len(), count);
    }

    #[test]
    fn pdf_has_no_writer_because_the_engine_chooses_it() {
        assert_eq!(Format::Pdf.writer(), None);
        assert_eq!(Format::Docx.writer(), Some("docx"));
    }

    #[test]
    fn fragment_formats_are_the_ones_asking_for_standalone() {
        assert!(Format::Html.standalone());
        assert!(Format::Latex.standalone());
        assert!(!Format::Docx.standalone());
        assert!(!Format::Pdf.standalone());
    }

    #[test]
    fn this_platform_has_a_pandoc_asset() {
        let (name, _) = pandoc_asset().expect("a prebuilt Pandoc for the test platform");
        assert!(name.starts_with("pandoc-"));
        assert!(name.ends_with(".zip") || name.ends_with(".tar.gz"));
    }

    #[test]
    fn failure_message_keeps_the_last_lines() {
        let stderr = b"line one\nline two\nthe actual error";
        let message = failure_message(stderr, b"");
        assert!(message.contains("the actual error"));
    }

    #[test]
    fn failure_message_falls_back_to_stdout() {
        let message = failure_message(b"", b"said on stdout");
        assert_eq!(message, "said on stdout");
    }

    #[test]
    fn failure_message_never_returns_nothing() {
        assert!(!failure_message(b"", b"").is_empty());
    }

    /// The one assumption in this crate that cannot be checked by reading
    /// code: that a style re-serialized out of hayagriva's archive is CSL a
    /// real citeproc accepts. If it is not, exports silently fall back to
    /// Pandoc's default style and every reference comes out in the wrong
    /// format, which is the kind of thing nobody notices until a submission.
    #[test]
    fn pandoc_accepts_the_style_the_preview_renders() {
        let Some(pandoc) = tool("pandoc") else {
            return;
        };
        let directory = tempfile::tempdir().expect("a temporary directory");
        let bibliography = directory.path().join("refs.bib");
        std::fs::write(
            &bibliography,
            "@article{vaswani2017attention,\n  title={Attention is all you need},\n  \
             author={Vaswani, Ashish and Shazeer, Noam},\n  year={2017},\n  \
             journal={Advances in Neural Information Processing Systems}\n}\n",
        )
        .expect("writing the bibliography");
        let output = directory.path().join("out.html");

        let csl = citations::style_xml("ieee").expect("IEEE is a bundled style");
        let conversion = Conversion {
            format: Format::Html,
            drawings: Vec::new(),
            pictures: Vec::new(),
            svg_renderer: test_svg_renderer(),
            source: "Shown here [@vaswani2017attention].\n\n## References\n".to_string(),
            output: output.clone(),
            resource_directory: directory.path().to_path_buf(),
            bibliography: Some(bibliography),
            csl: Some(CslInput::Xml(csl)),
            pdf_engine: "typst".to_string(),
        };
        let tools = Tools {
            pandoc,
            pdf_engine: None,
        };

        smol::block_on(convert(conversion, tools, |_| true)).expect("Pandoc converts the document");
        let rendered = std::fs::read_to_string(&output).expect("reading the exported document");
        assert!(
            rendered.contains("Vaswani"),
            "the bibliography was not rendered:\n{rendered}"
        );
        assert!(
            rendered.contains("[1]"),
            "IEEE numbers its citations, so the archived style did not survive \
             the round trip into CSL:\n{rendered}"
        );
    }

    #[test]
    fn invalid_frontmatter_is_reported_against_the_note() {
        let stderr = "Error parsing YAML metadata at \"/var/folders/yt/T/.tmp3rO56d/document.md\" \
            (line 1, column 1):\nYAML parse exception at line 1, column 13:\n\
            mapping values are not allowed in this context\n";
        let message = failure_message(stderr.as_bytes(), b"");
        assert!(message.starts_with("The frontmatter is not valid YAML at line 2: mapping values are not allowed in this context."), "{message}");
        assert!(!message.contains("/var/folders"), "{message}");

        let alias = "Error parsing YAML metadata at \"document.md\" (line 1, column 1):\n\
            YAML parse exception at line 1, column 16,\nwhile scanning an alias:\n\
            did not find expected alphabetic or numeric character\n";
        let message = failure_message(alias.as_bytes(), b"");
        assert!(
            message.contains("line 2: while scanning an alias: did not find"),
            "{message}"
        );
    }

    /// Every way the comparison against the preview found Pandoc reading a
    /// note differently, run through the real pipeline. Each assertion names
    /// what the preview shows.
    #[test]
    fn an_export_reads_the_note_the_way_the_preview_shows_it() {
        let Some(pandoc) = tool("pandoc") else {
            return;
        };
        let directory = tempfile::tempdir().expect("a temporary directory");
        let note = concat!(
            "# Summary\n---\n## Strengths\n",
            "Strengths:\n- first strength\n- second strength\n\n",
            "Intro.\n\n---\nKept: this line\n---\n\n",
            "Steps:\n1. first step\n\n",
            "He said:\n> a quote\n\n",
            "Some text\n## A heading\n\n",
            "Line one\nline two\n\n",
            "Visit https://example.com/page today, ~struck~ and x^2^.\n\n",
            "| a line\n\nTerm\n: not a definition\n\n## Titled {#custom}\n\n",
            "Data:\n| a | b |\n|---|---|\n| 1 | 2 |\n\n",
            "> Inside:\n> - quoted item\n\n",
            "(1) The first claim\n\na. apple\n\n",
            "Ping @harry about [@knuth1984].\n",
        );
        let vault = crate::ProjectVault::for_directory(directory.path());
        let processed = crate::preprocess::preprocess(
            note,
            Some(directory.path()),
            &vault,
            &std::collections::HashSet::new(),
        );
        let output = directory.path().join("out.html");
        let conversion = Conversion {
            format: Format::Html,
            drawings: Vec::new(),
            pictures: Vec::new(),
            svg_renderer: test_svg_renderer(),
            source: processed.text,
            output: output.clone(),
            resource_directory: directory.path().to_path_buf(),
            bibliography: None,
            csl: None,
            pdf_engine: "typst".to_string(),
        };
        smol::block_on(convert(
            conversion,
            Tools {
                pandoc,
                pdf_engine: None,
            },
            |_| true,
        ))
        .expect("Pandoc converts the note");
        let rendered = std::fs::read_to_string(&output).expect("reading the exported document");

        for (expected, what) in [
            (
                "<h1 id=\"summary\">Summary</h1>\n<hr />",
                "a heading above a rule",
            ),
            ("<li>first strength</li>", "a list right under a line"),
            ("Kept: this line", "text between two rules"),
            ("<li>first step</li>", "a numbered list right under a line"),
            ("<blockquote>", "a quote right under a line"),
            (
                "<h2 id=\"a-heading\">A heading</h2>",
                "a heading right under a line",
            ),
            ("Line one<br />", "a line break"),
            ("<a href=\"https://example.com/page\"", "a bare URL"),
            ("<del>struck</del>", "single-tilde strikethrough"),
            ("x^2^", "a caret"),
            ("| a line", "a leading pipe"),
            (": not a definition", "a colon line"),
            ("Titled {#custom}", "a heading attribute"),
            ("<table>", "a table right under a line"),
            (
                "<li>quoted item</li>",
                "a list right under a line in a quote",
            ),
            ("(1) The first claim", "a parenthesized number"),
            ("a. apple", "a letter and period"),
            (
                "Ping @harry about [@knuth1984]",
                "citations with no library",
            ),
        ] {
            assert!(rendered.contains(expected), "{what}: {rendered}");
        }
    }

    /// A note using every extension the fork adds, carried all the way to a
    /// finished document. The unit tests pin each rewrite in isolation; this
    /// pins that the rewritten whole is still markdown Pandoc will accept,
    /// which is the failure the individual tests cannot see.
    #[test]
    fn a_note_using_every_extension_survives_the_whole_pipeline() {
        let Some(pandoc) = tool("pandoc") else {
            return;
        };
        let directory = tempfile::tempdir().expect("a temporary directory");
        std::fs::write(
            directory.path().join("Method.md"),
            "## Method\n\nWe measured ==twice== and cut once.\n",
        )
        .expect("writing the embedded note");
        let bibliography = directory.path().join("refs.bib");
        std::fs::write(
            &bibliography,
            "@book{knuth1984,\n  title={The TeXbook},\n  author={Knuth, Donald},\n  \
             year={1984},\n  publisher={Addison-Wesley}\n}\n",
        )
        .expect("writing the bibliography");

        let note = concat!(
            "---\ntitle: A Complete Note\ncsl: ieee\n---\n\n",
            "# Findings\n---\n* **Bold:** a list a YAML reader takes for an alias.\n\n",
            "Rules between sections:\n\n---\n## Next\n\n---\nText.\n\n",
            "Typesetting is ==solved== [@knuth1984], filed under #method/qualitative.\n\n",
            "See [[Other Note|the companion]] for context.\n\n",
            "> [!warning] Mind the gap\n> Results are preliminary.\n\n",
            "![[Method]]\n\n",
            "Inline math $E = mc^2$, LLM-style \\( a^2 \\), escaped \\[1\\], and\n\n",
            "\\[\nb^2\n\\]\n\nthen a fence:\n\n",
            "```rust\nlet unchanged = \"[[not a link]]\";\n```\n",
        );

        let vault = crate::ProjectVault::for_directory(directory.path());
        let keys = crate::preprocess::bibliography_keys(
            &std::fs::read_to_string(&bibliography).expect("reading the bibliography"),
        );
        let processed = crate::preprocess::preprocess(note, Some(directory.path()), &vault, &keys);
        assert!(
            processed.missing_embeds.is_empty(),
            "Method.md should have resolved: {:?}",
            processed.missing_embeds
        );

        let output = directory.path().join("out.html");
        let conversion = Conversion {
            format: Format::Html,
            drawings: Vec::new(),
            pictures: Vec::new(),
            svg_renderer: test_svg_renderer(),
            source: processed.text,
            output: output.clone(),
            resource_directory: directory.path().to_path_buf(),
            bibliography: Some(bibliography),
            csl: citations::style_xml("ieee").map(CslInput::Xml),
            pdf_engine: "typst".to_string(),
        };
        smol::block_on(convert(
            conversion,
            Tools {
                pandoc,
                pdf_engine: None,
            },
            |_| true,
        ))
        .expect("Pandoc converts the rewritten note");

        let rendered = std::fs::read_to_string(&output).expect("reading the exported document");
        assert!(
            rendered.contains("<mark>solved</mark>"),
            "highlight: {rendered}"
        );
        assert!(
            rendered.contains("the companion"),
            "wikilink text: {rendered}"
        );
        assert!(
            rendered.contains("#method/qualitative"),
            "the tag should survive as text: {rendered}"
        );
        assert!(
            !rendered.contains("<h1 id=\"methodqualitative\""),
            "the tag was read as a heading: {rendered}"
        );
        assert!(
            rendered.contains("Mind the gap"),
            "callout title: {rendered}"
        );
        assert!(
            rendered.contains("cut once"),
            "the transclusion was not spliced: {rendered}"
        );
        assert!(rendered.contains("Knuth"), "bibliography: {rendered}");
        // Pandoc puts a `span` around each formula up to 3.10 and none from 3.11 on.
        let formulas = |kind: &str, element: &str| {
            let in_span = rendered.matches(&format!("class=\"math {kind}\"")).count();
            in_span.max(rendered.matches(element).count())
        };
        assert_eq!(
            formulas("inline", "<math display=\"inline\""),
            2,
            "`$...$` and `\\(...\\)` math: {rendered}"
        );
        assert!(
            formulas("display", "<math display=\"block\"") > 0,
            "`\\[...\\]` display math: {rendered}"
        );
        assert!(
            rendered.contains("escaped [1], and"),
            "escaped brackets mid-line are text: {rendered}"
        );
        assert!(
            rendered.contains("[[not a link]]"),
            "the fenced code was rewritten: {rendered}"
        );
    }

    /// PDF is the format the whole feature exists for, and it is the only one
    /// that runs a second program. Typesetting a real document is the only way
    /// to know the engine is wired up correctly.
    #[test]
    fn a_pdf_is_typeset_through_typst() {
        let (Some(pandoc), Some(typst)) = (tool("pandoc"), tool("typst")) else {
            return;
        };
        let directory = tempfile::tempdir().expect("a temporary directory");
        // An image is what exposes the engine-name quirk: Pandoc extracts it
        // to a temp folder, and only when it knows the engine is Typst does
        // it keep that folder reachable from Typst's root.
        std::fs::write(
            directory.path().join("figure.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\">\
             <rect width=\"8\" height=\"8\" fill=\"black\"/></svg>",
        )
        .expect("writing the figure");
        let output = directory.path().join("paper.pdf");
        let conversion = Conversion {
            format: Format::Pdf,
            drawings: Vec::new(),
            pictures: Vec::new(),
            svg_renderer: test_svg_renderer(),
            source: "# A Paper\n\nWith a sentence, $x^2$ of math, and a figure:\n\n\
                     ![](figure.svg){width=40}\n"
                .to_string(),
            output: output.clone(),
            resource_directory: directory.path().to_path_buf(),
            bibliography: None,
            csl: None,
            pdf_engine: "typst".to_string(),
        };
        smol::block_on(convert(
            conversion,
            Tools {
                pandoc,
                pdf_engine: Some(typst),
            },
            |_| true,
        ))
        .expect("Pandoc typesets the PDF");

        let bytes = std::fs::read(&output).expect("reading the exported PDF");
        assert!(
            bytes.starts_with(b"%PDF"),
            "the output is not a PDF: {:?}",
            &bytes[..bytes.len().min(16)]
        );
    }

    const LIGHT_INK_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="80" viewBox="0 0 160 80">
  <line x1="10" y1="30" x2="150" y2="30" stroke="#e4e3ec" stroke-width="4"/>
  <text x="20" y="62" font-size="16" fill="#e4e3ec">u(y)</text>
</svg>"##;

    const NAMED_CART_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="120" viewBox="0 0 200 120">
<style>
svg { --ink: #e4e3ec; --page: #121314; fill: none; stroke: var(--ink); }
@media (prefers-color-scheme: light) {
  svg { --ink: #1b1b2b; --page: #ffffff; }
}
.paper { fill: var(--page); stroke: var(--ink); stroke-width: 3; }
.wheel { stroke: var(--ink); stroke-width: 3; }
</style>
<rect class="paper" x="20" y="20" width="160" height="70"/>
<circle class="wheel" cx="55" cy="98" r="12"/>
<circle class="wheel" cx="145" cy="98" r="12"/>
</svg>"##;

    fn sample_bgra_on_white(
        image: &gpui::RenderImage,
        svg_w: usize,
        svg_h: usize,
        x: usize,
        y: usize,
    ) -> (u8, u8, u8) {
        let size = image.size(0);
        let width = i32::from(size.width) as usize;
        let height = i32::from(size.height) as usize;
        let sx = x * width / svg_w;
        let sy = y * height / svg_h;
        let pixels = image.as_bytes(0).expect("rendered pixels");
        let i = (sy * width + sx) * 4;
        let a = u32::from(pixels[i + 3]);
        let over = |c: u8| ((u32::from(c) * a + 255 * (255 - a)) / 255) as u8;
        (over(pixels[i + 2]), over(pixels[i + 1]), over(pixels[i]))
    }

    #[test]
    fn a_picture_with_light_ink_is_dark_on_paper() {
        let dir = tempfile::tempdir().expect("note dir");
        std::fs::write(dir.path().join("flow.svg"), LIGHT_INK_SVG).expect("write svg");
        let staging = tempfile::tempdir().expect("staging dir");

        let vault = crate::ProjectVault::for_directory(dir.path());
        let processed = crate::preprocess::preprocess(
            "![[flow.svg|320]]\n\n![Flow|240](flow.svg)\n",
            Some(dir.path()),
            &vault,
            &Default::default(),
        );
        let renderer = test_svg_renderer();
        let (rewritten, staged) = stage_pictures(
            &processed.text,
            &processed.pictures,
            dir.path(),
            staging.path(),
            Some(&renderer),
        )
        .expect("stage pictures");

        assert!(staged);
        assert!(
            rewritten.contains("![](suzuri-picture-1.svg){width=320}"),
            "{rewritten}"
        );
        assert!(
            rewritten.contains("![Flow](suzuri-picture-1.svg){width=240}"),
            "{rewritten}"
        );

        let fitted_bytes =
            std::fs::read(staging.path().join("suzuri-picture-1.svg")).expect("staged svg");
        let rendered = renderer
            .render_single_frame(&fitted_bytes, 1.0)
            .expect("render staged svg");
        let (r, g, b) = sample_bgra_on_white(&rendered, 160, 80, 80, 30);
        let line_color: gpui::Hsla = gpui::Rgba {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: 1.0,
        }
        .into();
        let ratio = suzuri_ink::contrast(line_color, gpui::rgb(0xffffff).into());
        assert!(ratio >= 3.0, "line contrast on paper too low: {ratio:.2}");
    }

    #[test]
    fn named_colours_are_worked_out_for_paper() {
        let dir = tempfile::tempdir().expect("note dir");
        std::fs::write(dir.path().join("cart.svg"), NAMED_CART_SVG).expect("write cart");
        let staging = tempfile::tempdir().expect("staging dir");

        let vault = crate::ProjectVault::for_directory(dir.path());
        let processed = crate::preprocess::preprocess(
            "![](cart.svg)\n",
            Some(dir.path()),
            &vault,
            &Default::default(),
        );
        let renderer = test_svg_renderer();
        let (rewritten, staged) = stage_pictures(
            &processed.text,
            &processed.pictures,
            dir.path(),
            staging.path(),
            Some(&renderer),
        )
        .expect("stage pictures");
        assert!(staged);
        assert!(rewritten.contains("suzuri-picture-1.svg"), "{rewritten}");

        let fitted_text = std::fs::read_to_string(staging.path().join("suzuri-picture-1.svg"))
            .expect("read staged cart");
        assert!(!fitted_text.contains("var("), "{fitted_text}");
        assert!(!fitted_text.contains("<style"), "{fitted_text}");

        // Rasterise with the same usvg engine Typst uses: inside the cart box
        // must be white paper (no black block), and its edge must be dark ink.
        let image = renderer
            .render_single_frame(fitted_text.as_bytes(), 1.0)
            .expect("render cart");
        let inside = sample_bgra_on_white(&image, 200, 120, 100, 55);
        assert!(
            inside.0 > 240 && inside.1 > 240 && inside.2 > 240,
            "inside of cart should be white paper, got {inside:?}"
        );
        let edge = sample_bgra_on_white(&image, 200, 120, 100, 20);
        assert!(
            edge.0 < 80 && edge.1 < 80 && edge.2 < 80,
            "outline of cart should be dark ink, got {edge:?}"
        );

        // Frames drawings with named colours are also resolved in stage_drawings.
        let frames_svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 200 120'>\
            <style>svg { --ink: #e4e3ec; --page: #121314; fill: none; stroke: var(--ink); }\
            @media (prefers-color-scheme: light) { svg { --ink: #1b1b2b; } }\
            .paper { fill: var(--page); stroke: none; }\
            .line { stroke: var(--ink); stroke-width: 3; }</style>\
            <rect class='paper' width='200' height='120'/>\
            <line class='line' x1='20' y1='60' x2='180' y2='60'/></svg>";
        let frames_html = format!(
            "<script id=\"frames\" type=\"application/json\">\
             {{\"label\":\"t\",\"values\":[1],\"start\":0,\"svgs\":[\"{frames_svg}\"]}}</script>"
        );
        std::fs::write(dir.path().join("slider.html"), frames_html).expect("write frames");
        let frames_processed = crate::preprocess::preprocess(
            "![](slider.html)\n",
            Some(dir.path()),
            &vault,
            &Default::default(),
        );
        let staging_frames = tempfile::tempdir().expect("frames staging");
        stage_drawings(
            &frames_processed.text,
            &frames_processed.drawings,
            dir.path(),
            staging_frames.path(),
            None,
        )
        .expect("stage frames");
        let staged_frame =
            std::fs::read_to_string(staging_frames.path().join("suzuri-drawing-1.svg"))
                .expect("read staged frame");
        assert!(!staged_frame.contains("var("), "{staged_frame}");
    }

    #[test]
    fn html_keeps_the_file_as_it_is() {
        assert!(!Format::Html.fits_pictures());
        assert!(!Format::Latex.fits_pictures());
        assert!(Format::Pdf.fits_pictures());
        assert!(Format::Docx.fits_pictures());
        assert!(Format::Epub.fits_pictures());

        let Some(pandoc) = tool("pandoc") else {
            return;
        };
        let dir = tempfile::tempdir().expect("note dir");
        std::fs::write(dir.path().join("cart.svg"), NAMED_CART_SVG).expect("write cart");
        let vault = crate::ProjectVault::for_directory(dir.path());
        let processed = crate::preprocess::preprocess(
            "![](cart.svg)\n",
            Some(dir.path()),
            &vault,
            &Default::default(),
        );
        let out_dir = tempfile::tempdir().expect("out dir");
        let output = out_dir.path().join("note.html");
        let conversion = Conversion {
            format: Format::Html,
            source: processed.text,
            drawings: processed.drawings,
            pictures: processed.pictures,
            svg_renderer: test_svg_renderer(),
            output: output.clone(),
            resource_directory: dir.path().to_path_buf(),
            bibliography: None,
            csl: None,
            pdf_engine: "typst".to_string(),
        };
        smol::block_on(convert(
            conversion,
            Tools {
                pandoc,
                pdf_engine: None,
            },
            |_| true,
        ))
        .expect("html export");
        let html = std::fs::read_to_string(&output).expect("read html");
        assert!(!html.contains("suzuri-picture"), "{html}");
    }

    #[test]
    fn the_folder_of_the_note_gets_no_file() {
        let dir = tempfile::tempdir().expect("note dir");
        std::fs::write(dir.path().join("cart.svg"), NAMED_CART_SVG).expect("write cart");
        let vault = crate::ProjectVault::for_directory(dir.path());
        let processed = crate::preprocess::preprocess(
            "![](cart.svg)\n\n![](missing.svg)\n",
            Some(dir.path()),
            &vault,
            &Default::default(),
        );
        let staging = tempfile::tempdir().expect("staging");
        let (rewritten, staged) = stage_pictures(
            &processed.text,
            &processed.pictures,
            dir.path(),
            staging.path(),
            Some(&test_svg_renderer()),
        )
        .expect("stage pictures");
        assert!(staged);
        assert!(rewritten.contains("![](missing.svg)"), "{rewritten}");

        let list_names = |folder: &Path| {
            let mut names: Vec<_> = std::fs::read_dir(folder)
                .expect("read dir")
                .map(|entry| entry.expect("entry").file_name())
                .collect();
            names.sort();
            names
        };
        assert_eq!(list_names(dir.path()), ["cart.svg"]);

        if let Some(pandoc) = tool("pandoc") {
            let out_dir = tempfile::tempdir().expect("out dir");
            let output = out_dir.path().join("note.docx");
            let conversion = Conversion {
                format: Format::Docx,
                source: processed.text,
                drawings: processed.drawings,
                pictures: processed.pictures,
                svg_renderer: test_svg_renderer(),
                output,
                resource_directory: dir.path().to_path_buf(),
                bibliography: None,
                csl: None,
                pdf_engine: "typst".to_string(),
            };
            smol::block_on(convert(
                conversion,
                Tools {
                    pandoc,
                    pdf_engine: None,
                },
                |_| true,
            ))
            .expect("docx export");
            assert_eq!(list_names(dir.path()), ["cart.svg"]);
        }
    }

    #[test]
    fn quotes_and_callouts_have_visible_left_rules_in_pdf() {
        let (Some(pandoc), Some(typst)) = (tool("pandoc"), tool("typst")) else {
            return;
        };
        let directory = tempfile::tempdir().expect("note directory");
        let vault = crate::ProjectVault::for_directory(directory.path());
        let mut missing = Vec::new();
        for (name, note) in [
            ("short", "> First paragraph.\n"),
            (
                "quote",
                "> First paragraph.\n>\n> Second paragraph.\n>\n> Third paragraph.\n",
            ),
            (
                "callout",
                "> [!note] Title\n> First paragraph.\n>\n> Second paragraph.\n>\n> Third paragraph.\n",
            ),
            (
                "metadata",
                "---\nheader-includes: |\n  ```{=typst}\n  #text[UniqueHeaderMarker]\n  ```\n---\n\n> First paragraph.\n>\n> Second paragraph.\n>\n> Third paragraph.\n",
            ),
        ] {
            let processed = crate::preprocess::preprocess(
                note,
                Some(directory.path()),
                &vault,
                &Default::default(),
            );
            let output = directory.path().join(format!("{name}.pdf"));
            let conversion = Conversion {
                format: Format::Pdf,
                source: processed.text,
                drawings: processed.drawings,
                pictures: processed.pictures,
                svg_renderer: test_svg_renderer(),
                output: output.clone(),
                resource_directory: directory.path().to_path_buf(),
                bibliography: None,
                csl: None,
                pdf_engine: "typst".to_string(),
            };
            smol::block_on(convert(
                conversion,
                Tools {
                    pandoc: pandoc.clone(),
                    pdf_engine: Some(typst.clone()),
                },
                |_| true,
            ))
            .expect("PDF typeset");
            let pdf = std::fs::read(output).expect("read PDF");
            let pages = pdf_viewer::page_glyphs(&pdf, 0..usize::MAX).expect("read PDF text");
            let texts: Vec<String> = pages
                .pages
                .iter()
                .map(|page| {
                    page.glyphs
                        .iter()
                        .map(|glyph| glyph.character.as_str())
                        .collect()
                })
                .collect();
            let quote_page = texts
                .iter()
                .position(|text| text.contains("First paragraph"));
            let marker_page = texts
                .iter()
                .position(|text| text.contains("UniqueHeaderMarker"));
            let Some(quote_page) = quote_page else {
                missing.push(format!("{name} lost first paragraph: {texts:?}"));
                continue;
            };
            if (name != "short"
                && (!texts[quote_page].contains("Second paragraph")
                    || !texts[quote_page].contains("Third paragraph")))
                || (name == "metadata" && marker_page.is_none())
            {
                missing.push(format!("{name} lost text: {texts:?}"));
            }
            let page = pdf_viewer::render_page_image(&pdf, quote_page, 800).expect("render PDF");
            let glyphs = &pages.pages[quote_page].glyphs;
            let quote_top = glyphs
                .iter()
                .find(|glyph| glyph.character.contains('F'))
                .expect("quote text")
                .y;
            let quote_glyphs: Vec<_> = glyphs.iter().filter(|glyph| glyph.y >= quote_top).collect();
            let text_left = quote_glyphs
                .iter()
                .map(|glyph| glyph.x)
                .fold(f32::INFINITY, f32::min)
                * 800.0
                / page.width;
            let text_top = quote_glyphs
                .iter()
                .map(|glyph| glyph.y)
                .fold(f32::INFINITY, f32::min)
                * 800.0
                / page.width;
            let text_bottom = quote_glyphs
                .iter()
                .map(|glyph| glyph.y + glyph.font_size)
                .fold(0.0, f32::max)
                * 800.0
                / page.width;
            let pixels = page.image.as_bytes(0).expect("page pixels");
            let height = pixels.len() / (800 * 4);
            let mut longest = 0;
            let left = (text_left as usize).saturating_sub(60);
            let right = (text_left as usize).saturating_sub(2);
            for x in left..right {
                let mut run = 0;
                for y in (text_top as usize).saturating_sub(12)
                    ..((text_bottom as usize) + 12).min(height)
                {
                    let pixel = &pixels[(y * 800 + x) * 4..][..4];
                    if pixel[0] < 230 && pixel[1] < 230 && pixel[2] < 230 {
                        run += 1;
                        longest = longest.max(run);
                    } else {
                        run = 0;
                    }
                }
            }
            let required = if name == "short" {
                (quote_glyphs
                    .iter()
                    .map(|glyph| glyph.font_size)
                    .fold(0.0, f32::max)
                    * 800.0
                    / page.width)
                    .ceil() as usize
                    + 1
            } else {
                25
            };
            if longest < required {
                missing.push(format!(
                    "{name}: longest vertical stroke was {longest} pixels; need {required}"
                ));
            }
        }
        assert!(missing.is_empty(), "{}", missing.join("\n"));
    }

    #[test]
    fn attributed_typst_quote_keeps_its_body_and_attribution() {
        let (Some(pandoc), Some(typst)) = (tool("pandoc"), tool("typst")) else {
            return;
        };
        let directory = tempfile::tempdir().expect("note directory");
        let vault = crate::ProjectVault::for_directory(directory.path());
        let note = "```{=typst}\n#quote(block: true, attribution: [Unique Attribution])[Unique Body]\n```\n";
        let processed = crate::preprocess::preprocess(
            note,
            Some(directory.path()),
            &vault,
            &Default::default(),
        );
        let output = directory.path().join("attribution.pdf");
        let conversion = Conversion {
            format: Format::Pdf,
            source: processed.text,
            drawings: processed.drawings,
            pictures: processed.pictures,
            svg_renderer: test_svg_renderer(),
            output: output.clone(),
            resource_directory: directory.path().to_path_buf(),
            bibliography: None,
            csl: None,
            pdf_engine: "typst".to_string(),
        };
        smol::block_on(convert(
            conversion,
            Tools {
                pandoc,
                pdf_engine: Some(typst),
            },
            |_| true,
        ))
        .expect("PDF typeset");
        let pdf = std::fs::read(output).expect("read PDF");
        let pages = pdf_viewer::page_glyphs(&pdf, 0..1).expect("read PDF text");
        let text = pages.pages[0]
            .glyphs
            .iter()
            .map(|glyph| glyph.character.as_str())
            .collect::<String>();
        assert!(
            text.contains("Unique Body") && text.contains("Unique Attribution"),
            "lost quote text: {text}"
        );
        let attribution = pages.pages[0]
            .glyphs
            .iter()
            .find(|glyph| glyph.character == "A")
            .expect("attribution");
        assert!(
            attribution.x > pages.pages[0].width / 2.0,
            "attribution starts at {} on page width {}",
            attribution.x,
            pages.pages[0].width
        );
    }

    #[test]
    fn a_page_with_named_colours_is_typeset() {
        let Some(pandoc) = tool("pandoc") else {
            return;
        };
        let Some(typst) = tool("typst") else {
            return;
        };

        let dir = tempfile::tempdir().expect("note dir");
        std::fs::write(dir.path().join("cart.svg"), NAMED_CART_SVG).expect("write cart");
        let vault = crate::ProjectVault::for_directory(dir.path());
        let processed = crate::preprocess::preprocess(
            "# Cart\n\n![](cart.svg){width=300}\n",
            Some(dir.path()),
            &vault,
            &Default::default(),
        );
        let out_dir = tempfile::tempdir().expect("out dir");
        let output = out_dir.path().join("cart.pdf");
        let conversion = Conversion {
            format: Format::Pdf,
            source: processed.text,
            drawings: processed.drawings,
            pictures: processed.pictures,
            svg_renderer: test_svg_renderer(),
            output: output.clone(),
            resource_directory: dir.path().to_path_buf(),
            bibliography: None,
            csl: None,
            pdf_engine: "typst".to_string(),
        };
        smol::block_on(convert(
            conversion,
            Tools {
                pandoc,
                pdf_engine: Some(typst),
            },
            |_| true,
        ))
        .expect("PDF typeset");

        let pdf_bytes = std::fs::read(&output).expect("read pdf");
        let page = pdf_viewer::render_page_image(&pdf_bytes, 0, 800)
            .expect("render PDF page 0")
            .image;
        let pixels = page.as_bytes(0).expect("page pixels");
        let mut dark_pixels = 0usize;
        let mut total_pixels = 0usize;
        for pixel in pixels.chunks_exact(4) {
            total_pixels += 1;
            if pixel[0] < 80 && pixel[1] < 80 && pixel[2] < 80 {
                dark_pixels += 1;
            }
        }
        assert!(dark_pixels > 50, "expected drawn lines on PDF page");
        // A filled black block over the cart would darken a huge fraction of the page.
        assert!(
            dark_pixels * 20 < total_pixels,
            "too many dark pixels ({dark_pixels}/{total_pixels}); looks like a black block"
        );
    }
}
