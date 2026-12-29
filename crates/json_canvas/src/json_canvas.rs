//! A read-only viewer for JSON Canvas files (`.canvas`, the format Obsidian's
//! Canvas uses): cards for notes, text, images, and links, joined by arrows.
//!
//! The file is read through the project's buffer for it, so the view follows
//! every change to the file: an agent rewriting it on disk, or an edit in
//! the JSON editor that "Edit JSON" opens beside it.

mod canvas_model;

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Result;
use editor::Editor;
use file_icons::FileIcons;
use gpui::{
    AbsoluteLength, AnyElement, App, AppContext as _, Bounds, Context, DefiniteLength, Entity,
    EventEmitter, FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, Length,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement,
    PathBuilder, PinchEvent, Pixels, Point, Render, ScrollDelta, ScrollEvent, SharedString, Styled,
    StyledImage as _, Subscription, Task, Window, actions, canvas, div, img, point, px, relative,
    rems, rgb, size,
};
use language::{Buffer, BufferEvent, LanguageRegistry};
use markdown::{Markdown, MarkdownElement, MarkdownFont, MarkdownStyle};
use markdown_live_preview::{
    FormulaText, NoteCovers, PieceFormulas, card_column, display_formula, display_key,
    text_is_covered, wikilink_link_text,
};
use project::{Project, ProjectEntryId, ProjectItem, ProjectPath};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use theme::ActiveTheme as _;
use ui::utils::WithRemSize;
use ui::{
    Color, Icon, IconButton, IconName, IconSize, Label, LabelCommon as _, Tooltip, h_flex,
    prelude::*,
};
use unicode_normalization::UnicodeNormalization as _;
use util::ResultExt as _;
use workspace::item::{Item, ItemEvent, TabContentParams};
use workspace::{ItemNavHistory, Pane, SplitDirection, Workspace, WorkspaceId};

use canvas_model::{Canvas, CanvasColor, EdgeCurve, Node, NodeKind, Side, side_direction};

actions!(
    json_canvas,
    [
        /// Zooms the canvas in.
        ZoomIn,
        /// Zooms the canvas out.
        ZoomOut,
        /// Zooms and pans so the whole canvas fits the view.
        ZoomToFit,
        /// Opens the canvas file as JSON in a split beside the canvas.
        EditJson,
    ]
);

pub fn init(cx: &mut App) {
    workspace::register_project_item::<CanvasView>(cx);
}

pub fn is_canvas_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("canvas"))
}

pub struct CanvasItem {
    buffer: Entity<Buffer>,
    project_path: ProjectPath,
    abs_path: PathBuf,
    /// What `file` paths in the canvas are relative to. Obsidian writes them
    /// relative to the vault, and the nearest thing here is the folder the
    /// project opened.
    vault_root: PathBuf,
}

impl CanvasItem {
    fn file_name(&self) -> &str {
        self.abs_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("untitled.canvas")
    }
}

impl ProjectItem for CanvasItem {
    fn try_open(
        project: &Entity<Project>,
        path: &ProjectPath,
        cx: &mut App,
    ) -> Option<Task<Result<Entity<Self>>>> {
        let worktree = project.read(cx).worktree_for_id(path.worktree_id, cx)?;
        // A file opened on its own is a worktree whose only entry has an
        // empty relative path, so the extension is only on the absolute path.
        let abs_path = worktree.read(cx).absolutize(&path.path);
        if !is_canvas_path(&abs_path) {
            return None;
        }
        let worktree_root = worktree.read(cx).abs_path().to_path_buf();
        let vault_root = if worktree_root == abs_path {
            abs_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(worktree_root)
        } else {
            worktree_root
        };
        let project_path = path.clone();
        let open_buffer = project.update(cx, |project, cx| {
            project.open_buffer(project_path.clone(), cx)
        });
        Some(cx.spawn(async move |cx| {
            let buffer = open_buffer.await?;
            Ok(cx.new(|_| CanvasItem {
                buffer,
                project_path,
                abs_path,
                vault_root,
            }))
        }))
    }

    fn entry_id(&self, cx: &App) -> Option<ProjectEntryId> {
        ProjectItem::entry_id(self.buffer.read(cx), cx)
    }

    fn project_path(&self, _cx: &App) -> Option<ProjectPath> {
        Some(self.project_path.clone())
    }

    fn is_dirty(&self) -> bool {
        // The viewer never edits. Unsaved JSON edits belong to the editor
        // that made them, which prompts for them itself.
        false
    }
}

/// The text of a card. A paragraph that is one formula is drawn as a formula, as on a page; the
/// rest goes to the markdown renderer, with each `[[link]]` drawn as the name it links to.
struct CardBody {
    source: SharedString,
    languages: Arc<LanguageRegistry>,
    blocks: Vec<CardBlock>,
}

enum CardBlock {
    Markdown(Entity<Markdown>),
    Formula(SharedString),
    /// A paragraph of words and formulas, one entry per line.
    Sentence(Vec<FormulaText>),
}

/// One part of a card's text, before it is made into a block.
enum Part {
    Markdown(SharedString),
    Formula(SharedString),
    Sentence(Vec<FormulaText>),
}

impl CardBody {
    fn new(source: SharedString, languages: Arc<LanguageRegistry>, cx: &mut App) -> Self {
        let mut body = Self {
            source: SharedString::default(),
            languages,
            blocks: Vec::new(),
        };
        body.reset(source, cx);
        body
    }

    fn reset(&mut self, source: SharedString, cx: &mut App) {
        // Markdown is parsed in the background, so a new one is empty for a moment. The old markdown
        // keeps its text in view until the new text is parsed, so it goes to the new markdown in order.
        let mut old =
            std::mem::take(&mut self.blocks)
                .into_iter()
                .filter_map(|block| match block {
                    CardBlock::Markdown(markdown) => Some(markdown),
                    CardBlock::Formula(_) | CardBlock::Sentence(_) => None,
                });
        let languages = self.languages.clone();
        for part in card_parts(&source) {
            let block = match part {
                Part::Markdown(text) => match old.next() {
                    Some(markdown) => {
                        markdown.update(cx, |markdown, cx| markdown.reset(text, cx));
                        CardBlock::Markdown(markdown)
                    }
                    None => CardBlock::Markdown(
                        cx.new(|cx| Markdown::new(text, Some(languages.clone()), None, cx)),
                    ),
                },
                Part::Formula(latex) => CardBlock::Formula(latex),
                Part::Sentence(lines) => CardBlock::Sentence(lines),
            };
            self.blocks.push(block);
        }
        self.source = source;
    }
}

/// The parts of a card's text: each paragraph of words and formulas or one formula, and between them
/// the markdown. The parser reads the whole text once; its events are the words.
fn card_parts(source: &str) -> Vec<Part> {
    let options =
        markdown::parser::PARSE_OPTIONS.union(Options::ENABLE_MATH | Options::ENABLE_WIKILINKS);
    let (events, ranges): (Vec<_>, Vec<_>) =
        Parser::new_ext(source, options).into_offset_iter().unzip();
    let mut parts = Vec::new();
    let mut markdown = String::new();
    let mut copied = 0;
    let mut depth = 0;
    let mut index = 0;
    while index < events.len() {
        let range = ranges[index].clone();
        // A top-level paragraph is taken whole, so its events are not read again.
        if let Event::Start(Tag::Paragraph) = events[index]
            && depth == 0
            && let Some(offset) = events[index..]
                .iter()
                .position(|event| matches!(event, Event::End(TagEnd::Paragraph)))
            && let Some(part) = paragraph_part(&events[index + 1..index + offset])
        {
            markdown.push_str(&source[copied..range.start]);
            push_markdown(&mut markdown, &mut parts, options);
            parts.push(part);
            copied = ranges[index + offset].end;
            index += offset + 1;
            continue;
        }
        match &events[index] {
            Event::Start(tag) => {
                if let Tag::Link {
                    link_type: LinkType::WikiLink { .. },
                    ..
                } = tag
                {
                    // Only what the parser reads as a link: code keeps its brackets.
                    markdown.push_str(&source[copied..range.start]);
                    markdown.push_str(&wikilink_link_text(&source[range.clone()]));
                    copied = range.end;
                }
                depth += 1;
            }
            Event::End(_) => depth -= 1,
            _ => {}
        }
        index += 1;
    }
    markdown.push_str(&source[copied..]);
    push_markdown(&mut markdown, &mut parts, options);
    if parts.len() > 1 {
        with_definitions(source, options, &mut parts);
    }
    parts
}

/// The part of a top-level paragraph: one display formula is a formula; words with formulas in
/// them are a sentence, when [`FormulaText::lines_of`] reads them; anything else is Markdown.
fn paragraph_part(events: &[Event<'_>]) -> Option<Part> {
    if let [Event::DisplayMath(latex)] = events {
        return Some(Part::Formula(latex.to_string().into()));
    }
    FormulaText::lines_of(events).map(Part::Sentence)
}

/// Adds the markdown gathered so far as a part, unless it draws nothing: blank, or only
/// definitions of links.
fn push_markdown(markdown: &mut String, parts: &mut Vec<Part>, options: Options) {
    if Parser::new_ext(markdown.as_str(), options).next().is_some() {
        parts.push(Part::Markdown(markdown.as_str().into()));
    }
    markdown.clear();
}

/// Puts the definitions of the whole text in front of each markdown part, so that a link in one
/// part is known in the others. A definition draws nothing. They are sorted by place, because
/// the parser keeps them in a map whose order changes at each parse.
fn with_definitions(source: &str, options: Options, parts: &mut [Part]) {
    let mut spans: Vec<std::ops::Range<usize>> = Parser::new_ext(source, options)
        .reference_definitions()
        .iter()
        .map(|(_, definition)| definition.span.clone())
        .collect();
    spans.sort_by_key(|span| span.start);
    let definitions: String = spans
        .iter()
        .map(|span| format!("{}\n", &source[span.clone()]))
        .collect();
    if definitions.is_empty() {
        return;
    }
    for part in parts {
        if let Part::Markdown(text) = part {
            *text = format!("{definitions}\n{text}").into();
        }
    }
}

/// What a card shows besides its frame, built once per node and rebuilt
/// only when the node's own content changes.
enum CardContent {
    Text(Entity<CardBody>),
    Note {
        body: Entity<CardBody>,
        project_path: ProjectPath,
        _load: Task<()>,
    },
    Image {
        abs_path: PathBuf,
        project_path: ProjectPath,
    },
    OtherFile {
        project_path: ProjectPath,
        name: SharedString,
    },
    Missing {
        path: SharedString,
    },
    None,
}

struct Card {
    /// The node content this card was built from, to tell on reload whether
    /// it can be kept.
    source: NodeKind,
    content: CardContent,
}

struct Drag {
    start: Point<Pixels>,
    start_offset: Point<f32>,
    pressed_card: Option<String>,
    moved: bool,
}

/// A press that travels less than this is a click, not a pan.
const CLICK_SLOP: f32 = 4.0;
const FIT_MARGIN: f32 = 40.0;
const ZOOM_STEP: f32 = 1.25;
const WHEEL_ZOOM_PER_LINE: f32 = 0.05;
const TRACKPAD_ZOOM_PER_PIXEL: f32 = 0.004;

// Keep in sync with crates/note_graph/src/note_graph.rs.
fn wheel_zoom_factor(delta: ScrollDelta) -> f32 {
    match delta {
        ScrollDelta::Lines(lines) => (lines.y * WHEEL_ZOOM_PER_LINE).exp(),
        ScrollDelta::Pixels(pixels) => (f32::from(pixels.y) * TRACKPAD_ZOOM_PER_PIXEL).exp(),
    }
}

pub struct CanvasView {
    item: Entity<CanvasItem>,
    project: Entity<Project>,
    focus_handle: FocusHandle,
    canvas: Canvas,
    parse_error: Option<SharedString>,
    cards: HashMap<String, Card>,
    zoom: f32,
    /// Where canvas `(0, 0)` sits, from the viewport's top-left corner.
    offset: Point<f32>,
    fitted: bool,
    /// The viewport as last laid out, written during prepaint.
    viewport: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
    /// Each note card's buffer and its subscription to it, by node id. The
    /// project holds buffers weakly, so without this handle a note would be
    /// dropped once loaded and its edits would never arrive.
    note_buffers: HashMap<String, (Entity<Buffer>, Subscription)>,
    formulas: PieceFormulas,
    /// Holds the reader of formulas, which has no text: it is only told when one is ready.
    _formula_reader: Entity<Editor>,
    _buffer_subscription: Subscription,
    nav_history: Option<ItemNavHistory>,
}

pub enum CanvasViewEvent {}

impl EventEmitter<CanvasViewEvent> for CanvasView {}

impl CanvasView {
    fn new(
        item: Entity<CanvasItem>,
        project: Entity<Project>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let buffer = item.read(cx).buffer.clone();
        let formula_reader = cx.new(|cx| Editor::single_line(window, cx));
        cx.observe(&formula_reader, |_, _, cx| cx.notify()).detach();
        let buffer_subscription =
            // A reload from disk applies the change as edits, so `Edited`
            // covers agents writing the file as well as typing in the JSON.
            cx.subscribe(&buffer, |this, _, event: &BufferEvent, cx| {
                if let BufferEvent::Edited { .. } = event {
                    this.reload(cx);
                }
            });
        cx.observe_global::<NoteCovers>(|_, cx| cx.notify())
            .detach();
        let mut this = Self {
            item,
            project,
            focus_handle: cx.focus_handle(),
            canvas: Canvas::default(),
            parse_error: None,
            cards: HashMap::new(),
            zoom: 1.0,
            offset: point(0.0, 0.0),
            fitted: false,
            viewport: Rc::default(),
            drag: None,
            note_buffers: HashMap::new(),
            formulas: PieceFormulas::new(formula_reader.downgrade()),
            _formula_reader: formula_reader,
            _buffer_subscription: buffer_subscription,
            nav_history: None,
        };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let source = self.item.read(cx).buffer.read(cx).text();
        match canvas_model::parse_canvas(&source) {
            Ok(canvas) => {
                log::debug!(
                    "json_canvas: loaded {} with {} nodes and {} edges",
                    self.item.read(cx).abs_path.display(),
                    canvas.nodes.len(),
                    canvas.edges.len()
                );
                // A canvas that was empty has nothing to keep in view, so
                // fit to whatever was just written into it.
                if self.canvas.nodes.is_empty() {
                    self.fitted = false;
                }
                self.canvas = canvas;
                self.parse_error = None;
                self.rebuild_cards(cx);
            }
            // Most likely a write caught halfway. Keep showing the last
            // canvas that parsed, and say why it is not updating.
            Err(error) => {
                log::debug!(
                    "json_canvas: keeping the last canvas for {}: {error}",
                    self.item.read(cx).abs_path.display()
                );
                self.parse_error = Some(error.to_string().into());
            }
        }
        cx.notify();
    }

    fn rebuild_cards(&mut self, cx: &mut Context<Self>) {
        let mut previous = std::mem::take(&mut self.cards);
        for node in self.canvas.nodes.clone() {
            let card = match previous.remove(&node.id) {
                Some(card) if card.source == node.kind => card,
                _ => {
                    self.note_buffers.remove(&node.id);
                    Card {
                        source: node.kind.clone(),
                        content: self.card_content(&node, cx),
                    }
                }
            };
            self.cards.insert(node.id, card);
        }
        for removed in previous.keys() {
            self.note_buffers.remove(removed);
        }
    }

    fn card_content(&self, node: &Node, cx: &mut Context<Self>) -> CardContent {
        let languages = self.project.read(cx).languages().clone();
        match &node.kind {
            NodeKind::Text { text } => {
                CardContent::Text(cx.new(|cx| CardBody::new(text.clone().into(), languages, cx)))
            }
            NodeKind::File { path, subpath } => {
                self.file_content(&node.id, path, subpath.clone(), cx)
            }
            NodeKind::Link { .. } | NodeKind::Group { .. } | NodeKind::Unknown { .. } => {
                CardContent::None
            }
        }
    }

    fn file_content(
        &self,
        node_id: &str,
        path: &str,
        subpath: Option<String>,
        cx: &mut Context<Self>,
    ) -> CardContent {
        let abs_path = self.item.read(cx).vault_root.join(path);
        let project = self.project.read(cx);
        let Some(project_path) = find_file(project, &abs_path, cx) else {
            return CardContent::Missing {
                path: path.to_string().into(),
            };
        };
        let extension = abs_path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let is_local = project
            .worktree_for_id(project_path.worktree_id, cx)
            .is_some_and(|worktree| worktree.read(cx).is_local());
        let name: SharedString = abs_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string())
            .into();

        match extension.as_str() {
            "md" | "markdown" => {
                let languages = project.languages().clone();
                let body = cx.new(|cx| CardBody::new(SharedString::default(), languages, cx));
                let open_buffer = self.project.update(cx, |project, cx| {
                    project.open_buffer(project_path.clone(), cx)
                });
                let load = cx.spawn({
                    let body = body.clone();
                    let node_id = node_id.to_string();
                    async move |this, cx| {
                        let Some(buffer) = open_buffer.await.log_err() else {
                            return;
                        };
                        this.update(cx, |this, cx| {
                            show_note(&body, &buffer, subpath.as_deref(), cx);
                            // Follow edits to the note, so a note being
                            // written shows its current text.
                            let subscription = cx.subscribe(&buffer, {
                                let body = body.clone();
                                move |_, buffer, event: &BufferEvent, cx| {
                                    if let BufferEvent::Edited { .. } = event {
                                        show_note(&body, &buffer, subpath.as_deref(), cx);
                                        // The body changes, not the view's own state.
                                        cx.notify();
                                    }
                                }
                            });
                            this.note_buffers.insert(node_id, (buffer, subscription));
                        })
                        .log_err();
                    }
                });
                CardContent::Note {
                    body,
                    project_path,
                    _load: load,
                }
            }
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" if is_local => {
                CardContent::Image {
                    abs_path,
                    project_path,
                }
            }
            _ => CardContent::OtherFile { project_path, name },
        }
    }
}

/// The project file at `abs_path`, matched regardless of Unicode
/// normalization. A name like "Ärger.md" can be spelled as one precomposed
/// character or as a letter plus a combining mark; macOS keeps whichever form
/// created the file, Obsidian writes the precomposed one into the canvas, and
/// the project compares paths byte for byte, so the two spellings miss each
/// other.
fn find_file(project: &Project, abs_path: &Path, cx: &App) -> Option<ProjectPath> {
    let is_file = |project_path: &ProjectPath| {
        project
            .entry_for_path(project_path, cx)
            .is_some_and(|entry| entry.is_file())
    };
    if let Some(project_path) = project
        .find_project_path(abs_path, cx)
        .filter(|project_path| is_file(project_path))
    {
        return Some(project_path);
    }

    let wanted = nfc(&abs_path.to_string_lossy());
    project.worktrees(cx).find_map(|worktree| {
        let worktree = worktree.read(cx);
        let root = nfc(&worktree.abs_path().to_string_lossy());
        if !wanted.starts_with(&root) {
            return None;
        }
        worktree
            .entries(false, 0)
            .filter(|entry| entry.is_file())
            .find(|entry| nfc(&worktree.absolutize(&entry.path).to_string_lossy()) == wanted)
            .map(|entry| ProjectPath {
                worktree_id: worktree.id(),
                path: entry.path.clone(),
            })
    })
}

fn nfc(text: &str) -> String {
    text.nfc().collect()
}

fn show_note(
    body: &Entity<CardBody>,
    buffer: &Entity<Buffer>,
    subpath: Option<&str>,
    cx: &mut App,
) {
    let excerpt = canvas_model::note_excerpt(&buffer.read(cx).text(), subpath);
    body.update(cx, |body, cx| body.reset(excerpt.into(), cx));
}

/// Obsidian's shades for the six preset colors.
fn canvas_color(color: CanvasColor) -> Hsla {
    let hex = match color {
        CanvasColor::Preset(1) => 0xe93147,
        CanvasColor::Preset(2) => 0xec7500,
        CanvasColor::Preset(3) => 0xe0ac00,
        CanvasColor::Preset(4) => 0x08b94e,
        CanvasColor::Preset(5) => 0x00bfbc,
        CanvasColor::Preset(_) => 0x7852ee,
        CanvasColor::Rgb(hex) => hex,
    };
    rgb(hex).into()
}

/// A document can link anything the system knows how to open, including
/// local files and applications, so only web and mail links are followed.
fn is_followable_url(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        ["http", "https", "mailto"]
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
    })
}

impl CanvasView {
    fn viewport_size(&self) -> gpui::Size<f32> {
        let viewport = self.viewport.get().size;
        size(viewport.width.into(), viewport.height.into())
    }

    fn zoom_to_fit(&mut self) {
        let viewport = self.viewport_size();
        if viewport.width <= 0.0 || viewport.height <= 0.0 {
            return;
        }
        if let Some(content) = self.canvas.content_bounds() {
            (self.zoom, self.offset) = canvas_model::fit(content, viewport, FIT_MARGIN);
        }
        self.fitted = true;
    }

    fn zoom_by(&mut self, factor: f32, anchor: Point<f32>) {
        (self.zoom, self.offset) =
            canvas_model::zoom_about(self.zoom, self.offset, self.zoom * factor, anchor);
    }

    fn viewport_center(&self) -> Point<f32> {
        let viewport = self.viewport_size();
        point(viewport.width / 2.0, viewport.height / 2.0)
    }

    /// A window position as a position inside the viewport.
    fn to_viewport(&self, position: Point<Pixels>) -> Point<f32> {
        let origin = self.viewport.get().origin;
        point(
            (position.x - origin.x).into(),
            (position.y - origin.y).into(),
        )
    }

    fn card_id_at(&self, position: Point<Pixels>) -> Option<String> {
        let local = self.to_viewport(position);
        let on_canvas = point(
            (local.x - self.offset.x) / self.zoom,
            (local.y - self.offset.y) / self.zoom,
        );
        self.canvas.card_at(on_canvas).map(|node| node.id.clone())
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.drag = Some(Drag {
            start: event.position,
            start_offset: self.offset,
            pressed_card: self.card_id_at(event.position),
            moved: false,
        });
    }

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        let delta_x: f32 = (event.position.x - drag.start.x).into();
        let delta_y: f32 = (event.position.y - drag.start.y).into();
        if !drag.moved && delta_x.hypot(delta_y) < CLICK_SLOP {
            return;
        }
        drag.moved = true;
        self.offset = point(drag.start_offset.x + delta_x, drag.start_offset.y + delta_y);
        cx.notify();
    }

    fn handle_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if drag.moved {
            return;
        }
        if let Some(pressed) = drag.pressed_card
            && self.card_id_at(event.position).as_ref() == Some(&pressed)
        {
            self.open_card(&pressed, window, cx);
        }
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.modifiers.platform || event.modifiers.control {
            let anchor = self.to_viewport(event.position);
            self.zoom_by(wheel_zoom_factor(event.delta), anchor);
        } else {
            let delta = event.delta.pixel_delta(window.line_height());
            let (mut delta_x, mut delta_y): (f32, f32) = (delta.x.into(), delta.y.into());
            // A mouse wheel only scrolls vertically; shift turns it sideways.
            if event.modifiers.shift && delta_x == 0.0 {
                (delta_x, delta_y) = (delta_y, 0.0);
            }
            self.offset = point(self.offset.x + delta_x, self.offset.y + delta_y);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn handle_pinch(&mut self, event: &PinchEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.to_viewport(event.position);
        self.zoom_by(1.0 + event.delta, anchor);
        cx.notify();
    }

    fn open_card(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.canvas.node(id) else {
            return;
        };
        if let NodeKind::Link { url } = &node.kind {
            if is_followable_url(url) {
                cx.open_url(url);
            } else {
                log::info!("json_canvas: not opening link {url:?}, only web and mail links open");
            }
            return;
        }
        let project_path = match self.cards.get(id).map(|card| &card.content) {
            Some(
                CardContent::Note { project_path, .. }
                | CardContent::Image { project_path, .. }
                | CardContent::OtherFile { project_path, .. },
            ) => project_path.clone(),
            _ => return,
        };
        let Some(workspace) = Workspace::for_window(window, cx) else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace
                .open_path(project_path, None, true, window, cx)
                .detach_and_log_err(cx);
        });
    }

    fn zoom_in(&mut self, _: &ZoomIn, _window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_by(ZOOM_STEP, self.viewport_center());
        cx.notify();
    }

    fn zoom_out(&mut self, _: &ZoomOut, _window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_by(1.0 / ZOOM_STEP, self.viewport_center());
        cx.notify();
    }

    fn zoom_to_fit_action(&mut self, _: &ZoomToFit, _window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_to_fit();
        cx.notify();
    }

    fn edit_json(&mut self, _: &EditJson, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = Workspace::for_window(window, cx) else {
            return;
        };
        let buffer = self.item.read(cx).buffer.clone();
        let project = self.project.clone();
        let editor = cx.new(|cx| Editor::for_buffer(buffer, Some(project), window, cx));
        workspace.update(cx, |workspace, cx| {
            workspace.split_item(SplitDirection::Right, Box::new(editor), window, cx);
        });
    }

    fn to_view_bounds(&self, bounds: Bounds<f32>) -> Bounds<Pixels> {
        Bounds::new(
            point(
                px(bounds.origin.x * self.zoom + self.offset.x),
                px(bounds.origin.y * self.zoom + self.offset.y),
            ),
            size(
                px(bounds.size.width * self.zoom),
                px(bounds.size.height * self.zoom),
            ),
        )
    }

    fn to_view_point(&self, position: Point<f32>) -> Point<f32> {
        point(
            position.x * self.zoom + self.offset.x,
            position.y * self.zoom + self.offset.y,
        )
    }

    fn render_group(&self, node: &Node, bounds: Bounds<Pixels>, cx: &App) -> AnyElement {
        let colors = cx.theme().colors();
        let accent = node.color.map(canvas_color);
        let label = match &node.kind {
            NodeKind::Group { label } => label.clone(),
            _ => None,
        };
        div()
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .rounded(px(8.0 * self.zoom))
            .border(px((2.0 * self.zoom).clamp(1.0, 3.0)))
            .border_color(accent.unwrap_or(colors.border))
            .bg(accent.unwrap_or(colors.text_muted).opacity(0.06))
            .debug_selector(|| format!("canvas-node-{}", node.id))
            .when_some(label, |this, label| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .bottom_full()
                        .pb(px(4.0 * self.zoom))
                        .text_size(px(16.0 * self.zoom))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(accent.unwrap_or(colors.text_muted))
                        .whitespace_nowrap()
                        .child(label),
                )
            })
            .into_any_element()
    }

    fn render_card(
        &self,
        node: &Node,
        bounds: Bounds<Pixels>,
        markdown_style: &MarkdownStyle,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let colors = cx.theme().colors();
        let accent = node.color.map(canvas_color);
        let border = px((2.0 * self.zoom).clamp(1.0, 3.0));
        let content = self.cards.get(&node.id).map(|card| &card.content);
        let opens = matches!(node.kind, NodeKind::Link { .. })
            || matches!(
                content,
                Some(
                    CardContent::Note { .. }
                        | CardContent::Image { .. }
                        | CardContent::OtherFile { .. }
                )
            );
        let file_name = match &node.kind {
            NodeKind::File { path, .. } => Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            _ => None,
        };

        let is_covered = self
            .note_buffers
            .get(&node.id)
            .is_some_and(|(buffer, _)| text_is_covered(buffer, cx));

        let body: AnyElement = match (&node.kind, content) {
            _ if is_covered => centered_card_body(
                Icon::new(IconName::EyeOff),
                "Part of this note is covered.".into(),
                colors.text_muted,
            ),
            (_, Some(CardContent::Text(body)) | Some(CardContent::Note { body, .. })) => {
                // The card's padding and its border are on both sides of the text.
                let width = (bounds.size.width - window.rem_size() * self.zoom * 2. - border * 2.)
                    .max(px(0.));
                // The words of a sentence are the card's text: its font, at this zoom, and a space
                // as wide as the font's own.
                let font = markdown_style.base_text_style.font();
                let font_size = markdown_style
                    .base_text_style
                    .font_size
                    .to_pixels(window.rem_size() * self.zoom);
                let font_id = window.text_system().resolve_font(&font);
                let space = window.text_system().layout_width(font_id, px(100.), ' ') / px(100.);
                let word_gap = font_size * space;
                let blocks = body.read(cx).blocks.iter().map(|block| match block {
                    CardBlock::Markdown(markdown) => {
                        MarkdownElement::new(markdown.clone(), markdown_style.clone())
                            .into_any_element()
                    }
                    // Sized by the card's text.
                    CardBlock::Formula(latex) => h_flex()
                        .w_full()
                        .justify_center()
                        .text_size(markdown_style.base_text_style.font_size)
                        .child(display_formula(latex, card_column(width), colors.text))
                        .into_any_element(),
                    CardBlock::Sentence(lines) => v_flex()
                        .w_full()
                        .line_height(markdown_style.base_text_style.line_height)
                        .children(lines.iter().map(|line| {
                            div()
                                .w_full()
                                .child(line.render_within(
                                    card_column(width),
                                    &font,
                                    font_size,
                                    colors.text,
                                    word_gap,
                                    window,
                                    cx,
                                ))
                                .into_any_element()
                        }))
                        .into_any_element(),
                });
                div()
                    .size_full()
                    .p(rems(1.0))
                    .child(
                        v_flex()
                            .w_full()
                            .debug_selector(|| format!("canvas-content-{}", node.id))
                            // Between two blocks one paragraph space, and none at the edges.
                            .gap(markdown_style.paragraph_spacing)
                            .children(blocks),
                    )
                    .into_any_element()
            }
            (_, Some(CardContent::Image { abs_path, .. })) => img(abs_path.clone())
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            (_, Some(CardContent::OtherFile { name, project_path })) => {
                let icon = FileIcons::get_icon(project_path.path.as_std_path(), cx);
                centered_card_body(
                    icon.map(Icon::from_path)
                        .unwrap_or_else(|| Icon::new(IconName::File)),
                    name.clone(),
                    colors.text,
                )
            }
            (_, Some(CardContent::Missing { path })) => centered_card_body(
                Icon::new(IconName::Warning).color(Color::Warning),
                format!("Not found: {path}").into(),
                colors.text_muted,
            ),
            (NodeKind::Link { url }, _) => centered_card_body(
                Icon::new(IconName::Link).color(Color::Accent),
                url.clone().into(),
                colors.text_accent,
            ),
            (NodeKind::Unknown { kind }, _) => centered_card_body(
                Icon::new(IconName::Warning).color(Color::Muted),
                format!("Unsupported card type \u{201c}{kind}\u{201d}").into(),
                colors.text_muted,
            ),
            _ => div().into_any_element(),
        };

        let card = div()
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .debug_selector(|| format!("canvas-node-{}", node.id))
            .when(opens, |this| this.cursor_pointer())
            .when_some(file_name, |this, name| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .bottom_full()
                        .pb(px(3.0 * self.zoom))
                        .text_size(px(12.0 * self.zoom))
                        .text_color(colors.text_muted)
                        .whitespace_nowrap()
                        .child(name),
                )
            })
            .child(
                div()
                    .size_full()
                    .rounded(px(8.0 * self.zoom))
                    .border(border)
                    .border_color(accent.unwrap_or(colors.border))
                    .bg(colors.editor_background)
                    .overflow_hidden()
                    .child(
                        div()
                            .size_full()
                            .when_some(accent, |this, accent| this.bg(accent.opacity(0.08)))
                            // Everything inside a card is sized in rems, so
                            // scaling the rem scales the card's contents
                            // with the zoom.
                            .child(
                                WithRemSize::new(window.rem_size() * self.zoom)
                                    .size_full()
                                    .child(body),
                            ),
                    ),
            );
        card.into_any_element()
    }
}

/// Scales the spacing the preview style gives in pixels, which would
/// otherwise stay the same size while the text shrinks and grows with the
/// zoom: zoomed out, a paragraph gap meant for full-size text spread the
/// lines of a note far apart.
fn scale_fixed_spacing(style: &mut MarkdownStyle, zoom: f32) {
    fn scale_definite(length: &mut Option<DefiniteLength>, zoom: f32) {
        if let Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(pixels))) = length {
            *pixels = *pixels * zoom;
        }
    }
    fn scale_length(length: &mut Option<Length>, zoom: f32) {
        if let Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(pixels)))) =
            length
        {
            *pixels = *pixels * zoom;
        }
    }

    style.paragraph_spacing = style.paragraph_spacing * zoom;
    style.list_spacing = style.list_spacing * zoom;
    style.table_cell_padding = point(
        style.table_cell_padding.x * zoom,
        style.table_cell_padding.y * zoom,
    );
    for refinement in [&mut style.code_block, &mut style.heading] {
        let padding = &mut refinement.padding;
        for edge in [
            &mut padding.top,
            &mut padding.right,
            &mut padding.bottom,
            &mut padding.left,
        ] {
            scale_definite(edge, zoom);
        }
        let margin = &mut refinement.margin;
        for edge in [
            &mut margin.top,
            &mut margin.right,
            &mut margin.bottom,
            &mut margin.left,
        ] {
            scale_length(edge, zoom);
        }
    }
}

fn centered_card_body(icon: Icon, text: SharedString, color: Hsla) -> AnyElement {
    v_flex()
        .size_full()
        .p(rems(1.0))
        .gap(rems(0.5))
        .items_center()
        .justify_center()
        .child(icon.size(IconSize::Custom(rems(1.5))))
        .child(
            div()
                .text_size(rems(0.875))
                .text_color(color)
                .text_center()
                .child(text),
        )
        .into_any_element()
}

struct PaintedEdge {
    curve: EdgeCurve,
    color: Hsla,
    from_arrow: bool,
    to_arrow: bool,
}

fn paint_edge(edge: &PaintedEdge, origin: Point<Pixels>, zoom: f32, window: &mut Window) {
    let at = |position: Point<f32>| point(origin.x + px(position.x), origin.y + px(position.y));
    let arrow_length = (14.0 * zoom).clamp(6.0, 28.0);
    // An arrowed end stops at the arrow's base, so the stroke does not poke
    // through its tip.
    let pull_back = |end: Point<f32>, side: Side, arrow: bool| {
        if !arrow {
            return end;
        }
        let direction = side_direction(side);
        point(
            end.x + direction.x * arrow_length,
            end.y + direction.y * arrow_length,
        )
    };
    let curve = edge.curve;
    let start = pull_back(curve.start, curve.start_side, edge.from_arrow);
    let end = pull_back(curve.end, curve.end_side, edge.to_arrow);

    let mut stroke = PathBuilder::stroke(px((2.0 * zoom).clamp(1.0, 4.0)));
    stroke.move_to(at(start));
    stroke.cubic_bezier_to(at(end), at(curve.control_start), at(curve.control_end));
    if let Some(path) = stroke.build().log_err() {
        window.paint_path(path, edge.color);
    }

    let mut paint_arrow = |tip: Point<f32>, side: Side| {
        let direction = side_direction(side);
        let base = point(
            tip.x + direction.x * arrow_length,
            tip.y + direction.y * arrow_length,
        );
        let half_width = arrow_length * 0.5;
        let across = point(-direction.y * half_width, direction.x * half_width);
        let mut arrow = PathBuilder::fill();
        arrow.add_polygon(
            &[
                at(tip),
                at(point(base.x + across.x, base.y + across.y)),
                at(point(base.x - across.x, base.y - across.y)),
            ],
            true,
        );
        if let Some(path) = arrow.build().log_err() {
            window.paint_path(path, edge.color);
        }
    };
    if edge.to_arrow {
        paint_arrow(curve.end, curve.end_side);
    }
    if edge.from_arrow {
        paint_arrow(curve.start, curve.start_side);
    }
}

impl Focusable for CanvasView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CanvasView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.fitted {
            self.zoom_to_fit();
        }
        let theme = cx.theme().clone();
        let colors = theme.colors();
        let viewport_size = self.viewport.get().size;
        // Cards just outside the view are kept so their labels, which sit
        // above them, do not pop in late.
        let visible = Bounds::new(point(px(-200.0), px(-200.0)), viewport_size).dilate(px(200.0));

        let mut markdown_style = MarkdownStyle::themed(MarkdownFont::Preview, window, cx);
        // `themed` sizes the line height and code in pixels; rems make them
        // follow the zoom along with the text.
        markdown_style.base_text_style.line_height = relative(1.5);
        markdown_style.prevent_mouse_interaction = true;
        // Obsidian shows a single newline in a card as a line break, and
        // canvases written for it rely on that.
        markdown_style.soft_break_as_hard_break = true;
        markdown_style.code_block.text.font_size = Some(rems(0.85).into());
        markdown_style.inline_code.font_size = Some(rems(0.85).into());
        scale_fixed_spacing(&mut markdown_style, self.zoom);

        let mut groups = Vec::new();
        let mut cards = Vec::new();
        // Only the formulas of cards in sight are typeset.
        let mut formula_keys = Vec::new();
        for node in &self.canvas.nodes {
            let bounds = self.to_view_bounds(node.bounds);
            if !bounds.intersects(&visible) {
                continue;
            }
            if matches!(node.kind, NodeKind::Group { .. }) {
                groups.push(self.render_group(node, bounds, cx));
            } else {
                if let Some(CardContent::Text(body) | CardContent::Note { body, .. }) =
                    self.cards.get(&node.id).map(|card| &card.content)
                {
                    for block in &body.read(cx).blocks {
                        if let CardBlock::Formula(latex) = block {
                            formula_keys.extend(display_key(latex));
                        }
                        if let CardBlock::Sentence(lines) = block {
                            formula_keys
                                .extend(lines.iter().flat_map(|line| line.math_keys().cloned()));
                        }
                    }
                }
                cards.push(self.render_card(node, bounds, &markdown_style, window, cx));
            }
        }
        self.formulas
            .show_keys(formula_keys.into_iter().collect(), cx);

        let mut edges = Vec::new();
        let mut edge_labels = Vec::new();
        for edge in &self.canvas.edges {
            let (Some(from), Some(to)) = (
                self.canvas.node(&edge.from_node),
                self.canvas.node(&edge.to_node),
            ) else {
                continue;
            };
            let curve = EdgeCurve::between(from, edge.from_side, to, edge.to_side);
            let color = edge.color.map(canvas_color).unwrap_or(colors.text_muted);
            let view_curve = EdgeCurve {
                start: self.to_view_point(curve.start),
                control_start: self.to_view_point(curve.control_start),
                control_end: self.to_view_point(curve.control_end),
                end: self.to_view_point(curve.end),
                ..curve
            };
            if let Some(label) = &edge.label {
                let middle = view_curve.midpoint();
                let label_width = 260.0 * self.zoom;
                let label_height = 22.0 * self.zoom;
                edge_labels.push(
                    h_flex()
                        .absolute()
                        .left(px(middle.x - label_width / 2.0))
                        .top(px(middle.y - label_height / 2.0))
                        .w(px(label_width))
                        .h(px(label_height))
                        .justify_center()
                        .child(
                            div()
                                .px(px(6.0 * self.zoom))
                                .rounded(px(4.0 * self.zoom))
                                .bg(colors.editor_background)
                                .text_size(px(13.0 * self.zoom))
                                .text_color(colors.text_muted)
                                .whitespace_nowrap()
                                .child(label.clone()),
                        ),
                );
            }
            edges.push(PaintedEdge {
                curve: view_curve,
                color,
                from_arrow: edge.from_arrow,
                to_arrow: edge.to_arrow,
            });
        }

        let viewport = self.viewport.clone();
        let view_id = cx.entity_id();
        let zoom = self.zoom;
        let zoom_percent = format!("{:.0}%", self.zoom * 100.0);
        let is_empty = self.canvas.nodes.is_empty();

        div()
            .id("json-canvas")
            .key_context("JsonCanvas")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::zoom_in))
            .on_action(cx.listener(Self::zoom_out))
            .on_action(cx.listener(Self::zoom_to_fit_action))
            .on_action(cx.listener(Self::edit_json))
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(colors.panel_background)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.drag = None),
            )
            .on_scroll(cx.listener(Self::handle_scroll))
            .on_pinch(cx.listener(Self::handle_pinch))
            .children(groups)
            .child(
                canvas(
                    move |bounds, _window, cx| {
                        // Cards are placed from the viewport's size, which is
                        // only known once laid out, so a change re-renders.
                        if viewport.get() != bounds {
                            viewport.set(bounds);
                            cx.notify(view_id);
                        }
                    },
                    move |bounds, _, window, _cx| {
                        for edge in &edges {
                            paint_edge(edge, bounds.origin, zoom, window);
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(cards)
            .children(edge_labels)
            .when(is_empty, |this| {
                this.child(
                    h_flex()
                        .absolute()
                        .size_full()
                        .justify_center()
                        .child(Label::new("This canvas is empty.").color(Color::Muted)),
                )
            })
            .when_some(self.parse_error.clone(), |this, error| {
                this.child(
                    h_flex()
                        .absolute()
                        .top_2()
                        .left_2()
                        .right_2()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .occlude()
                        .bg(colors.elevated_surface_background)
                        .border_1()
                        .border_color(colors.border)
                        .child(Icon::new(IconName::Warning).color(Color::Warning))
                        .child(
                            Label::new(format!(
                                "This canvas could not be read, so the last version that could is shown: {error}"
                            ))
                            .size(ui::LabelSize::Small),
                        ),
                )
            })
            .child(
                h_flex()
                    .absolute()
                    .bottom_2()
                    .right_2()
                    .gap_0p5()
                    .p_0p5()
                    .rounded_md()
                    .occlude()
                    .bg(colors.elevated_surface_background)
                    .border_1()
                    .border_color(colors.border)
                    .child(
                        IconButton::new("zoom-out", IconName::Dash)
                            .tooltip(Tooltip::text("Zoom Out"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.zoom_out(&ZoomOut, window, cx)
                            })),
                    )
                    .child(
                        Label::new(zoom_percent)
                            .size(ui::LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        IconButton::new("zoom-in", IconName::Plus)
                            .tooltip(Tooltip::text("Zoom In"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.zoom_in(&ZoomIn, window, cx)
                            })),
                    )
                    .child(
                        IconButton::new("zoom-to-fit", IconName::Maximize)
                            .tooltip(Tooltip::text("Zoom to Fit"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.zoom_to_fit_action(&ZoomToFit, window, cx)
                            })),
                    )
                    .child(
                        IconButton::new("edit-json", IconName::Code)
                            .tooltip(Tooltip::text("Edit JSON"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit_json(&EditJson, window, cx)
                            })),
                    ),
            )
    }
}

impl Item for CanvasView {
    type Event = CanvasViewEvent;

    fn to_item_events(event: &Self::Event, _: &mut dyn FnMut(ItemEvent)) {
        match *event {}
    }

    fn tab_content_text(&self, _detail: usize, cx: &App) -> SharedString {
        self.item.read(cx).file_name().to_string().into()
    }

    fn tab_content(&self, params: TabContentParams, _window: &Window, cx: &App) -> AnyElement {
        Label::new(self.tab_content_text(params.detail.unwrap_or_default(), cx))
            .single_line()
            .color(params.text_color())
            .into_any_element()
    }

    fn tab_icon(&self, _window: &Window, cx: &App) -> Option<Icon> {
        FileIcons::get_icon(&self.item.read(cx).abs_path, cx).map(Icon::from_path)
    }

    fn tab_tooltip_text(&self, cx: &App) -> Option<SharedString> {
        Some(self.item.read(cx).abs_path.display().to_string().into())
    }

    fn for_each_project_item(
        &self,
        cx: &App,
        f: &mut dyn FnMut(gpui::EntityId, &dyn project::ProjectItem),
    ) {
        f(self.item.entity_id(), self.item.read(cx))
    }

    fn can_split(&self) -> bool {
        true
    }

    fn clone_on_split(
        &self,
        _workspace_id: Option<WorkspaceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<Entity<Self>>>
    where
        Self: Sized,
    {
        let item = self.item.clone();
        let project = self.project.clone();
        let (zoom, offset) = (self.zoom, self.offset);
        Task::ready(Some(cx.new(|cx| {
            let mut view = Self::new(item, project, window, cx);
            (view.zoom, view.offset, view.fitted) = (zoom, offset, true);
            view
        })))
    }

    fn buffer_kind(&self, _cx: &App) -> workspace::item::ItemBufferKind {
        workspace::item::ItemBufferKind::Singleton
    }

    fn set_nav_history(
        &mut self,
        history: ItemNavHistory,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.nav_history = Some(history);
    }

    fn deactivated(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(nav_history) = self.nav_history.as_mut() {
            nav_history.push::<()>(None, None, cx);
        }
    }
}

impl workspace::item::ProjectItem for CanvasView {
    type Item = CanvasItem;

    fn for_project_item(
        project: Entity<Project>,
        _pane: Option<&Pane>,
        item: Entity<Self::Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self
    where
        Self: Sized,
    {
        Self::new(item, project, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs::FakeFs;
    use gpui::{
        Bounds, Modifiers, Pixels, ScrollDelta, ScrollSource, TestAppContext, TouchPhase,
        VisualTestContext,
    };
    use serde_json::json;
    use std::sync::Arc;
    use util::{path, rel_path::rel_path};
    use workspace::{AppState, MultiWorkspace};

    const CANVAS: &str = r#"{
      "nodes": [
        {"id":"papers","type":"group","x":-20,"y":-40,"width":900,"height":400,"label":"Papers"},
        {"id":"note","type":"file","x":0,"y":0,"width":300,"height":200,"file":"notes/Chen2021.md"},
        {"id":"gone","type":"file","x":400,"y":0,"width":300,"height":200,"file":"notes/Deleted.md"},
        {"id":"claim","type":"text","x":0,"y":300,"width":300,"height":120,"text":"**Synthesis**"},
        {"id":"web","type":"link","x":400,"y":300,"width":300,"height":120,"url":"https://jsoncanvas.org/"},
        {"id":"app","type":"link","x":800,"y":300,"width":300,"height":120,"url":"file:///Applications/Calculator.app"}
      ],
      "edges": [
        {"id":"e","fromNode":"note","toNode":"claim","label":"supports"}
      ]
    }"#;

    struct Fixture<'a> {
        fs: Arc<FakeFs>,
        workspace: Entity<Workspace>,
        view: Entity<CanvasView>,
        cx: &'a mut VisualTestContext,
    }

    async fn open_canvas(cx: &mut TestAppContext) -> Fixture<'_> {
        open_canvas_in(
            json!({
                "map.canvas": CANVAS,
                "notes": {
                    "Chen2021.md": "---\ntags: [paper]\n---\n# Chen (2021)\nRemote work raised output.",
                },
            }),
            cx,
        )
        .await
    }

    /// Opens `map.canvas` from a vault laid out as `tree`.
    async fn open_canvas_in(tree: serde_json::Value, cx: &mut TestAppContext) -> Fixture<'_> {
        cx.update(|cx| {
            let _state = AppState::test(cx);
            editor::init(cx);
            init(cx);
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(path!("/vault"), tree).await;
        let project = Project::test(fs.clone(), [path!("/vault").as_ref()], cx).await;
        let (multi_workspace, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
        let workspace =
            multi_workspace.read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());
        let worktree_id = project.read_with(cx, |project, cx| {
            project
                .worktrees(cx)
                .next()
                .expect("a worktree")
                .read(cx)
                .id()
        });
        let item = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_path(
                    (worktree_id, rel_path("map.canvas")),
                    None,
                    true,
                    window,
                    cx,
                )
            })
            .await
            .expect("the canvas opens");
        let view = item
            .downcast::<CanvasView>()
            .expect("a .canvas file opens in the canvas viewer, not as JSON");
        redraw(cx);
        Fixture {
            fs,
            workspace,
            view,
            cx,
        }
    }

    fn redraw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    fn card_center(id: &str, cx: &mut VisualTestContext) -> Point<Pixels> {
        // `debug_bounds` takes a `'static` selector.
        let selector: &'static str = format!("canvas-node-{id}").leak();
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("card {id} is laid out"))
            .center()
    }

    fn click(position: Point<Pixels>, cx: &mut VisualTestContext) {
        cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    }

    fn active_path(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_item(cx)?
                .project_path(cx)
                .map(|path| path.path.as_unix_str().to_string())
        })
    }

    #[gpui::test]
    async fn a_canvas_opens_fitted_with_every_card_drawn(cx: &mut TestAppContext) {
        let Fixture { view, cx, .. } = open_canvas(cx).await;
        view.read_with(cx, |view, _| {
            assert_eq!(view.canvas.nodes.len(), 6);
            assert!(view.fitted, "the first frame fits the canvas to the view");
            assert!(view.zoom <= 1.0);
        });
        for id in ["papers", "note", "gone", "claim", "web", "app"] {
            card_center(id, cx);
        }
        let shown = view.read_with(cx, |view, cx| match &view.cards["note"].content {
            CardContent::Note { body, .. } => body.read(cx).source.to_string(),
            _ => panic!("a markdown file is shown as a note"),
        });
        assert_eq!(
            shown, "# Chen (2021)\nRemote work raised output.",
            "the note's frontmatter is left out"
        );
        view.read_with(cx, |view, _| {
            assert!(matches!(
                view.cards["gone"].content,
                CardContent::Missing { .. }
            ));
        });
    }

    fn painted_text(cx: &mut VisualTestContext) -> String {
        cx.update(|window, _| {
            window
                .painted_text()
                .into_iter()
                .map(|(_, text, _)| text.to_string())
                .collect::<Vec<_>>()
                .join(" ")
        })
    }

    #[gpui::test]
    async fn links_are_drawn_by_name_and_code_keeps_its_brackets(cx: &mut TestAppContext) {
        let canvas = json!({
            "nodes": [{"id":"text","type":"text","x":0,"y":0,"width":600,"height":500,
                "text":"> A quote with $q = 1$.\n\n| Note | Value |\n| --- | --- |\n| [[Continuity]] | 2 |\n\nSee [[Continuity]], and `[[Inline]]`.\n\n```text\n[[Code]] and $x$\n```"}]
        })
        .to_string();
        let Fixture { cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        redraw(cx);
        let painted = painted_text(cx);
        assert!(cx.debug_bounds("markdown-quote").is_some());
        assert!(painted.contains("$q = 1$"), "{painted}");
        assert!(!painted.contains("[[Continuity]]"), "{painted}");
        assert!(painted.contains("Continuity"), "{painted}");
        assert!(painted.contains("[[Inline]]"), "{painted}");
        assert!(painted.contains("[[Code]]"), "{painted}");
        assert!(painted.contains("$x$"), "{painted}");
    }

    #[gpui::test]
    async fn a_wikilink_is_drawn_by_name_only_where_it_is_a_link(cx: &mut TestAppContext) {
        // (the text, what must be painted, what must not be painted)
        let rows = [
            ("```\n[[ -f a ]]\n```", "[[ -f a ]]", "suzuri-wikilink"),
            ("~~~\n[[ -f a ]]\n~~~", "[[ -f a ]]", "suzuri-wikilink"),
            ("Text.\n\n    [[ -f a ]]", "[[ -f a ]]", "suzuri-wikilink"),
            ("```\n[[ -f a ]]", "[[ -f a ]]", "suzuri-wikilink"),
            (
                "| Note | Value |\n| --- | --- |\n| [[Note\\|words]] | 2 |",
                "words",
                "[[",
            ),
            ("> See [[Continuity]].", "Continuity", "[["),
            ("- [[Continuity]]", "Continuity", "[["),
            ("# [[Continuity]]", "Continuity", "[["),
        ];
        let nodes: Vec<serde_json::Value> = rows
            .iter()
            .enumerate()
            .map(|(i, (text, _, _))| {
                json!({"id": format!("row{i}"), "type": "text", "x": i * 650, "y": 0,
                    "width": 600, "height": 400, "text": text})
            })
            .collect();
        let canvas = json!({ "nodes": nodes }).to_string();
        let Fixture { cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        redraw(cx);
        let words = painted_words(cx);
        let mut wrong = Vec::new();
        for (i, (text, must, must_not)) in rows.iter().enumerate() {
            let painted = painted_in(&words, content_bounds(&format!("row{i}"), cx));
            if !painted.contains(must) || painted.contains(must_not) {
                wrong.push(format!("{text:?}: {painted}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[gpui::test]
    async fn a_link_does_not_change_the_content_height_at_any_zoom(cx: &mut TestAppContext) {
        let canvas = json!({
            "nodes": [
                {"id":"plain","type":"text","x":0,"y":0,"width":600,"height":300,
                 "text":"# Torricelli\n\nSee Continuity, with A v = Q."},
                {"id":"linked","type":"text","x":650,"y":0,"width":600,"height":300,
                 "text":"# Torricelli\n\nSee [[Continuity]], with A v = Q."}
            ]
        })
        .to_string();
        let Fixture { view, cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        for zoom in [0.5, 1.0, 2.0] {
            view.update(cx, |view, cx| {
                view.zoom = zoom;
                view.fitted = true;
                cx.notify();
            });
            redraw(cx);
            let plain = cx
                .debug_bounds("canvas-content-plain")
                .expect("plain content");
            let linked = cx
                .debug_bounds("canvas-content-linked")
                .expect("linked content");
            assert_eq!(plain.size.height, linked.size.height, "zoom {zoom}");
        }
    }

    #[gpui::test]
    async fn a_formula_on_its_own_line_is_drawn_and_follows_the_zoom(cx: &mut TestAppContext) {
        let canvas = json!({
            "nodes": [{"id":"text","type":"text","x":0,"y":0,"width":600,"height":400,
                "text":"Before.\n\n$$v = \\sqrt{2 g h}$$\n\nAfter."}]
        })
        .to_string();
        let Fixture { view, cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        let mut heights = Vec::new();
        for zoom in [0.5, 2.0] {
            view.update(cx, |view, cx| {
                view.zoom = zoom;
                view.fitted = true;
                cx.notify();
            });
            redraw(cx);
            let formula = cx
                .debug_bounds("mdlp-layer-formula")
                .expect("the formula is typeset");
            heights.push(formula.size.height);
        }
        assert!(heights[1] > heights[0], "{heights:?}");
        assert!(!painted_text(cx).contains("$$"));
    }

    /// The words painted in the window, each with the box it is drawn in.
    fn painted_words(cx: &mut VisualTestContext) -> Vec<(Bounds<Pixels>, String)> {
        cx.update(|window, _| {
            window
                .painted_text()
                .into_iter()
                .map(|(bounds, text, _)| (bounds, text.to_string()))
                .collect()
        })
    }

    /// The box of the first word in `card` that contains `text`.
    fn word_in(
        words: &[(Bounds<Pixels>, String)],
        card: Bounds<Pixels>,
        text: &str,
    ) -> Bounds<Pixels> {
        words
            .iter()
            .find(|(bounds, painted)| painted.contains(text) && card.contains(&bounds.center()))
            .unwrap_or_else(|| panic!("{text} is drawn in its card"))
            .0
    }

    /// The words painted in `card`, in the order they were painted.
    fn painted_in(words: &[(Bounds<Pixels>, String)], card: Bounds<Pixels>) -> String {
        words
            .iter()
            .filter(|(bounds, _)| card.contains(&bounds.center()))
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The box of a card's content, which is the column of its blocks.
    fn content_bounds(id: &str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        // `debug_bounds` takes a `'static` selector.
        let selector: &'static str = format!("canvas-content-{id}").leak();
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("card {id} is laid out"))
    }

    #[gpui::test]
    async fn a_formula_stands_apart_from_the_text_around_it(cx: &mut TestAppContext) {
        let canvas = json!({
            "nodes": [
                {"id":"formula","type":"text","x":0,"y":0,"width":600,"height":400,
                 "text":"Before.\n\n$$v = \\sqrt{2 g h}$$\n\nAfter."},
                {"id":"plain","type":"text","x":650,"y":0,"width":600,"height":400,
                 "text":"Before.\n\nMiddle.\n\nAfter."}
            ]
        })
        .to_string();
        let Fixture { view, cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        view.update(cx, |view, cx| {
            view.zoom = 1.0;
            view.fitted = true;
            cx.notify();
        });
        redraw(cx);
        let formula_card = cx
            .debug_bounds("canvas-content-formula")
            .expect("the formula card is laid out");
        let plain_card = cx
            .debug_bounds("canvas-content-plain")
            .expect("the plain card is laid out");
        let formula = cx
            .debug_bounds("mdlp-layer-formula")
            .expect("the formula is typeset");
        let words = painted_words(cx);
        let before = word_in(&words, formula_card, "Before.");
        let after = word_in(&words, formula_card, "After.");
        let plain_before = word_in(&words, plain_card, "Before.");
        let middle = word_in(&words, plain_card, "Middle.");
        let plain_gap = f32::from(middle.top()) - f32::from(plain_before.bottom());
        let above = f32::from(formula.top()) - f32::from(before.bottom());
        let below = f32::from(after.top()) - f32::from(formula.bottom());
        assert_eq!(
            (above, below),
            (plain_gap, plain_gap),
            "the formula is set off from the text above and below by the plain gap"
        );
    }

    #[gpui::test]
    async fn two_formulas_one_after_the_other_stand_a_plain_gap_apart(cx: &mut TestAppContext) {
        let canvas = json!({
            "nodes": [
                {"id":"pair","type":"text","x":0,"y":0,"width":600,"height":400,
                 "text":"$$a$$\n\n$$b$$"},
                {"id":"a","type":"text","x":650,"y":0,"width":600,"height":400,"text":"$$a$$"},
                {"id":"b","type":"text","x":1300,"y":0,"width":600,"height":400,"text":"$$b$$"},
                {"id":"plain","type":"text","x":0,"y":500,"width":600,"height":400,
                 "text":"Before.\n\nMiddle."}
            ]
        })
        .to_string();
        let Fixture { view, cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        view.update(cx, |view, cx| {
            view.zoom = 1.0;
            view.fitted = true;
            cx.notify();
        });
        redraw(cx);
        // Each card holds one block, so its content is that block's height; the pair is both
        // blocks and the gap between them.
        let pair = content_bounds("pair", cx);
        let a = content_bounds("a", cx);
        let b = content_bounds("b", cx);
        let plain = content_bounds("plain", cx);
        let words = painted_words(cx);
        let plain_gap = f32::from(word_in(&words, plain, "Middle.").top())
            - f32::from(word_in(&words, plain, "Before.").bottom());
        let between =
            f32::from(pair.size.height) - f32::from(a.size.height) - f32::from(b.size.height);
        assert_eq!(
            between, plain_gap,
            "two formulas are set apart by the plain gap"
        );
    }

    #[gpui::test]
    async fn a_formula_at_the_edge_of_a_card_takes_no_space_outside_it(cx: &mut TestAppContext) {
        let canvas = json!({
            "nodes": [{"id":"edge","type":"text","x":0,"y":0,"width":600,"height":400,
                "text":"$$v = \\sqrt{2 g h}$$"}]
        })
        .to_string();
        let Fixture { view, cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        view.update(cx, |view, cx| {
            view.zoom = 1.0;
            view.fitted = true;
            cx.notify();
        });
        redraw(cx);
        let content = content_bounds("edge", cx);
        let formula = cx
            .debug_bounds("mdlp-layer-formula")
            .expect("the formula is typeset");
        assert_eq!(
            formula.top(),
            content.top(),
            "no space above it at the top of a card"
        );
        assert_eq!(
            formula.bottom(),
            content.bottom(),
            "no space below it at the foot of a card"
        );
    }

    /// The width of the words painted in `card`, from the first to the last.
    fn words_width(words: &[(Bounds<Pixels>, String)], card: Bounds<Pixels>) -> f32 {
        let inside: Vec<Bounds<Pixels>> = words
            .iter()
            .filter(|(bounds, _)| card.contains(&bounds.center()))
            .map(|(bounds, _)| *bounds)
            .collect();
        let left = inside
            .iter()
            .map(|b| f32::from(b.left()))
            .fold(f32::MAX, f32::min);
        let right = inside
            .iter()
            .map(|b| f32::from(b.right()))
            .fold(f32::MIN, f32::max);
        right - left
    }

    /// The painted pieces joined without spaces: a sign that is painted in pieces (`$` and `5`)
    /// is one sign, as a reader sees it.
    fn squeeze(painted: &str) -> String {
        painted.split_whitespace().collect()
    }

    /// Whether `word` is one of the words in `painted`, with its punctuation set aside.
    fn has_word(painted: &str, word: &str) -> bool {
        painted
            .split_whitespace()
            .any(|token| token.trim_matches(|c: char| !c.is_alphanumeric()) == word)
    }

    #[gpui::test]
    async fn a_sentence_shows_its_formulas(cx: &mut TestAppContext) {
        // (the text, the words that must be painted, the signs that must be painted, the signs that
        // must not be)
        let rows: &[(&str, &[&str], &[&str], &[&str])] = &[
            (
                "The flow is $Q = A v$, so $$v$$ falls.",
                &["The", "flow", "is", "so", "falls"],
                &[],
                &["$"],
            ),
            (
                "$x$ starts the line.",
                &["starts", "the", "line"],
                &[],
                &["$"],
            ),
            ("It ends with $x$.", &["It", "ends", "with"], &[], &["$"]),
            (
                "Two $a$ and $b$ formulas.",
                &["Two", "and", "formulas"],
                &[],
                &["$"],
            ),
            (
                "**Bold** words and [[Continuity]] beside $x$.",
                &["Bold", "words", "Continuity", "beside"],
                &[],
                &["$", "*", "[["],
            ),
            (
                "First line with $a$.\nSecond line with $b$ further down.",
                &["First", "line", "Second", "further", "down"],
                &[],
                &["$"],
            ),
            // A price is text; the formula is the one the parser reads (see the tests below).
            (
                "It costs $5, and $x$ is free.",
                &["It", "costs", "and", "is", "free"],
                &["$5"],
                &["$x"],
            ),
            ("\\$5 beside $x$", &["beside"], &["$5"], &["$x"]),
            (
                "From $5 to $6 with $x$.",
                &["From", "with"],
                &["$5", "$6"],
                &["$x"],
            ),
            (
                "See [[Note#Part]] and $x$.",
                &["See", "Note", "Part", "and"],
                &["›"],
                &["#", "$"],
            ),
            (
                "See [[a*b*c]] and $x$.",
                &["See", "a*b*c", "and"],
                &[],
                &["$"],
            ),
            (
                "Some **bold\nstill bold** $x$ here.",
                &["Some", "bold", "still", "here"],
                &[],
                &["$", "*"],
            ),
            (
                "Table line:\n| a | b |\nafter $x$.",
                &["Table", "line", "a", "b", "after"],
                &[],
                &["$"],
            ),
            (
                "Before $x$.\n[note]: see below\nAfter.",
                &["Before", "note", "see", "below", "After"],
                &[],
                &["$"],
            ),
            (
                "Step $x$\n2) second step.",
                &["Step", "second", "step"],
                &["2)"],
                &["$", "2."],
            ),
            (
                "A \"quoted\" word $x$.",
                &["A", "word"],
                &["“quoted”"],
                &["\"", "$"],
            ),
            ("==marked== and $x$.", &["and"], &["==marked=="], &["$"]),
        ];
        let nodes: Vec<serde_json::Value> = rows
            .iter()
            .enumerate()
            .map(|(i, (text, _, _, _))| {
                json!({"id": format!("row{i}"), "type": "text", "x": i * 650, "y": 0,
                    "width": 600, "height": 400, "text": text})
            })
            .collect();
        let canvas = json!({ "nodes": nodes }).to_string();
        let Fixture { cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        redraw(cx);
        let words = painted_words(cx);
        let mut wrong = Vec::new();
        for (i, (text, expected, shows, hides)) in rows.iter().enumerate() {
            let card = content_bounds(&format!("row{i}"), cx);
            let painted = painted_in(&words, card);
            let missing: Vec<&&str> = expected
                .iter()
                .filter(|word| !has_word(&painted, word))
                .collect();
            let absent: Vec<&&str> = shows
                .iter()
                .filter(|sign| !squeeze(&painted).contains(**sign))
                .collect();
            let shown: Vec<&&str> = hides
                .iter()
                .filter(|sign| squeeze(&painted).contains(**sign))
                .collect();
            if !(missing.is_empty() && absent.is_empty() && shown.is_empty()) {
                wrong.push(format!(
                    "{text:?}: painted {painted:?}, missing {missing:?}, not shown {absent:?}, shown {shown:?}"
                ));
            }
        }
        // The second line of a sentence begins under the first.
        let card = content_bounds("row5", cx);
        let first = word_in(&words, card, "First");
        let second = word_in(&words, card, "Second");
        if second.top() <= first.top() {
            wrong.push(format!(
                "the second line is not under the first: {first:?}, {second:?}"
            ));
        }
        // The full stop of a sentence that ends in a formula stands on the line of its words.
        let card = content_bounds("row2", cx);
        let stop = f32::from(word_in(&words, card, ".").top())
            - f32::from(word_in(&words, card, "ends").top());
        if stop.abs() > 1.0 {
            wrong.push(format!("the full stop is {stop}px from the line of ends"));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Opens one card with `text`. The price in it is painted as written, and the formula is drawn
    /// rather than painted as text: the gap across it (`across`) is more than twice a gap between
    /// two words of plain text on the card (`plain`).
    async fn a_card_with_a_price_and_a_formula(
        text: &str,
        plain: (&str, &str),
        across: (&str, &str),
        price_after: Option<&str>,
        cx: &mut TestAppContext,
    ) {
        let canvas = json!({"nodes": [{"id":"price","type":"text","x":0,"y":0,"width":600,
            "height":200,"text": text}]})
        .to_string();
        let Fixture { cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        redraw(cx);
        let words = painted_words(cx);
        let card = content_bounds("price", cx);
        let painted = painted_in(&words, card);
        assert!(
            squeeze(&painted).contains("$5"),
            "the price is painted: {painted}"
        );
        assert!(
            !squeeze(&painted).contains("$x"),
            "the formula is not painted as text: {painted}"
        );
        let gap = |(left, right): (&str, &str)| {
            f32::from(word_in(&words, card, right).left())
                - f32::from(word_in(&words, card, left).right())
        };
        let (plain_gap, formula_gap) = (gap(plain), gap(across));
        assert!(
            formula_gap > 2.0 * plain_gap,
            "the formula takes room: {formula_gap} against a plain gap of {plain_gap}"
        );
        if let Some(before) = price_after {
            // The `$` and the `5,` of a price are one word: one piece, or two pieces whose boxes
            // touch on one line. The gap before the price is a real one, so the check sees gaps.
            let box_of = |sign: &str| {
                words
                    .iter()
                    .find(|(bounds, text)| card.contains(&bounds.center()) && text.as_str() == sign)
                    .map(|(bounds, _)| *bounds)
            };
            let whole = words
                .iter()
                .any(|(bounds, text)| card.contains(&bounds.center()) && text.contains("$5"));
            if !whole {
                let dollar = box_of("$").expect("the $ of the price is painted");
                let five = words
                    .iter()
                    .find(|(bounds, text)| card.contains(&bounds.center()) && text.starts_with('5'))
                    .map(|(bounds, _)| *bounds)
                    .expect("the 5 of the price is painted");
                let across = f32::from(five.left()) - f32::from(dollar.right());
                let lower = f32::from(five.top()) - f32::from(dollar.top());
                assert!(
                    across.abs() <= 1.0 && lower.abs() <= 1.0,
                    "the $ and the 5 of the price are one word: {across} px apart, {lower} px lower"
                );
            }
            let real_gap = f32::from(word_in(&words, card, "$").left())
                - f32::from(word_in(&words, card, before).right());
            assert!(real_gap > 1.0, "the gap before the price is {real_gap} px");
        }
    }

    #[gpui::test]
    async fn a_price_stays_text_and_its_formula_is_drawn(cx: &mut TestAppContext) {
        a_card_with_a_price_and_a_formula(
            "It costs $5, and $x$ is free.",
            ("It", "costs"),
            ("and", "is"),
            Some("costs"),
            cx,
        )
        .await;
    }

    #[gpui::test]
    async fn an_escaped_dollar_stays_text_and_its_formula_is_drawn(cx: &mut TestAppContext) {
        a_card_with_a_price_and_a_formula(
            "\\$5 beside $x$ here.",
            ("$5", "beside"),
            ("beside", "here."),
            None,
            cx,
        )
        .await;
    }

    #[gpui::test]
    async fn a_long_sentence_with_a_formula_keeps_its_last_word(cx: &mut TestAppContext) {
        let mut words: Vec<String> = (1..=400).map(|n| format!("w{n:03}")).collect();
        words.insert(200, "$x$".to_string());
        let canvas = json!({
            "nodes": [{"id":"text","type":"text","x":0,"y":0,"width":600,"height":8000,
                "text": words.join(" ")}]
        })
        .to_string();
        let Fixture { cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        redraw(cx);
        let painted = painted_text(cx);
        assert!(painted.contains("w001"), "{painted}");
        assert!(
            painted.contains("w400"),
            "the last word is painted: {painted}"
        );
    }

    #[gpui::test]
    async fn a_paragraph_that_cannot_be_set_in_words_stays_as_it_is(cx: &mut TestAppContext) {
        // Each keeps its formula as Markdown, and its words: a picture, a web link, a footnote, a
        // list, a quote, a table, a bare address, a link whose definition is elsewhere, and a
        // formula that does not typeset (its source is kept).
        let rows: &[(&str, &[&str], &[&str], &[&str])] = &[
            (
                "See ![pic](https://example.com/p.png) and $x$.",
                &["See", "and"],
                &[],
                &[],
            ),
            (
                "See [Docs](https://example.com/docs) and $x$.",
                &["See", "Docs", "and"],
                &[],
                &[],
            ),
            (
                "A note[^1] and $x$.\n\n[^1]: A footnote.",
                &["A", "and"],
                &["note[1]"],
                &[],
            ),
            ("- item $x$", &["item"], &[], &[]),
            ("> quote $x$", &["quote"], &[], &[]),
            (
                "| a | b |\n| - | - |\n| $x$ | 2 |",
                &["a", "b", "2"],
                &[],
                &[],
            ),
            (
                "See https://example.com and $x$.",
                &["See", "and"],
                &[],
                &[],
            ),
            (
                "See [words][a] with $x$.\n\n[a]: https://example.com",
                &["See", "words", "with"],
                &[],
                &["["],
            ),
            (
                "$0.20 / $0.80 ≈ **$1.00** and $x$.",
                &["and"],
                &["$0.20", "$0.80", "$1.00"],
                &[],
            ),
            ("Pay $5/$6 for $x$.", &["Pay", "for"], &["$5", "$6"], &[]),
            (
                "Broken $\\frac{x}{$ here and words.",
                &["Broken", "here", "and", "words"],
                &["\\frac{x}{"],
                &[],
            ),
        ];
        let nodes: Vec<serde_json::Value> = rows
            .iter()
            .enumerate()
            .map(|(i, (text, _, _, _))| {
                json!({"id": format!("row{i}"), "type": "text", "x": i * 650, "y": 0,
                    "width": 600, "height": 400, "text": text})
            })
            .collect();
        let canvas = json!({ "nodes": nodes }).to_string();
        let Fixture { cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        redraw(cx);
        let words = painted_words(cx);
        let mut wrong = Vec::new();
        for (i, (text, expected, shows, hides)) in rows.iter().enumerate() {
            let painted = painted_in(&words, content_bounds(&format!("row{i}"), cx));
            let missing: Vec<&&str> = expected
                .iter()
                .filter(|word| !has_word(&painted, word))
                .collect();
            let absent: Vec<&&str> = shows
                .iter()
                .filter(|sign| !squeeze(&painted).contains(**sign))
                .collect();
            let shown: Vec<&&str> = hides
                .iter()
                .filter(|sign| squeeze(&painted).contains(**sign))
                .collect();
            if !painted.contains('$')
                || !(missing.is_empty() && absent.is_empty() && shown.is_empty())
            {
                wrong.push(format!(
                    "{text:?}: painted {painted:?}, missing {missing:?}, not shown {absent:?}, shown {shown:?}"
                ));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[gpui::test]
    async fn a_sentence_is_as_wide_at_half_zoom_as_half_its_width(cx: &mut TestAppContext) {
        let canvas = json!({
            "nodes": [{"id":"text","type":"text","x":0,"y":0,"width":600,"height":200,
                "text":"The flow is $Q = A v$ here."}]
        })
        .to_string();
        let Fixture { view, cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        let mut widths = Vec::new();
        for zoom in [1.0, 0.5] {
            view.update(cx, |view, cx| {
                view.zoom = zoom;
                view.fitted = true;
                cx.notify();
            });
            redraw(cx);
            let words = painted_words(cx);
            widths.push(words_width(&words, content_bounds("text", cx)));
        }
        let (full, half) = (widths[0], widths[1]);
        assert!(
            (full - 2.0 * half).abs() <= 2.0,
            "zoom 1 {full}, zoom 0.5 {half}"
        );
    }

    #[gpui::test]
    async fn a_formula_on_a_later_line_leaves_the_line_above_as_it_is(cx: &mut TestAppContext) {
        let canvas = json!({
            "nodes": [
                {"id":"plain","type":"text","x":0,"y":0,"width":600,"height":400,
                 "text":"One.\nTwo."},
                {"id":"sentence","type":"text","x":650,"y":0,"width":600,"height":400,
                 "text":"One.\nTwo $x$."}
            ]
        })
        .to_string();
        let Fixture { cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        redraw(cx);
        let words = painted_words(cx);
        let distance = |id: &str, cx: &mut VisualTestContext| {
            let card = content_bounds(id, cx);
            let one = word_in(&words, card, "One");
            let two = word_in(&words, card, "Two");
            f32::from(two.top()) - f32::from(one.top())
        };
        let plain = distance("plain", cx);
        let sentence = distance("sentence", cx);
        assert!(
            (plain - sentence).abs() <= 1.0,
            "plain {plain}, sentence {sentence}"
        );
    }

    #[gpui::test]
    async fn a_formula_in_a_quote_stays_as_text(cx: &mut TestAppContext) {
        let canvas = json!({
            "nodes": [{"id":"text","type":"text","x":0,"y":0,"width":600,"height":400,
                "text":"A sentence with $$x$$ in it.\n\n> A quote with $$y$$.\n\nAlone:\n\n$$z$$"}]
        })
        .to_string();
        let Fixture { cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        redraw(cx);
        let painted = painted_text(cx);
        // The sentence is drawn with its formula (see a_sentence_shows_its_formulas).
        assert!(!painted.contains("$$x$$"), "{painted}");
        assert!(painted.contains("sentence"), "{painted}");
        assert!(painted.contains("$$y$$"), "{painted}");
        assert!(!painted.contains("$$z$$"), "{painted}");
        assert!(cx.debug_bounds("mdlp-layer-formula").is_some());
    }

    #[gpui::test]
    async fn a_note_card_follows_a_formula_from_wrong_to_right(cx: &mut TestAppContext) {
        let canvas = json!({
            "nodes": [{"id":"note","type":"file","x":0,"y":0,"width":500,"height":240,"file":"note.md"}]
        })
        .to_string();
        let Fixture { fs, cx, .. } = open_canvas_in(
            json!({"map.canvas": canvas, "note.md": "$$\\frac{1}{$$"}),
            cx,
        )
        .await;
        redraw(cx);
        assert!(painted_text(cx).contains("\\frac{1}{"));
        fs.insert_file(
            Path::new(path!("/vault/note.md")),
            b"$$v = \\sqrt{2 g h}$$".to_vec(),
        )
        .await;
        redraw(cx);
        assert!(cx.debug_bounds("mdlp-layer-formula").is_some());
        assert!(!painted_text(cx).contains("$$"));
    }

    #[gpui::test]
    async fn a_reference_link_keeps_its_words_across_a_formula(cx: &mut TestAppContext) {
        let formula = "$$v = \\sqrt{2 g h}$$";
        // One card per row: where the definition stands and where the links are.
        let rows = [
            format!("See [words][a].\n\n{formula}\n\n[a]: https://example.com"),
            format!("[a]: https://example.com\n\n{formula}\n\nSee [words][a]."),
            format!(
                "See [words][a].\n\n{formula}\n\nAgain [words][a].\n\n[a]: https://example.com"
            ),
            format!("See [words].\n\n{formula}\n\n[words]: https://example.com"),
        ];
        let mut nodes: Vec<serde_json::Value> = rows
            .iter()
            .enumerate()
            .map(|(i, text)| {
                json!({"id": format!("row{i}"), "type": "text", "x": i * 650, "y": 0,
                    "width": 600, "height": 400, "text": text})
            })
            .collect();
        // A definition after a formula takes no height of its own.
        nodes.push(
            json!({"id":"alone","type":"text","x":0,"y":500,"width":600,"height":400,
            "text":"$$a$$"}),
        );
        nodes.push(
            json!({"id":"defined","type":"text","x":650,"y":500,"width":600,"height":400,
            "text":"$$a$$\n\n[a]: https://example.com"}),
        );
        let canvas = json!({ "nodes": nodes }).to_string();
        let Fixture { cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        redraw(cx);
        let words = painted_words(cx);
        let mut wrong = Vec::new();
        for i in 0..rows.len() {
            let painted = painted_in(&words, content_bounds(&format!("row{i}"), cx));
            let words_kept = painted.contains("See") && painted.contains("words");
            let brackets_left = ["[words]", "[a]", "example.com"]
                .iter()
                .any(|left| painted.contains(left));
            if !words_kept || brackets_left {
                wrong.push(format!("row {i}: {painted}"));
            }
        }
        let alone = content_bounds("alone", cx).size.height;
        let defined = content_bounds("defined", cx).size.height;
        if alone != defined {
            wrong.push(format!(
                "a definition changes the height: {alone:?} and {defined:?}"
            ));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[gpui::test]
    async fn a_note_card_follows_an_edit_by_itself(cx: &mut TestAppContext) {
        fn formula_width(cx: &mut VisualTestContext) -> Option<f32> {
            cx.debug_bounds("mdlp-layer-formula")
                .map(|bounds| f32::from(bounds.size.width))
        }
        // What changes, the note before the edit, and after it.
        let rows = [
            (
                "only the formula between two paragraphs",
                "Before.\n\n$$x$$\n\nAfter.",
                "Before.\n\n$$v = \\sqrt{2 g h}$$\n\nAfter.",
            ),
            (
                "a note that is only a formula",
                "$$x$$",
                "$$v = \\sqrt{2 g h}$$",
            ),
            ("everything taken away", "$$x$$", ""),
        ];
        let canvas = json!({"nodes": [
            {"id":"note","type":"file","x":0,"y":0,"width":500,"height":240,"file":"note.md"}
        ]})
        .to_string();
        let mut wrong = Vec::new();
        for (what, before, after) in rows {
            let Fixture { fs, cx, .. } =
                open_canvas_in(json!({"map.canvas": canvas, "note.md": before}), cx).await;
            redraw(cx);
            let width_before = formula_width(cx);
            fs.insert_file(
                Path::new(path!("/vault/note.md")),
                after.as_bytes().to_vec(),
            )
            .await;
            // No redraw here: the card must follow the edit by itself.
            cx.run_until_parked();
            let width_after = formula_width(cx);
            let follows = if after.is_empty() {
                width_after.is_none()
            } else {
                matches!((width_before, width_after), (Some(was), Some(now)) if now > was)
            };
            if !follows {
                wrong.push(format!(
                    "{what}: formula width {width_before:?} then {width_after:?}"
                ));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[gpui::test]
    async fn clicking_a_note_card_opens_the_note(cx: &mut TestAppContext) {
        let Fixture { workspace, cx, .. } = open_canvas(cx).await;
        click(card_center("note", cx), cx);
        assert_eq!(
            active_path(&workspace, cx).as_deref(),
            Some("notes/Chen2021.md")
        );
    }

    #[gpui::test]
    async fn clicking_cards_that_open_nothing_stays_on_the_canvas(cx: &mut TestAppContext) {
        let Fixture { workspace, cx, .. } = open_canvas(cx).await;
        for id in ["gone", "claim", "app"] {
            click(card_center(id, cx), cx);
            assert_eq!(active_path(&workspace, cx).as_deref(), Some("map.canvas"));
        }
        assert_eq!(
            cx.opened_url(),
            None,
            "a link to a local application is not followed"
        );

        click(card_center("web", cx), cx);
        assert_eq!(cx.opened_url().as_deref(), Some("https://jsoncanvas.org/"));
    }

    /// A drag that starts on a card pans the canvas; it is not a click.
    #[gpui::test]
    async fn dragging_pans_instead_of_opening(cx: &mut TestAppContext) {
        let Fixture {
            workspace,
            view,
            cx,
            ..
        } = open_canvas(cx).await;
        let offset_before = view.read_with(cx, |view, _| view.offset);
        let start = card_center("note", cx);
        let end = point(start.x + px(120.0), start.y + px(30.0));
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        let offset_after = view.read_with(cx, |view, _| view.offset);
        assert_eq!(
            point(
                offset_after.x - offset_before.x,
                offset_after.y - offset_before.y
            ),
            point(120.0, 30.0)
        );
        assert_eq!(active_path(&workspace, cx).as_deref(), Some("map.canvas"));
    }

    /// The point of the viewer: an agent rewrites the file, and the canvas
    /// on screen follows. A write caught halfway keeps the last good canvas.
    #[gpui::test]
    async fn the_canvas_follows_the_file_on_disk(cx: &mut TestAppContext) {
        let Fixture { fs, view, cx, .. } = open_canvas(cx).await;
        let canvas_path = Path::new(path!("/vault/map.canvas"));

        fs.insert_file(canvas_path, br#"{"nodes": [{"id":"only","type":"text","x":0,"y":0,"width":100,"height":50,"text":"new"}]}"#.to_vec())
            .await;
        redraw(cx);
        view.read_with(cx, |view, _| {
            let ids: Vec<_> = view
                .canvas
                .nodes
                .iter()
                .map(|node| node.id.as_str())
                .collect();
            assert_eq!(ids, ["only"]);
            assert!(view.cards.len() == 1 && view.note_buffers.is_empty());
        });

        fs.insert_file(canvas_path, br#"{"nodes": [{"id":"#.to_vec())
            .await;
        redraw(cx);
        view.read_with(cx, |view, _| {
            assert_eq!(view.canvas.nodes.len(), 1, "the last good canvas stays");
            assert!(view.parse_error.is_some());
        });
    }

    #[gpui::test]
    async fn a_note_card_follows_edits_to_its_note(cx: &mut TestAppContext) {
        let Fixture { fs, view, cx, .. } = open_canvas(cx).await;
        fs.insert_file(
            Path::new(path!("/vault/notes/Chen2021.md")),
            b"# Chen (2021)\nRevised.".to_vec(),
        )
        .await;
        redraw(cx);
        let shown = view.read_with(cx, |view, cx| match &view.cards["note"].content {
            CardContent::Note { body, .. } => body.read(cx).source.to_string(),
            _ => panic!("still a note"),
        });
        assert_eq!(shown, "# Chen (2021)\nRevised.");
    }

    #[gpui::test]
    async fn a_note_card_keeps_its_words_in_the_frame_after_an_edit(cx: &mut TestAppContext) {
        let canvas = json!({
            "nodes": [{"id":"note","type":"file","x":0,"y":0,"width":500,"height":240,"file":"note.md"}]
        })
        .to_string();
        let Fixture { view, cx, .. } = open_canvas_in(
            json!({"map.canvas": canvas, "note.md": "Old words here."}),
            cx,
        )
        .await;
        redraw(cx);
        assert!(painted_text(cx).contains("Old words here."));
        let buffer = view.read_with(cx, |view, _| view.note_buffers["note"].0.clone());
        // A formula comes before the words: they are then in a new place in the list of blocks.
        buffer.update(cx, |buffer, cx| {
            buffer.edit([(0..0, "$$x$$\n\n")], None, cx);
        });
        // One frame, before the background work of the new text has run: the words stay in view.
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(
            painted_text(cx).contains("Old words here."),
            "{}",
            painted_text(cx)
        );
        redraw(cx);
        let painted = painted_text(cx);
        assert!(painted.contains("Old words here."), "{painted}");
        assert!(!painted.contains("$$"), "{painted}");
    }

    #[gpui::test]
    async fn edit_json_opens_the_file_beside_the_canvas(cx: &mut TestAppContext) {
        let Fixture {
            workspace,
            view,
            cx,
            ..
        } = open_canvas(cx).await;
        view.update_in(cx, |view, window, cx| view.edit_json(&EditJson, window, cx));
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.panes().len(), 2);
            let editor = workspace
                .active_item(cx)
                .and_then(|item| item.downcast::<Editor>())
                .expect("the JSON opens in an editor");
            assert!(editor.read(cx).text(cx).contains("\"nodes\""));
        });
    }

    /// "Ärger" as one precomposed character, and as an A plus a combining
    /// diaeresis. They look identical and name the same file on macOS, but
    /// compare unequal byte for byte.
    const PRECOMPOSED: &str = "\u{00c4}rger.md";
    const DECOMPOSED: &str = "A\u{0308}rger.md";

    async fn assert_note_found_across_normalization(
        name_on_disk: &str,
        name_in_canvas: &str,
        cx: &mut TestAppContext,
    ) {
        assert_ne!(name_on_disk, name_in_canvas);
        let canvas = json!({
            "nodes": [{
                "id": "note", "type": "file", "x": 0, "y": 0, "width": 300, "height": 200,
                "file": format!("notes/{name_in_canvas}"),
            }],
        })
        .to_string();
        let Fixture {
            workspace,
            view,
            cx,
            ..
        } = open_canvas_in(
            json!({
                "map.canvas": canvas,
                "notes": { name_on_disk: "# \u{00c4}rger\nFound." },
            }),
            cx,
        )
        .await;

        let shown = view.read_with(cx, |view, cx| match &view.cards["note"].content {
            CardContent::Note { body, .. } => body.read(cx).source.to_string(),
            CardContent::Missing { .. } => panic!("the note was reported missing"),
            _ => panic!("a markdown file is shown as a note"),
        });
        assert_eq!(shown, "# \u{00c4}rger\nFound.");

        click(card_center("note", cx), cx);
        assert_eq!(
            active_path(&workspace, cx),
            Some(format!("notes/{name_on_disk}")),
            "clicking opens the file as it is named on disk"
        );
    }

    #[gpui::test]
    async fn a_precomposed_path_finds_a_decomposed_file(cx: &mut TestAppContext) {
        assert_note_found_across_normalization(DECOMPOSED, PRECOMPOSED, cx).await;
    }

    #[gpui::test]
    async fn a_decomposed_path_finds_a_precomposed_file(cx: &mut TestAppContext) {
        assert_note_found_across_normalization(PRECOMPOSED, DECOMPOSED, cx).await;
    }

    #[gpui::test]
    async fn wheel_zoom_keeps_the_point_under_the_pointer_and_reverses(cx: &mut TestAppContext) {
        let Fixture { view, cx, .. } = open_canvas(cx).await;
        let viewport = view.read_with(cx, |view, _| view.viewport.get());
        assert!(viewport.size.width > px(0.0) && viewport.size.height > px(0.0));
        let pointer = point(
            viewport.origin.x + viewport.size.width * 0.25,
            viewport.origin.y + viewport.size.height * 0.35,
        );
        let state = |cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| {
                let local = view.to_viewport(pointer);
                let on_canvas = point(
                    (local.x - view.offset.x) / view.zoom,
                    (local.y - view.offset.y) / view.zoom,
                );
                (view.zoom, on_canvas)
            })
        };
        let ctrl_scroll = |delta: ScrollDelta, cx: &mut VisualTestContext| {
            cx.simulate_event(ScrollEvent {
                position: pointer,
                delta,
                modifiers: Modifiers::control(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            });
            redraw(cx);
        };

        let (zoom_before, point_before) = state(cx);
        assert!(zoom_before > 0.1 && zoom_before < 3.0);

        ctrl_scroll(ScrollDelta::Lines(point(0.0, 3.0)), cx);
        let (zoom_after, point_after) = state(cx);
        let ratio = zoom_after / zoom_before;
        assert!(
            (1.10..=1.20).contains(&ratio),
            "one wheel notch zoomed by {ratio:.3}x (expected 1.10x..=1.20x)"
        );
        assert!(
            (point_after.x - point_before.x).abs() < 1e-3
                && (point_after.y - point_before.y).abs() < 1e-3,
            "point under pointer drifted from {point_before:?} to {point_after:?}"
        );

        ctrl_scroll(ScrollDelta::Lines(point(0.0, -3.0)), cx);
        let (zoom_back, point_back) = state(cx);
        assert!(
            (zoom_back - zoom_before).abs() < 1e-4,
            "zoom did not return: {zoom_before} -> {zoom_back}"
        );
        assert!(
            (point_back.x - point_before.x).abs() < 1e-3
                && (point_back.y - point_before.y).abs() < 1e-3,
            "point under pointer drifted on zoom out: {point_before:?} -> {point_back:?}"
        );

        ctrl_scroll(ScrollDelta::Pixels(point(px(0.0), px(10.0))), cx);
        let (zoom_pixel, point_pixel) = state(cx);
        let pixel_ratio = zoom_pixel / zoom_before;
        assert!(
            pixel_ratio > 1.0 && pixel_ratio < 1.10,
            "small trackpad delta zoomed by {pixel_ratio:.3}x (expected smooth < 1.10x)"
        );
        assert!(
            (point_pixel.x - point_before.x).abs() < 1e-3
                && (point_pixel.y - point_before.y).abs() < 1e-3,
            "point under pointer drifted on trackpad zoom: {point_before:?} -> {point_pixel:?}"
        );

        ctrl_scroll(ScrollDelta::Pixels(point(px(0.0), px(-10.0))), cx);
        let (zoom_pixel_back, _) = state(cx);
        assert!(
            (zoom_pixel_back - zoom_before).abs() < 1e-4,
            "trackpad zoom did not return: {zoom_before} -> {zoom_pixel_back}"
        );
    }

    #[test]
    fn card_spacing_scales_with_the_zoom() {
        let mut style = MarkdownStyle::default();
        style.paragraph_spacing = px(16.);
        style.list_spacing = px(12.);
        style.table_cell_padding = point(px(10.), px(4.));
        style.code_block.padding.top = Some(px(12.).into());
        style.heading.margin.bottom = Some(Length::Definite(px(12.).into()));

        scale_fixed_spacing(&mut style, 0.5);

        assert_eq!(style.paragraph_spacing, px(8.));
        assert_eq!(style.list_spacing, px(6.));
        assert_eq!(style.table_cell_padding, point(px(5.), px(2.)));
        assert_eq!(style.code_block.padding.top, Some(px(6.).into()));
        assert_eq!(
            style.heading.margin.bottom,
            Some(Length::Definite(px(6.).into()))
        );
    }

    /// Opens one card of `width` with `text` at `zoom`. Returns the box of the formula drawn in its
    /// line (if one is drawn) and the content box of the card.
    async fn a_sentence_in_a_card(
        text: &str,
        width: f32,
        zoom: f32,
        cx: &mut TestAppContext,
    ) -> (Option<Bounds<Pixels>>, Bounds<Pixels>) {
        let canvas = json!({"nodes": [{"id":"card","type":"text","x":0,"y":0,
            "width":width,"height":400,"text": text}]})
        .to_string();
        let Fixture { view, cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        view.update(cx, |view, cx| {
            view.zoom = zoom;
            view.fitted = true;
            cx.notify();
        });
        redraw(cx);
        (
            cx.debug_bounds("mdlp-inline-formula"),
            content_bounds("card", cx),
        )
    }

    #[gpui::test]
    async fn a_wide_formula_in_a_sentence_stays_in_its_card(cx: &mut TestAppContext) {
        // Twelve fractions in a sum: far wider than a card of 250 px.
        let terms: Vec<String> = (1..=12)
            .map(|i| format!("\\frac{{a_{i}}}{{b_{i}}}"))
            .collect();
        let wide = format!("The total is ${}$ here.", terms.join("+"));
        for zoom in [1.0, 0.5] {
            let (wide_box, card) = a_sentence_in_a_card(&wide, 250.0, zoom, cx).await;
            let wide_box = wide_box.expect("the wide formula is drawn in its line");
            let (left, right) = (f32::from(wide_box.left()), f32::from(wide_box.right()));
            let (card_left, card_right) = (f32::from(card.left()), f32::from(card.right()));
            assert!(
                left >= card_left - 1.0 && right <= card_right + 1.0,
                "at zoom {zoom}, the wide formula runs from {left} to {right}, its card's content from {card_left} to {card_right}"
            );
            let height = f32::from(wide_box.size.height);
            assert!(
                height > 4.0,
                "at zoom {zoom}, the wide formula is {height} px high"
            );
        }
        let short = "The total is $x$ here.";
        let (short_250, _) = a_sentence_in_a_card(short, 250.0, 1.0, cx).await;
        let (short_600, _) = a_sentence_in_a_card(short, 600.0, 1.0, cx).await;
        let short_250 = short_250.expect("the short formula is drawn in its line");
        let short_600 = short_600.expect("the short formula is drawn in its line");
        let (width_250, width_600) = (
            f32::from(short_250.size.width),
            f32::from(short_600.size.width),
        );
        let (height_250, height_600) = (
            f32::from(short_250.size.height),
            f32::from(short_600.size.height),
        );
        assert!(
            (width_250 - width_600).abs() <= 0.5 && (height_250 - height_600).abs() <= 0.5,
            "a short formula is {width_250} by {height_250} in a card of 250 and {width_600} by {height_600} in one of 600"
        );
    }

    #[gpui::test]
    async fn a_wide_formula_in_a_sentence_does_not_panic_in_a_card_of_20(cx: &mut TestAppContext) {
        let terms: Vec<String> = (1..=12)
            .map(|i| format!("\\frac{{a_{i}}}{{b_{i}}}"))
            .collect();
        let wide = format!("The total is ${}$ here.", terms.join("+"));
        let (formula, card) = a_sentence_in_a_card(&wide, 20.0, 1.0, cx).await;
        if let Some(formula) = formula {
            let right = f32::from(formula.right());
            let card_right = f32::from(card.right());
            assert!(
                right <= card_right + 1.0,
                "the formula in a card of 20 runs to {right}, its content to {card_right}"
            );
        }
    }

    /// What is wrong with one sentence drawn in a card of 250 px at `zoom`. A word is counted by its
    /// signs, 0.6 em each, because the painted box stops where the card cuts it.
    async fn sentence_problems(
        text: &str,
        zoom: f32,
        same_row: &[&str],
        single_row: bool,
        below: Option<&str>,
        cx: &mut TestAppContext,
    ) -> Vec<String> {
        let canvas = json!({"nodes": [{"id":"one","type":"text","x":0,"y":0,"width":250,
            "height":500,"text": text}]})
        .to_string();
        let Fixture { view, cx, .. } = open_canvas_in(json!({"map.canvas": canvas}), cx).await;
        view.update(cx, |view, cx| {
            view.zoom = zoom;
            view.fitted = true;
            cx.notify();
        });
        redraw(cx);
        let content = content_bounds("one", cx);
        let width = f32::from(content.size.width);
        let line = 21.0 * zoom;
        let words = painted_words(cx);
        let inside: Vec<(Bounds<Pixels>, String)> = words
            .iter()
            .filter(|(bounds, _)| {
                bounds.left() >= content.left()
                    && bounds.top() >= content.top()
                    && bounds.top() < content.bottom()
            })
            .cloned()
            .collect();
        let mut problems = Vec::new();
        for (bounds, piece) in &inside {
            let rows = (f32::from(bounds.size.height) / line).round();
            let from_left = f32::from(bounds.left()) - f32::from(content.left());
            let full = piece.chars().count() as f32 * 8.4 * zoom;
            if rows <= 1.0 && from_left + full > width + 0.5 {
                problems.push(format!(
                    "{piece:?} runs to {:.0} px in a column of {width:.0}",
                    from_left + full
                ));
            }
        }
        let tops: Vec<f32> = inside.iter().map(|(b, _)| f32::from(b.top())).collect();
        let lowest = tops.iter().cloned().fold(f32::MIN, f32::max);
        let highest = tops.iter().cloned().fold(f32::MAX, f32::min);
        if single_row && lowest - highest > 1.0 {
            problems.push("the words are not on one row".into());
        }
        let row_tops: Vec<f32> = same_row
            .iter()
            .map(|word| f32::from(word_in(&words, content, word).top()))
            .collect();
        if row_tops.iter().any(|top| (top - row_tops[0]).abs() > 1.0) {
            problems.push(format!("{same_row:?} are not on one row: {row_tops:?}"));
        }
        if let Some(formula) = cx.debug_bounds("mdlp-inline-formula") {
            let (left, right) = (f32::from(formula.left()), f32::from(formula.right()));
            let (edge_left, edge_right) = (f32::from(content.left()), f32::from(content.right()));
            if left < edge_left - 1.0 || right > edge_right + 1.0 {
                problems.push(format!(
                    "the formula runs from {left:.0} to {right:.0}, the column from {edge_left:.0} to {edge_right:.0}"
                ));
            }
            if let Some(first) = below {
                let first_top = f32::from(word_in(&words, content, first).top());
                if f32::from(formula.top()) <= first_top + 1.0 {
                    problems.push(format!("the last formula is not below {first:?}"));
                }
            }
        }
        problems
    }

    #[gpui::test]
    async fn nothing_in_a_sentence_is_cut_at_the_card_edge(cx: &mut TestAppContext) {
        let bernoulli =
            r"p_1 + \frac{1}{2}\rho v_1^2 + \rho g z_1 = p_2 + \frac{1}{2}\rho v_2^2 + \rho g z_2";
        // (the text, the words that must share one row, whether all of it is one row, the word
        // whose row the last formula must be below)
        let rows: Vec<(String, &[&str], bool, Option<&str>)> = vec![
            (format!("Then ${bernoulli}$ holds."), &[], false, None),
            (
                format!("Then ${bernoulli}$,${bernoulli}$ hold."),
                &[],
                false,
                Some("Then"),
            ),
            (
                format!("The ${bernoulli}$-equation holds."),
                &[],
                false,
                None,
            ),
            (format!("Then (${bernoulli}$)."), &[], false, None),
            (
                r"The pressure is $p = \SI{5}{\kilo\pascal} + \rho g z_1 - \SI{3}{\bar}$ here."
                    .into(),
                &[],
                false,
                None,
            ),
            (
                "The $h$ is `heat_transfer_coefficient_outside_wall` here.".into(),
                &[],
                false,
                None,
            ),
            (
                "The $h$ is the Wärmeübertragungskoeffizient here.".into(),
                &[],
                false,
                None,
            ),
            (
                "The $h$ is in [[heat-transfer-coefficients-of-air-and-water]] here.".into(),
                &[],
                false,
                None,
            ),
            (
                "The $h$ is in Thermodynamics/Convection/Coefficients/Air.md here.".into(),
                &[],
                false,
                None,
            ),
            // A word that fits stays in one row.
            ("Then $x$.".into(), &[], true, None),
            ("It costs $5, $x$.".into(), &[], true, None),
            // The stop stands on the row of its word.
            ("It ends with $x$.".into(), &["ends", "."], false, None),
        ];
        let mut wrong = Vec::new();
        for (text, same_row, single_row, below) in &rows {
            for zoom in [1.0, 2.0] {
                for problem in
                    sentence_problems(text, zoom, same_row, *single_row, *below, cx).await
                {
                    wrong.push(format!("{text:?} at zoom {zoom}: {problem}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
