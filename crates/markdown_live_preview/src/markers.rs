//! What a reading of a note produces: its markers and their kinds.

use crate::{
    callout_text::{CalloutKind, CalloutSyntax},
    empty_rows, frames_page, reading,
    sections::OwnSection,
    still_page::LastDrawing,
    tables::TableStructure,
};
use collections::HashMap;
use gpui::SharedString;
use math_render::MathStyle;
use multi_buffer::Anchor;
use std::ops::Range;
// Names that only the doc comments here point to.
#[cfg(doc)]
use crate::{
    embeds::EmbedCache, formulas::MathCache, reveal_source_only_while_focused, still_page,
};

pub(super) struct MarkerSet {
    /// Which text these marks describe. None while the parser is still at work.
    pub(super) edits: Option<usize>,
    /// The note as it was read around its empty table rows, if there are any.
    pub(super) read_again: Option<empty_rows::ReadAgain>,
    pub(super) inline: Vec<InlineMarker>,
    pub(super) blocks: Vec<BlockMarker>,
    /// Those with text beside them, which is not replaced: they are drawn under it. In the order
    /// of the note.
    pub(super) pictures: Vec<BlockMarker>,
    /// The heading block that names the reference list, when the note has
    /// one; `attach_references_block` turns it into the rendered list.
    pub(super) references_heading: Option<Range<Anchor>>,
    /// Ranges that get an always-on strikethrough text decoration: themes
    /// color `~~struck~~` spans but do not apply the actual line-through, and
    /// with the delimiters hidden there would otherwise be no visual cue.
    pub(super) strikethrough: Vec<Range<Anchor>>,
    /// Emphasis content, restyled preview-like (plain text color, true
    /// italic/bold) instead of source-mode syntax-highlight colors.
    pub(super) italic: Vec<Range<Anchor>>,
    pub(super) bold: Vec<Range<Anchor>>,
    pub(super) false_emphasis: Vec<Range<Anchor>>,
    /// Link text, restyled to upright accent color so links read as
    /// clickable color while italics remain the only slanted text.
    pub(super) link_text: Vec<Range<Anchor>>,
    /// All `[label]: url` reference definitions in the document, appended to
    /// each widget's mini-document so reference links and images resolve.
    pub(super) definitions: String,
    /// Definition lines are muted: the preview hides them entirely, but
    /// invisible text is confusing in an editor, so they recede instead.
    pub(super) definition_ranges: Vec<Range<Anchor>>,
    /// Ordered-list markers, restyled to the plain text color for
    /// consistency with bullet glyphs.
    pub(super) ordered_markers: Vec<Range<Anchor>>,
    /// In the order of the note, each before the items in it.
    pub(super) list_items: Vec<reading::page::ListItem>,
    /// Code that is one by the spaces before it, without a fence.
    pub(super) indented_code: Vec<Range<Anchor>>,
    /// Pandoc-style citation keys (`@key` including the `@`), styled as
    /// reference chips once the surrounding brackets are concealed.
    pub(super) citations: Vec<Range<Anchor>>,
    /// Whole bracketed citation groups (`[...]` inclusive). A citation is
    /// inserted as one token through completion, so backspacing at a group's
    /// end (or forward-deleting at its start) removes the whole group.
    pub(super) citation_groups: Vec<Range<Anchor>>,
    /// Bare in-text citation keys (`@key` outside any brackets). Pandoc
    /// treats these as citations exactly like bracketed ones, and so does
    /// the styling: chip when the key resolves, red flag when it does not.
    /// The flagging only starts once the vault has a bibliography with
    /// entries, which is what keeps `@handles` in bib-less prose unflagged.
    pub(super) bare_citations: Vec<Range<Anchor>>,
    /// Bodies of Obsidian `==highlight==` marks, painted with a highlighter
    /// background once the `==` delimiters are concealed.
    pub(super) highlights: Vec<Range<Anchor>>,
    /// Obsidian tags (`#tag`, `#area/topic`), styled as chips. Unlike the
    /// other inline constructs a tag has no syntax to hide: the `#` is part
    /// of the tag's name, so it is styled in place rather than concealed.
    pub(super) tags: Vec<Range<Anchor>>,
    /// Inline code content (between the backticks), styled like the
    /// preview's pill: plain text color on a faint background.
    pub(super) code: Vec<Range<Anchor>>,
    /// Line breaks inside a paragraph that markdown reads as a space, each
    /// with the indentation that follows it. Joined for display only where
    /// the editor stands in for a rendered document; see
    /// [`reveal_source_only_while_focused`].
    pub(super) soft_breaks: Vec<Range<Anchor>>,
    /// The whole note, which a body holding part of it needs to draw a
    /// section of it. Empty unless something here embeds one.
    pub(super) note_text: SharedString,
    /// The sections of the note that `![[#Heading]]` embeds here name, by
    /// what follows the `#`.
    pub(super) own_sections: HashMap<String, OwnSection>,
    /// The comments and block ids, sorted, each with the newline that goes
    /// with it. A widget drawn from its source leaves them out.
    pub(super) hidden: Vec<Range<Anchor>>,
}

#[derive(Clone)]
pub(super) struct InlineMarker {
    pub(super) range: Range<Anchor>,
    pub(super) kind: InlineKind,
}

impl InlineMarker {
    /// The text that shows the marker's source while the selection touches it:
    /// the enclosing construct, or for list markers the marker itself, leaving
    /// the rest of the line rendered.
    pub(super) fn reveal_span(&self) -> &Range<Anchor> {
        match &self.kind {
            InlineKind::Hide { reveal_span, .. } | InlineKind::LineBreak { reveal_span, .. } => {
                reveal_span
            }
            // Math reveals when the selection touches the formula, so putting
            // the cursor in it hands back the LaTeX to edit.
            InlineKind::Bullet
            | InlineKind::Checkbox { .. }
            | InlineKind::Footnote { .. }
            | InlineKind::Link { .. }
            | InlineKind::Citation { .. }
            | InlineKind::Math { .. } => &self.range,
        }
    }
}

#[derive(Clone)]
pub(super) enum InlineKind {
    /// Pure syntax to hide: emphasis delimiters, backticks, link brackets and
    /// destinations, etc. Reveals when the selection touches the enclosing
    /// construct (per-token reveal), not the whole line.
    Hide {
        /// The whole construct (e.g. `**bold**` including delimiters); the
        /// marker reveals when the selection touches this span.
        reveal_span: Range<Anchor>,
        /// Leave escapes visible while writing, including unmatched math delimiters.
        reading_only: bool,
    },
    /// `<br>` and the space after it, which ends its row. See `line_break`.
    LineBreak {
        /// The line of the file: the mark shows while that one is edited.
        reveal_span: Range<Anchor>,
        /// Its `>`, which ends the row where the mark shows.
        close: Range<Anchor>,
        /// Not where the line of the file ends right after it anyway.
        breaks: bool,
    },
    /// An unordered list marker, rendered as a bullet glyph.
    Bullet,
    /// A task list marker (`- [ ]` / `- [x]`), rendered as a clickable checkbox.
    Checkbox {
        checked: bool,
        /// The range of the `[ ]`/`[x]` marker itself, edited on toggle.
        marker_range: Range<Anchor>,
    },
    /// A footnote reference (`[^label]`), rendered as a raised chip carrying
    /// the label, the way a preview renders a superscript marker.
    Footnote {
        label: SharedString,
        is_definition: bool,
    },
    /// A link rendered as its display text, opening its target on a plain
    /// click the way Obsidian's live preview does. The whole construct is
    /// concealed rather than just its syntax so the text can own the click;
    /// putting the cursor next to it hands back the raw markdown to edit.
    Link {
        destination: LinkDestination,
        label: SharedString,
    },
    /// A citation group (`[@key, p. 3; @other]` or a bare `@key`) rendered as
    /// the note's CSL style's in-text form, `(Vaswani et al., 2017, p. 3)` or
    /// `[1]`. The whole group is concealed; touching it hands back the
    /// source with its key chips.
    Citation { rendered: SharedString },
    /// A LaTeX formula (`$x$` or `$$x$$`), rendered as a typeset image.
    ///
    /// Rendering is asynchronous, so the placeholder reads whatever the shared
    /// [`MathCache`] holds for `source`; until that resolves it falls back to
    /// the LaTeX source, which is also what a formula that fails to parse keeps
    /// showing.
    Math {
        source: SharedString,
        style: MathStyle,
    },
}

/// Where a clickable link leads.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum LinkDestination {
    /// What follows `[[` up to the alias pipe: a note name, with its
    /// `#heading` part if any, resolved against the whole project.
    Wikilink(SharedString),
    /// A markdown link's destination: a URL, or a path relative to the note.
    Markdown(SharedString),
}

pub(super) struct BlockMarker {
    pub(super) range: Range<Anchor>,
    pub(super) height_estimate: u32,
    pub(super) kind: BlockRenderKind,
    /// Leading-whitespace columns of the first line, so nested widgets (e.g.
    /// a code block inside a list item) keep their indentation.
    pub(super) indent_columns: u32,
    /// What a display formula last drew. Handed from marker to marker as the
    /// source is edited, see [`still_page::keep_formulas`].
    pub(super) last_drawing: LastDrawing,
    /// A display formula whose source does not read as one for the moment. It
    /// is drawn only under its source, never in place of it.
    pub(super) held: bool,
}

/// The warning under a References list, with a link to what fixes it.
#[derive(Clone, PartialEq)]
pub(super) struct ReferencesNote {
    pub(super) text: SharedString,
    pub(super) link_label: SharedString,
    pub(super) url: SharedString,
}

#[derive(Clone, PartialEq)]
pub(super) enum BlockRenderKind {
    /// Rendered through `MarkdownElement`.
    Markdown,
    /// A plain block quote (`> text`), rendered with a body editor so formulas,
    /// tables, and nested callouts work inside it.
    Quote,
    /// An ATX heading. It stays rendered when selected, showing its raw
    /// source inside the styled block so keyboard navigation does not collapse
    /// the heading back to an ordinary editor line.
    Heading { level: u8 },
    /// A horizontal rule, rendered as a plain divider: a lone `---` fed to
    /// the markdown parser would be misread as a frontmatter opener.
    Rule,
    /// YAML/TOML frontmatter, rendered as a compact properties card instead
    /// of the markdown crate's oversized metadata table.
    Frontmatter,
    /// A pipe table rendered as an editable grid: clicking a cell mounts a
    /// single-line editor over it, and structural buttons add rows/columns.
    Table(TableStructure),
    /// A standalone image, width-capped and honoring Obsidian's
    /// `![alt|640](path)` size syntax. When the destination is known the
    /// widget renders a bare image element (which the selection border hugs
    /// exactly), as it does for a reference-style image once its label is
    /// looked up; one with an undefined label falls back to the markdown
    /// renderer.
    Image {
        wish: frames_page::PageWish,
        destination: Option<String>,
        alt: String,
    },
    /// A drawing that is written in the note, `<svg>…</svg>`.
    Svg,
    /// A page of a PDF, counted from 0 (`![[sheet.pdf#page=3|400]]`).
    PdfPage {
        target: String,
        page_index: usize,
        whole_file: bool,
        display_width: Option<f32>,
    },
    /// A page of drawings with a slider, or the line that stands for a page
    /// without them.
    SliderPage(frames_page::PageLine),
    /// An Obsidian note transclusion (`![[Note]]`, `![[Note#Heading]]`),
    /// rendered as a card holding the target note's markdown. The body is
    /// loaded asynchronously and reaches the widget through [`EmbedCache`].
    /// An empty target is the note itself, whose text is already at hand.
    Embed {
        target: String,
        section: Option<String>,
    },
    /// An Obsidian callout (`> [!note] Title`), rendered as a title line with
    /// its body under it. `collapse` carries what the `+`/`-` suffix asked
    /// for: `None` when the callout is not collapsible at all.
    Callout {
        kind: CalloutKind,
        title: String,
        collapse: Option<bool>,
        syntax: CalloutSyntax,
    },
    /// A `References` (or `Bibliography`) heading, rendered together with the
    /// reference-list entries for every work the note cites, formatted in
    /// the note's CSL style. Each item is `(key, rendered text)`.
    References {
        items: Vec<(SharedString, SharedString)>,
        /// A line under the list, e.g. that the frontmatter names a style
        /// that is not bundled and APA is showing instead.
        note: Option<ReferencesNote>,
    },
    /// Display math (`$$...$$` alone on its lines), rendered as a centered
    /// typeset formula. Unlike other blocks, revealing its source does not
    /// remove the widget: the rendering stays below the source lines and
    /// live-updates while the formula is edited, following Obsidian.
    Math {
        /// The LaTeX between the delimiters.
        source: String,
    },
}

impl BlockRenderKind {
    /// Whether the widget stays when the selection reaches its lines. These
    /// are edited in place, and show their source only on request.
    pub(super) fn stays_drawn_when_selected(&self) -> bool {
        matches!(
            self,
            Self::Table(_) | Self::Image { .. } | Self::Svg | Self::Frontmatter
        )
    }
}
