//! A callout on a page being read: a filled box with its kind's colour and icon.

use std::ops::Range;

use editor::{Editor, display_map::BlockContext};
use gpui::{AnyElement, App, Hsla, Svg, WeakEntity, relative, svg};
use multi_buffer::Anchor;
use ui::prelude::*;

use super::{
    marked_title,
    measures::{CALLOUT_FILL, Measures},
};
use crate::{
    callout_block::{CalloutBodyEditor, toggle_callout},
    callout_text::CalloutKind,
    callout_title::CalloutTitle,
    page::tinted_box,
    reveal_source_on_mouse_down,
    title_press::DrawnTitle,
};

/// In the style of the icons in `assets/icons`, which has neither.
const CLIPBOARD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" fill="none"><path stroke="#000" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.2" d="M6 3.2H4.6c-.6 0-1 .4-1 1v8.4c0 .6.4 1 1 1h6.8c.6 0 1-.4 1-1V4.200c0-.6-.4-1-1-1H10M6.6 2.200h2.8c.3 0 .6.3.6.6v.9c0 .3-.3.6-.6.6H6.600c-.3 0-.6-.3-.6-.6v-.9c0-.3.300-.6.6-.6ZM8 7.500h2.200M8 10.500h2.200M5.800 7.500h.005M5.800 10.500h.005"/></svg>"##;
const LIST: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" fill="none"><path stroke="#000" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.2" d="M5.500 4H13.500M5.500 8h8M5.500 12h8M2.500 4h.005M2.500 8h.005M2.500 12h.005"/></svg>"##;

pub(crate) struct Folding {
    pub(crate) is_possible: bool,
    pub(crate) is_folded: bool,
}

/// `left` is where the text of the page starts and `width` where it ends.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render(
    kind: CalloutKind,
    title: &CalloutTitle,
    body: Option<&CalloutBodyEditor>,
    folding: Folding,
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    left: Pixels,
    width: Pixels,
    block_cx: &mut BlockContext,
) -> AnyElement {
    let measures = Measures::new(block_cx.app);
    let color = color(kind, block_cx.app);
    let excerpt = editor.upgrade().and_then(|e| {
        e.read(block_cx.app)
            .addon::<crate::LivePreviewAddon>()?
            .excerpt
    });
    let top = !excerpt.is_some_and(|part| part.open_top);
    let bottom = !excerpt.is_some_and(|part| part.open_bottom);
    // Keep the ground at its page colour when only the words should fade.
    let ground = color.opacity(CALLOUT_FILL / excerpt.map_or(1., crate::Excerpt::opacity));
    let line_height = measures.text_size() * measures.tight_line_height();
    let icon_size = measures.callout_icon();
    let title_width = width - left - measures.callout_inset() * 2.;
    let title_element = title.render(
        color,
        true,
        title_width,
        &DrawnTitle::default(),
        editor,
        block_cx.window,
        block_cx.app,
    );
    let title_element = marked_title(title_element, editor, range, block_cx.app);
    let body = body.map(|body| {
        let inset = measures.callout_inset();
        let width = crate::column::body_width(width, &[left, inset, inset], block_cx.window);
        body.render(width, block_cx.window, block_cx.app)
    });

    let in_title_line = |child: AnyElement| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(line_height)
            .child(child)
    };
    let title_row = h_flex()
        .id(block_cx.block_id)
        .debug_selector({
            let title = title.source.clone();
            move || format!("mdlp-callout-title-{title}")
        })
        .items_start()
        .gap(measures.callout_icon_to_title())
        .line_height(line_height)
        .child(in_title_line(
            icon(kind)
                .flex_none()
                .size(icon_size)
                .text_color(color)
                .into_any_element(),
        ))
        .child(title_element)
        .when(folding.is_possible, |this| {
            let editor = editor.clone();
            let range = range.clone();
            let triangle = if folding.is_folded {
                IconName::ChevronRight
            } else {
                IconName::ChevronDown
            };
            this.child(in_title_line(
                svg()
                    .path(triangle.path())
                    .flex_none()
                    .size(icon_size * 0.75)
                    .text_color(color)
                    .into_any_element(),
            ))
            .cursor_pointer()
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default()
            })
            .on_click(move |_, _, cx| {
                toggle_callout(&editor, &range, folding.is_folded, cx);
            })
        });

    div()
        .pl(left)
        .w(width)
        .on_mouse_down(
            gpui::MouseButton::Left,
            reveal_source_on_mouse_down(editor.clone(), range.start),
        )
        .child(
            v_flex()
                .debug_selector({
                    let title = title.source.clone();
                    move || format!("mdlp-callout-{title}")
                })
                .px(measures.callout_inset())
                .when(top, |this| {
                    this.pt(measures.callout_edge())
                        .rounded_t(measures.callout_corner())
                })
                .when(bottom, |this| {
                    this.pb(measures.callout_edge())
                        .rounded_b(measures.callout_corner())
                })
                .when(!bottom && body.is_none(), |this| {
                    this.pb(measures.between_paragraphs())
                })
                .bg(ground)
                .relative()
                .children(tinted_box(
                    editor,
                    fill(kind, block_cx.app),
                    measures.callout_corner(),
                    block_cx.app,
                ))
                .when(top, |this| this.child(title_row))
                .children(body.map(|body| {
                    div()
                        .when(top, |this| this.pt(measures.between_paragraphs()))
                        .pb(measures.between_paragraphs())
                        .line_height(relative(measures.relative_line_height()))
                        .child(body)
                })),
        )
        .into_any_element()
}

/// The same ground behind a moving line as in the two halves of its box.
pub fn callout_fill(name: &str, cx: &App) -> Hsla {
    fill(CalloutKind::from_name(name), cx)
}

pub(crate) fn fill(kind: CalloutKind, cx: &App) -> Hsla {
    color(kind, cx).opacity(CALLOUT_FILL)
}

fn color(kind: CalloutKind, cx: &App) -> Hsla {
    let theme = cx.theme();
    let (colors, status) = (theme.colors(), theme.status());
    match kind {
        CalloutKind::Note | CalloutKind::Info | CalloutKind::Todo => colors.terminal_ansi_blue,
        CalloutKind::Abstract | CalloutKind::Tip => colors.terminal_ansi_cyan,
        CalloutKind::Success => status.success,
        CalloutKind::Question | CalloutKind::Warning => status.warning,
        CalloutKind::Failure | CalloutKind::Danger | CalloutKind::Bug => status.error,
        CalloutKind::Example => colors.terminal_ansi_magenta,
        CalloutKind::Quote => colors.text_muted,
    }
}

fn icon(kind: CalloutKind) -> Svg {
    let name = match kind {
        CalloutKind::Note => IconName::Pencil,
        CalloutKind::Info => IconName::Info,
        CalloutKind::Todo => IconName::TodoComplete,
        CalloutKind::Tip => IconName::Flame,
        CalloutKind::Success => IconName::Check,
        CalloutKind::Question => IconName::CircleHelp,
        CalloutKind::Warning => IconName::Warning,
        CalloutKind::Failure => IconName::Close,
        CalloutKind::Danger => IconName::BoltOutlined,
        CalloutKind::Bug => IconName::Debug,
        CalloutKind::Quote => IconName::Quote,
        CalloutKind::Abstract => return svg().data(CLIPBOARD),
        CalloutKind::Example => return svg().data(LIST),
    };
    svg().path(name.path())
}
