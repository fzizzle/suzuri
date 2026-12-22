//! Runs the number check over every Markdown note in a folder and prints how
//! many formulas it covers and how many it would mark. With `--show` it also
//! prints the marked formulas. Nothing is written anywhere.
//!
//!     cargo run -p math_render --example number_check_folder -- <folder> [--show]

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use math_render::{check_numbers, count_checked_pairs};

#[derive(Default)]
struct Counts {
    notes: usize,
    formulas: usize,
    checked: usize,
    marked: usize,
}

fn main() -> Result<()> {
    let mut folder = None;
    let mut show = false;
    for argument in std::env::args_os().skip(1) {
        if argument == "--show" {
            show = true;
        } else {
            folder = Some(PathBuf::from(argument));
        }
    }
    let folder = folder.context("usage: number_check_folder <folder> [--show]")?;

    let mut notes = Vec::new();
    collect_notes(&folder, &mut notes)?;
    notes.sort();

    let mut counts = Counts::default();
    for path in notes {
        let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        counts.notes += 1;
        for formula in formulas(&String::from_utf8_lossy(&bytes)) {
            counts.formulas += 1;
            if count_checked_pairs(&formula) == 0 {
                continue;
            }
            counts.checked += 1;
            if let Some(mismatch) = check_numbers(&formula) {
                counts.marked += 1;
                if show {
                    println!("{}", path.display());
                    println!("{}", formula.trim());
                    println!("row {}: {}\n", mismatch.row + 1, mismatch.description());
                }
            }
        }
    }
    println!("notes     {}", counts.notes);
    println!("formulas  {}", counts.formulas);
    println!("checked   {}", counts.checked);
    println!("marked    {}", counts.marked);
    Ok(())
}

/// Hidden folders hold an application's own files and deleted notes.
fn collect_notes(folder: &Path, notes: &mut Vec<PathBuf>) -> Result<()> {
    let entries =
        std::fs::read_dir(folder).with_context(|| format!("reading {}", folder.display()))?;
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        // Links are not followed, so a loop of them cannot trap the walk.
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_notes(&path, notes)?;
        } else if file_type.is_file() && path.extension().is_some_and(|extension| extension == "md")
        {
            notes.push(path);
        }
    }
    Ok(())
}

/// The `$…$` and `$$…$$` formulas of a note, by simpler rules than live
/// preview's: fenced code is left out, and the dollar signs of an inline
/// formula stand on one line, tight against it.
fn formulas(note: &str) -> Vec<String> {
    let mut formulas = Vec::new();
    let mut fence = None;
    let mut display: Option<String> = None;
    for line in note.lines() {
        // Formulas in a callout carry its marks on every line.
        let line = line.trim_start_matches([' ', '\t', '>']);
        if display.is_none() {
            let marker = ["```", "~~~"]
                .into_iter()
                .find(|marker| line.starts_with(marker));
            match (fence, marker) {
                (None, Some(marker)) => {
                    fence = Some(marker);
                    continue;
                }
                (Some(open), Some(marker)) if open == marker => {
                    fence = None;
                    continue;
                }
                (Some(_), _) => continue,
                (None, None) => {}
            }
        }
        for (index, part) in line.split("$$").enumerate() {
            if index > 0 {
                match display.take() {
                    Some(formula) => formulas.push(formula),
                    None => display = Some(String::new()),
                }
            }
            match &mut display {
                Some(formula) => formula.push_str(part),
                None => inline_formulas(part, &mut formulas),
            }
        }
        if let Some(formula) = &mut display {
            formula.push('\n');
        }
    }
    formulas
}

fn inline_formulas(text: &str, formulas: &mut Vec<String>) {
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('$') {
        rest = after;
        if before.ends_with('\\') || after.starts_with(char::is_whitespace) {
            continue;
        }
        let close = after.match_indices('$').map(|(end, _)| end).find(|&end| {
            let formula = &after[..end];
            !formula.is_empty()
                && !formula.ends_with('\\')
                && !formula.ends_with(char::is_whitespace)
                // Two prices in a sentence are not a formula.
                && !after[end + 1..].starts_with(|next: char| next.is_ascii_digit())
        });
        if let Some(end) = close {
            formulas.push(after[..end].to_string());
            rest = &after[end + 1..];
        }
    }
}
