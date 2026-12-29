//! A reviewer's trial, not to be kept: every small vault, whether a link that no later note could
//! take before a move can be taken by one after it.
use crate::rename::tests::RULES;
use crate::*;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    time::Instant,
};
use util::paths::normalize_path;

#[allow(dead_code, unused_imports)]
#[path = "trial_old.rs"]
mod old;

type Vault = BTreeSet<PathBuf>;

/// Where a note looks names up: the vault around it, or the opened folder that holds it, whichever
/// is wider. The last of `roots` is the vault where it is not opened itself.
#[derive(Clone)]
struct Roots {
    opened: Vec<PathBuf>,
    vault: Option<PathBuf>,
}

fn root_of<'a>(roots: &'a Roots, path: &Path) -> &'a Path {
    let deepest = roots.opened.iter().filter(|root| path.starts_with(root));
    let deepest = deepest.max_by_key(|root| root.components().count());
    roots
        .vault
        .iter()
        .filter(|vault| path.starts_with(vault))
        .chain(deepest)
        .min_by_key(|root| root.components().count())
        .unwrap()
}

/// What the app lists: the notes of every opened folder, and the names under one of them.
fn listing(vault: &Vault, roots: &Roots, searched: &[&Path]) -> Files {
    let mut files = Files::default();
    for root in &roots.opened {
        for path in vault {
            if let Ok(inside) = path.strip_prefix(root)
                && is_markdown(path)
            {
                let inside = inside.to_string_lossy().into_owned();
                files.notes.push((inside, path.clone()));
            }
        }
    }
    for path in vault
        .iter()
        .filter(|path| searched.iter().any(|root| path.starts_with(root)))
    {
        let name = name_key(&path.file_name().unwrap().to_string_lossy());
        files.named.entry(name).or_default().push(path.clone());
    }
    files
}

/// Where the one link of a note leads: by a click, or for the property by the Line.
fn leads(vault: &Vault, roots: &Roots, note: &Path, text: &str) -> Option<PathBuf> {
    let link = destinations(text).into_iter().next()?;
    let target = link.target(text);
    let files = listing(vault, roots, &[root_of(roots, note)]);
    if link.written == Written::Property {
        let notes = files.notes.iter().map(|(_, full)| full);
        return named_by_line(&target, note, notes, |full| full.as_path()).cloned();
    }
    let there = |path: &Path| {
        let path = normalize_path(path);
        vault.contains(&path).then_some(path)
    };
    files.follow(&target, link.written, note.parent(), &there)
}

/// The later files of the name that take the link away from `file`.
fn takers(
    vault: &Vault,
    roots: &Roots,
    note: &Path,
    text: &str,
    file: &Path,
    later: &[PathBuf],
) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for place in later {
        let path = place.join(file.file_name().unwrap());
        if vault.contains(&path) || root_of(roots, &path) != root_of(roots, note) {
            continue;
        }
        let mut more = vault.clone();
        more.insert(path.clone());
        if leads(&more, roots, note, text).as_deref() != Some(file) {
            found.push(path);
        }
    }
    found
}

fn write(kind: &str, path: &str) -> String {
    let short = path.trim_end_matches(".md");
    let address = path.replace('#', "%23").replace(' ', "%20");
    match kind {
        "[[ ]]" => format!("[[{short}]]"),
        "[[ .md]]" => format!("[[{path}]]"),
        "![[ ]]" => format!("![[{short}]]"),
        "[t]( )" => format!("[t]({address})"),
        "book:" => format!("---\nbook: {short}\n---\n$a = b$\n"),
        _ => unreachable!(),
    }
}

fn way(folder: &Path, file: &Path) -> String {
    let shared = folder
        .components()
        .zip(file.components())
        .take_while(|(left, right)| left == right)
        .count();
    let up = folder.components().skip(shared).map(|_| "..".to_string());
    let down = file
        .components()
        .skip(shared)
        .map(|part| part.as_os_str().to_string_lossy().into_owned());
    up.chain(down).collect::<Vec<_>>().join("/")
}

/// Every spelling that this trial can think of.
fn ways(roots: &Roots, note: &Path, file: &Path) -> Vec<(&'static str, String)> {
    let from_note = way(note.parent().unwrap(), file);
    let mut found = vec![("from the note", from_note)];
    for root in roots
        .opened
        .iter()
        .map(PathBuf::as_path)
        .chain([root_of(roots, note)])
    {
        if let Ok(inside) = file.strip_prefix(root) {
            let inside = inside.to_string_lossy().into_owned();
            if !found.iter().any(|(_, known)| *known == inside) {
                found.push(("from an opened folder", inside));
            }
        }
    }
    found
}

#[derive(Default)]
struct Tally {
    count: usize,
    example: Option<(usize, String)>,
}

impl Tally {
    fn add(&mut self, size: usize, example: impl FnOnce() -> String) {
        self.count += 1;
        if self.example.as_ref().is_none_or(|(least, _)| size < *least) {
            self.example = Some((size, example()));
        }
    }
}

struct Case<'a> {
    folders: &'a [&'a str],
    roots: &'a [&'a str],
    vault: Option<&'a str>,
    readers: &'a [&'a str],
    moves: &'a [(&'a str, &'a str)],
    /// Where a later file of the name can come.
    later: &'a [&'a str],
    kinds: &'a [&'a str],
    name: &'a str,
}

fn every_vault(called: &str, case: Case) {
    let at = |path: &str| normalize_path(&Path::new("/v").join(path));
    let roots = Roots {
        opened: case.roots.iter().map(|root| at(root)).collect(),
        vault: case.vault.map(at),
    };
    let looked_under = |note: &Path| root_of(&roots, note).to_path_buf();
    let everywhere = roots
        .opened
        .iter()
        .chain(&roots.vault)
        .map(PathBuf::as_path)
        .collect::<Vec<_>>();
    let later = case
        .later
        .iter()
        .map(|folder| at(folder))
        .collect::<Vec<_>>();
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    let (mut looked, mut firm, mut left) = (0, 0, 0);
    let started = Instant::now();
    for chosen in 1..1usize << case.folders.len() {
        let files = case
            .folders
            .iter()
            .enumerate()
            .filter(|(index, _)| chosen & 1 << index != 0)
            .map(|(_, folder)| at(folder).join(case.name))
            .collect::<Vault>();
        for reader in case.readers {
            let reader = at(reader);
            let mut vault = files.clone();
            vault.insert(reader.clone());
            for (from, to) in case.moves {
                let (from, to) = (at(from), at(to));
                if roots.opened.contains(&from) {
                    continue;
                }
                let is_there = vault.iter().any(|path| path.starts_with(&from));
                if !is_there || vault.iter().any(|path| path.starts_with(&to)) {
                    continue;
                }
                let moved = Move {
                    from: from.clone(),
                    to: to.clone(),
                };
                let moves = vec![moved];
                let moved_vault = vault
                    .iter()
                    .map(|path| after_moves(&moves, path))
                    .collect::<Vault>();
                let reader_after = after_moves(&moves, &reader);
                let searched = root_of(&roots, &from).to_path_buf();
                let on_disk = |path: &Path| vault.contains(path);
                let new = Renaming::new(
                    listing(&vault, &roots, &everywhere),
                    HashMap::new(),
                    moves.clone(),
                    roots.opened.clone(),
                    &looked_under,
                    &on_disk,
                    RULES,
                );
                let before = old::Renaming::new(
                    listing(&vault, &roots, &[&searched]),
                    HashMap::new(),
                    vec![old::Move { from, to }],
                    roots.opened.clone(),
                    searched.clone(),
                    &on_disk,
                    old::LineRules {
                        names_a_book: RULES.names_a_book,
                        finds_formulas: RULES.finds_formulas,
                        book_near: RULES.book_near,
                    },
                );
                for file in &files {
                    for kind in case.kinds {
                        for (spelled, path) in ways(&roots, &reader, file) {
                            if !path.contains('/') {
                                continue;
                            }
                            let text = write(kind, &path);
                            if leads(&vault, &roots, &reader, &text).as_ref() != Some(file) {
                                continue;
                            }
                            looked += 1;
                            let was_firm =
                                takers(&vault, &roots, &reader, &text, file, &later).is_empty();
                            firm += was_firm as usize;
                            let file_after = after_moves(&moves, file);
                            let written = |edits: Vec<(std::ops::Range<usize>, String)>| {
                                edited(&text, &edits)
                            };
                            let results = [
                                (
                                    "8014",
                                    before
                                        .note(&text, &reader)
                                        .map(written)
                                        .map_err(|refusal| format!("{refusal:?}")),
                                ),
                                (
                                    "new",
                                    new.note(&text, &reader)
                                        .map(written)
                                        .map_err(|refusal| format!("{refusal:?}")),
                                ),
                            ];
                            if results[0].1.is_ok() && results[1].1.is_err() {
                                tallies
                                    .entry(format!("NEW REFUSAL {kind}"))
                                    .or_default()
                                    .add(vault.len(), || {
                                        format!("{vault:?} {moves:?} {reader:?}: {text:?}")
                                    });
                            }
                            for (which, result) in &results {
                                let example = |more: String| {
                                    format!(
                                        "{:?}, {} to {}, in {}: {text:?} becomes {result:?}{more}",
                                        files
                                            .iter()
                                            .map(|file| file.strip_prefix("/v").unwrap())
                                            .collect::<Vec<_>>(),
                                        moves[0].from.display(),
                                        moves[0].to.display(),
                                        reader.display(),
                                    )
                                };
                                let Ok(after) = result else {
                                    tallies
                                        .entry(format!("{which}: refused, {kind}"))
                                        .or_default()
                                        .add(vault.len(), || example(String::new()));
                                    continue;
                                };
                                let found = leads(&moved_vault, &roots, &reader_after, after);
                                if found.as_ref() != Some(&file_after) {
                                    tallies
                                        .entry(format!("{which}: WRONG, {kind}"))
                                        .or_default()
                                        .add(vault.len(), || example(format!(" leads {found:?}")));
                                    continue;
                                }
                                if *after != text {
                                    let stays = leads(&moved_vault, &roots, &reader_after, &text)
                                        .as_ref()
                                        == Some(&file_after);
                                    let stays_firm = stays
                                        && takers(
                                            &moved_vault,
                                            &roots,
                                            &reader_after,
                                            &text,
                                            &file_after,
                                            &later,
                                        )
                                        .is_empty();
                                    let what = match (stays, stays_firm) {
                                        (_, true) => "rewritten, though the old words were FIRM",
                                        (true, _) => "rewritten, the old words led there loosely",
                                        _ => "rewritten, as it had to be",
                                    };
                                    tallies
                                        .entry(format!("{which}: {what}, {kind}"))
                                        .or_default()
                                        .add(vault.len(), || example(String::new()));
                                }
                                if !was_firm {
                                    continue;
                                }
                                let taken = takers(
                                    &moved_vault,
                                    &roots,
                                    &reader_after,
                                    after,
                                    &file_after,
                                    &later,
                                );
                                if taken.is_empty() {
                                    continue;
                                }
                                left += 1;
                                let better = ways(&roots, &reader_after, &file_after)
                                    .into_iter()
                                    .map(|(_, path)| write(kind, &path))
                                    .find(|text| {
                                        leads(&moved_vault, &roots, &reader_after, text).as_ref()
                                            == Some(&file_after)
                                            && takers(
                                                &moved_vault,
                                                &roots,
                                                &reader_after,
                                                text,
                                                &file_after,
                                                &later,
                                            )
                                            .is_empty()
                                    });
                                let is_same = if *after == text { "left" } else { "respelled" };
                                let has_better = match &better {
                                    Some(_) => "a firm spelling exists",
                                    None => "NO firm spelling exists",
                                };
                                tallies
                                    .entry(format!(
                                        "{which}: LOOSE, {is_same}, {kind} {spelled}, {has_better}"
                                    ))
                                    .or_default()
                                    .add(vault.len() * 10 + taken.len(), || {
                                        example(format!(", taken by {taken:?}, better {better:?}"))
                                    });
                            }
                        }
                    }
                }
            }
        }
        if started.elapsed().as_secs() > 50 {
            println!("TRIAL FIRM {called}: STOPPED at vault {chosen}");
            break;
        }
    }
    println!(
        "TRIAL FIRM {called}: {looked} links, {firm} of them firm before, {left} findings, {:.1} s",
        started.elapsed().as_secs_f32()
    );
    for (what, tally) in tallies {
        println!(
            "TRIAL FIRM {called}: {what}: {} times, as {}",
            tally.count,
            tally.example.unwrap().1
        );
    }
    panic!("printed on purpose");
}

const KINDS: &[&str] = &["[[ ]]", "[[ .md]]", "![[ ]]", "[t]( )", "book:"];

const ONE: Case<'static> = Case {
    folders: &["", "Flow", "sub", "sub/Flow", "Heat"],
    roots: &["."],
    vault: None,
    readers: &["R.md", "sub/R.md", "Flow/R.md", "deep/R.md"],
    moves: &[
        ("Flow", "sub/Flow"),
        ("sub/Flow", "Flow"),
        ("Flow", "Warm"),
        ("Flow", "deep/Flow"),
        ("sub", "Heat/sub"),
        ("R.md", "sub/R.md"),
        ("sub/R.md", "R.md"),
        ("sub/R.md", "deep/R.md"),
    ],
    later: &[
        "", "Flow", "sub", "sub/Flow", "Heat", "Algebra", "deep", "Heat/sub", "a/b/c",
    ],
    kinds: KINDS,
    name: "Notes.md",
};

macro_rules! by_reader {
    ($($name:ident $called:literal $readers:expr, $case:expr;)*) => {$(
        #[test]
        fn $name() {
            every_vault($called, Case { readers: $readers, ..$case });
        }
    )*};
}

by_reader! {
    trial_firm_one_folder_top "one folder, note at the top" &["R.md"], ONE;
    trial_firm_one_folder_sub "one folder, note in sub" &["sub/R.md"], ONE;
    trial_firm_one_folder_flow "one folder, note in Flow" &["Flow/R.md"], ONE;
    trial_firm_one_folder_deep "one folder, note in deep" &["deep/R.md"], ONE;
    trial_firm_two_top "two folders, note at the top of two" &["two/R.md"], TWO;
    trial_firm_two_sub "two folders, note in two/sub" &["two/sub/R.md"], TWO;
    trial_firm_two_flow "two folders, note in two/Flow" &["two/Flow/R.md"], TWO;
    trial_firm_two_other "two folders, note in one" &["one/R.md"], TWO;
    trial_firm_two_other_flow "two folders, note in one/Flow" &["one/Flow/R.md"], TWO;
    trial_firm_vault_top "two folders in one vault, note in two" &["two/R.md"], Case { vault: Some("."), ..TWO };
    trial_firm_vault_sub "two folders in one vault, note in two/sub" &["two/sub/R.md"], Case { vault: Some("."), ..TWO };
    trial_firm_vault_other "two folders in one vault, note in one" &["one/R.md"], Case { vault: Some("."), ..TWO };
    trial_firm_part_sub "only sub is opened, in a vault" &["sub/R.md"], PART;
    trial_firm_part_flow "only sub is opened, in a vault, note in sub/Flow" &["sub/Flow/R.md"], PART;
    trial_firm_nested_top "sub opened beside the whole, note at the top" &["R.md"], NESTED;
    trial_firm_nested_sub "sub opened beside the whole, note in sub" &["sub/R.md"], NESTED;
    trial_firm_two_picture_two "two folders, picture, note in two" &["two/R.md", "two/sub/R.md"], Case { kinds: &["![[ ]]", "[t]( )"], name: "pic.png", ..TWO };
    trial_firm_two_picture_one "two folders, picture, note in one" &["one/R.md", "one/Flow/R.md"], Case { kinds: &["![[ ]]", "[t]( )"], name: "pic.png", ..TWO };
}

#[test]
fn trial_firm_picture() {
    every_vault(
        "picture",
        Case {
            kinds: &["![[ ]]", "[t]( )"],
            name: "pic.png",
            ..ONE
        },
    );
}

#[test]
fn trial_firm_sign_in_the_folder() {
    every_vault(
        "folder with #",
        Case {
            moves: &[
                ("Flow", "C#/Flow"),
                ("Flow", "C#"),
                ("sub/Flow", "sub/C#"),
                ("Flow", "a|b/Flow"),
                ("Flow", "a]]b/Flow"),
            ],
            ..ONE
        },
    );
}

const TWO: Case<'static> = Case {
    folders: &[
        "one",
        "one/Flow",
        "one/sub/Flow",
        "two",
        "two/Flow",
        "two/sub/Flow",
    ],
    roots: &["one", "two"],
    vault: None,
    readers: &[],
    moves: &[
        ("two/Flow", "two/sub/Flow"),
        ("one/Flow", "one/sub/Flow"),
        ("two/Flow", "two/Warm"),
        ("two/R.md", "two/sub/R.md"),
        ("two/sub/Flow", "two/Flow"),
        ("two/sub/R.md", "two/R.md"),
        ("one/Flow", "two/sub/Flow"),
        ("two/Flow", "one/sub/Flow"),
        ("two/sub/Flow", "one/Flow"),
        ("one/R.md", "two/R.md"),
        ("two/R.md", "one/R.md"),
        ("two/sub/R.md", "one/sub/R.md"),
        ("one/Flow", "two/Warm"),
    ],
    later: &[
        "one",
        "one/Flow",
        "one/sub/Flow",
        "one/Heat",
        "two",
        "two/Flow",
        "two/sub/Flow",
        "two/Heat",
        "two/sub",
        "two/a/b/c",
        "one/a/b/c",
    ],
    kinds: KINDS,
    name: "Notes.md",
};

const PART: Case<'static> = Case {
    roots: &["sub"],
    vault: Some("."),
    folders: &["", "Flow", "sub", "sub/Flow", "sub/in/Flow"],
    moves: &[
        ("sub/Flow", "sub/in/Flow"),
        ("sub/in/Flow", "sub/Flow"),
        ("sub/Flow", "sub/Warm"),
        ("sub/R.md", "sub/in/R.md"),
        ("sub/Flow/R.md", "sub/R.md"),
    ],
    later: &[
        "",
        "Flow",
        "sub",
        "sub/Flow",
        "sub/in/Flow",
        "sub/Heat",
        "Heat",
        "sub/a/b/c",
    ],
    ..ONE
};

const NESTED: Case<'static> = Case {
    roots: &[".", "sub"],
    ..ONE
};

/// How long the planner takes for a note with many links to what moves.
#[test]
fn trial_firm_time() {
    for count in [50, 200, 800] {
        let files = (0..count)
            .map(|index| PathBuf::from(format!("/v/Flow/N{index}.md")))
            .chain([PathBuf::from("/v/R.md")])
            .collect::<Vault>();
        for (kind, text) in [
            (
                "[[ ]]",
                (0..count)
                    .map(|index| format!("- [[Flow/N{index}]] and some more words of this row\n"))
                    .collect::<String>(),
            ),
            (
                "[t]( )",
                (0..count)
                    .map(|index| format!("- [t](Flow/N{index}.md) and some more words of it\n"))
                    .collect::<String>(),
            ),
        ] {
            let roots = Roots {
                opened: vec![PathBuf::from("/v")],
                vault: None,
            };
            let looked = |_: &Path| PathBuf::from("/v");
            let (from, to) = (PathBuf::from("/v/Flow"), PathBuf::from("/v/sub/Flow"));
            let on_disk = |path: &Path| files.contains(path);
            let new = Renaming::new(
                listing(&files, &roots, &[&roots.opened[0]]),
                HashMap::new(),
                vec![Move {
                    from: from.clone(),
                    to: to.clone(),
                }],
                roots.opened.clone(),
                &looked,
                &on_disk,
                RULES,
            );
            let before = old::Renaming::new(
                listing(&files, &roots, &[&roots.opened[0]]),
                HashMap::new(),
                vec![old::Move { from, to }],
                roots.opened.clone(),
                roots.opened[0].clone(),
                &on_disk,
                old::LineRules {
                    names_a_book: RULES.names_a_book,
                    finds_formulas: RULES.finds_formulas,
                    book_near: RULES.book_near,
                },
            );
            let start = Instant::now();
            let read = destinations(&text).len();
            let reading = start.elapsed();
            let start = Instant::now();
            let was = before.note(&text, Path::new("/v/R.md")).unwrap().len();
            let old_time = start.elapsed();
            let start = Instant::now();
            let is = new.note(&text, Path::new("/v/R.md")).unwrap().len();
            println!(
                "TRIAL TIME {kind} {count} links, {} bytes: one reading {reading:?} ({read}), 8014 {old_time:?} for {was} edits, new {:?} for {is} edits",
                text.len(),
                start.elapsed()
            );
        }
    }
    panic!("printed on purpose");
}
