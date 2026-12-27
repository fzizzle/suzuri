//! Typesets a page that another crate has laid out: Markdown for the text, Typst for what goes
//! ahead of it. The way of an export to a PDF, with the page's own look in place of Pandoc's.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use gpui::{App, Entity, SvgRenderer};
use project::Project;
use typeset_preview::Downloader;

use crate::{
    ProjectVault,
    pandoc::{self, Format, READER, Tools},
    preprocess::{self, Drawing, Picture},
};

/// A file that the page names.
#[derive(Clone, Debug, PartialEq)]
pub struct PageFile {
    pub name: String,
    pub content: Vec<u8>,
}

/// Markdown of a note in the dialect that Pandoc reads.
pub struct PageText {
    pub markdown: String,
    drawings: Vec<Drawing>,
    pictures: Vec<Picture>,
    svg_renderer: SvgRenderer,
}

impl PageText {
    /// `markdown` is a piece of the note in `directory`. Citations stay as they are written.
    pub fn new(markdown: &str, directory: &Path, project: &Entity<Project>, cx: &App) -> Self {
        let vault = ProjectVault::from_project(project, cx);
        let processed =
            preprocess::preprocess(markdown, Some(directory), &vault, &Default::default());
        Self {
            markdown: processed.text,
            drawings: processed.drawings,
            pictures: processed.pictures,
            svg_renderer: cx.svg_renderer(),
        }
    }
}

pub struct Page {
    pub text: PageText,
    /// Typst that goes ahead of the text.
    pub opening: String,
    pub files: Vec<PageFile>,
    /// Where the text finds its pictures.
    pub directory: PathBuf,
    pub output: PathBuf,
}

/// What has to be downloaded before a page can be typeset, for asking first.
pub fn page_needs() -> Option<&'static str> {
    pandoc::pending_download(Format::Pdf, "typst")
}

/// Writes the page as a PDF.
pub async fn typeset_page(page: Page, http: Downloader) -> Result<()> {
    let tools = pandoc::ensure_tools(Format::Pdf, "typst", http).await?;
    typeset_with(page, tools).await
}

pub(crate) async fn typeset_with(page: Page, tools: Tools) -> Result<()> {
    let staging = tempfile::tempdir().context("creating a temporary directory for the page")?;
    let typst = tools.pdf_engine.context("there is no Typst")?;
    let markdown = pandoc::stage_drawings(
        &page.text.markdown,
        &page.text.drawings,
        &page.directory,
        staging.path(),
        None,
    )?;
    let (markdown, _) = pandoc::stage_pictures(
        &markdown,
        &page.text.pictures,
        &page.directory,
        staging.path(),
        Some(&page.text.svg_renderer),
    )?;
    for file in &page.files {
        std::fs::write(staging.path().join(&file.name), &file.content)
            .with_context(|| format!("writing {}", file.name))?;
    }
    std::fs::write(staging.path().join("page.md"), markdown).context("writing the page")?;
    let resources = std::env::join_paths([Path::new("."), staging.path()])
        .context("looking for pictures in the note's folder")?;

    let mut command = util::command::new_command(&tools.pandoc);
    command
        .arg("--from")
        // A picture with a name would get a caption and a number.
        .arg(format!("{READER}-implicit_figures"))
        // Rows wider than this get columns of equal width in place of what their words need.
        .args(["--to", "typst", "--wrap", "none", "--columns", "10000"])
        .arg("--resource-path")
        .arg(resources)
        .arg("--extract-media")
        .arg(staging.path())
        .arg("--output")
        .arg(staging.path().join("text.typ"))
        .arg(staging.path().join("page.md"))
        .current_dir(&page.directory);
    run(&mut command, "Pandoc").await?;

    let text = std::fs::read_to_string(staging.path().join("text.typ"))
        .context("reading what Pandoc wrote")?;
    // Pandoc names the pictures by their whole path, and Typst only sees its own folder.
    let folder = format!("{}/", staging.path().display());
    let text = text
        .replace(&folder, "")
        .replace(&folder.replace('\\', "/"), "");
    let source = staging.path().join("page.typ");
    std::fs::write(&source, format!("{}\n{text}", page.opening)).context("writing the page")?;
    if let Some(folder) = page.output.parent() {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("creating {}", folder.display()))?;
    }
    let mut command = util::command::new_command(&typst);
    command
        .arg("compile")
        .arg("--root")
        .arg(staging.path())
        .arg(&source)
        .arg(&page.output);
    run(&mut command, "Typst").await
}

async fn run(command: &mut util::command::Command, name: &str) -> Result<()> {
    let output = command
        .output()
        .await
        .with_context(|| format!("running {name}"))?;
    if output.status.success() {
        return Ok(());
    }
    bail!(
        "{}",
        pandoc::failure_message(&output.stderr, &output.stdout)
    );
}
