use super::beside::note_text;
use super::column::{bounds, draw, open, resize};
use super::*;
use gpui::{Modifiers, MouseButton, ScaledPixels, point, px};

#[gpui::test]
async fn test_unchecked_property_checkbox_is_visible_and_toggles(cx: &mut TestAppContext) {
    let background = "#1c1d28ff";
    let paper = gpui::Hsla::from(gpui::Rgba::try_from(background).expect("a colour"));
    let mut vault = open(cx, "---\ndraft: false\n---\n\nBody text.\n").await;
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.experimental_theme_overrides = Some(settings::ThemeStyleContent {
                    colors: settings::ThemeColorsContent {
                        border: Some("#00000000".to_string().into()),
                        border_variant: Some("#00000000".to_string().into()),
                        text_muted: Some("#b1b3b5ff".to_string().into()),
                        editor_background: Some(background.to_string().into()),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            });
        });
    });
    draw(&mut vault);

    let field = bounds(&mut vault, "mdlp-property-field-0");
    let (quads, scale) = vault
        .cx
        .update(|window, _| (window.painted_quads(), window.scale_factor()));
    let frame = quads
        .iter()
        .find(|quad| {
            let left = quad.bounds.origin.x.0 / scale;
            let top = quad.bounds.origin.y.0 / scale;
            let width = quad.bounds.size.width.0 / scale;
            let height = quad.bounds.size.height.0 / scale;
            quad.border_widths.top > ScaledPixels(0.)
                && left >= f32::from(field.left())
                && left + width <= f32::from(field.right())
                && top >= f32::from(field.top())
                && top + height <= f32::from(field.bottom())
                && (10.0..=24.0).contains(&width)
                && (10.0..=24.0).contains(&height)
        })
        .expect("the draft: false checkbox frame is painted");
    assert!(
        frame.border_color.a > 0.0,
        "draft: false checkbox frame is transparent: {:?}",
        frame.border_color
    );
    let contrast = super::frames_page::contrast(paper.blend(frame.border_color), paper);
    assert!(
        contrast >= 1.25,
        "draft: false checkbox frame contrast is too low: {contrast}"
    );

    let click_at = point(field.left() + px(18.), field.center().y);
    vault
        .cx
        .simulate_mouse_down(click_at, MouseButton::Left, Modifiers::none());
    vault
        .cx
        .simulate_mouse_up(click_at, MouseButton::Left, Modifiers::none());
    draw(&mut vault);
    assert!(
        note_text(&mut vault).contains("draft: true"),
        "clicking draft: false should write true: {:?}",
        note_text(&mut vault)
    );
}

#[gpui::test]
async fn test_property_card_fits_narrow_panes(cx: &mut TestAppContext) {
    let long_key = "very_long_property_name_that_must_wrap";
    let note =
        format!("---\ntitle: Sample\n{long_key}: some value\ndraft: false\n---\n\nBody text.\n");
    let mut vault = open(cx, &note).await;
    // The editor overrides rem_size via EditorElement::rem_size while rendering blocks.
    let rem_9 = vault.editor.update(vault.cx, |editor, cx| {
        let rem_size = match editor.style(cx).text.font_size {
            gpui::AbsoluteLength::Pixels(pixels) => {
                pixels * (1. + (1. - 14. / ui::BASE_REM_SIZE_IN_PX))
            }
            gpui::AbsoluteLength::Rems(rems) => rems.to_pixels(px(ui::BASE_REM_SIZE_IN_PX)),
        };
        f32::from(rem_size) * 9.
    });

    for pane_width in [900., 400., 240.] {
        resize(&mut vault, pane_width);
        let card_left = f32::from(bounds(&mut vault, "mdlp-add-property").left());
        let card_width = vault.editor.read_with(vault.cx, |editor, cx| {
            let editor_bounds = *editor.last_bounds().expect("the note is drawn");
            let col = editor.page_column(cx).expect("note stands in a column");
            f32::from(col.text_width(editor_bounds.size.width))
        });
        let card_right = card_left + card_width;

        for selector in [
            "mdlp-property-field-0",
            "mdlp-property-field-1",
            "mdlp-property-field-2",
        ] {
            let field = bounds(&mut vault, selector);
            let field_left = f32::from(field.left());
            let field_right = f32::from(field.right());
            let field_width = field_right - field_left;
            let key_width = field_left - card_left;

            assert!(
                field_left >= card_left && field_right <= card_right + 1.0,
                "at pane width {pane_width}, {selector} ({field_left}..{field_right}) lies outside card ({card_left}..{card_right})"
            );
            assert!(
                field_width >= card_width * 0.5 - 1.0,
                "at pane width {pane_width}, {selector} width {field_width} is less than half of card width {card_width}"
            );
            if pane_width == 900. {
                assert!(
                    (key_width - rem_9).abs() <= 1.0,
                    "at 900 px, {selector} key column width {key_width} changed from 9 rem ({rem_9})"
                );
            }
            if pane_width == 240. {
                assert!(
                    key_width <= card_width * 0.4 + 1.0,
                    "at 240 px, {selector} key column width {key_width} exceeds two fifths of card width {card_width}"
                );
            }
        }

        if pane_width == 240. {
            let note_editor = vault.editor.clone();
            vault.cx.update(|window, cx| {
                let id = note_editor.update(cx, |editor, cx| {
                    let addon = editor.addon_mut::<LivePreviewAddon>().expect("a note");
                    let id = addon
                        .applied_blocks
                        .iter()
                        .find(|b| matches!(b.kind, BlockRenderKind::Frontmatter))
                        .expect("frontmatter block")
                        .block_id;
                    addon.heights.forget();
                    let heights = [(id, 100.)].into_iter().collect();
                    editor.set_block_heights_ahead(heights, cx);
                    id
                });
                editor::page_counts::take();
                window.refresh();
                window.draw(cx).clear(cx);
                let counts = editor::page_counts::take()
                    .remove(&note_editor.entity_id())
                    .expect("drawn");
                assert_eq!(
                    counts.new_heights, 0,
                    "at 240 px, drawn height disagreed with height computed ahead: {counts:?}"
                );
                let ahead_height = note_editor.update(cx, |editor, cx| {
                    editor
                        .display_snapshot(cx)
                        .block_for_id(editor::display_map::BlockId::Custom(id))
                        .expect("frontmatter block")
                        .height()
                });
                assert!(
                    ahead_height < 100,
                    "at 240 px, heights did not replace the sentinel height"
                );
            });
        }
    }
}

#[gpui::test]
async fn find_and_go_to_line_in_properties_show_where_typing_goes(cx: &mut TestAppContext) {
    use super::{beside::type_text, reading_behaviour::put_cursor, reading_hits::go_to};

    let note = "---\ntitle: Sample Note\ncourse: Statics\n---\n\nBody text.\n";
    let mut vault = open(cx, note).await;
    bounds(&mut vault, "mdlp-property-field-1");

    go_to(&mut vault, "Statics");
    draw(&mut vault);
    let found = painted_text(vault.cx).contains("course: Statics");
    type_text(&mut vault, "x");
    assert_eq!(note_text(&mut vault), note.replace("Statics", "x"));
    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    assert_eq!(note_text(&mut vault), note);

    go_to(&mut vault, "Body");
    draw(&mut vault);
    bounds(&mut vault, "mdlp-property-field-1");
    put_cursor(&mut vault, 2);
    draw(&mut vault);
    let jumped = painted_text(vault.cx).contains("course: Statics");
    type_text(&mut vault, "new_");
    assert_eq!(note_text(&mut vault), note.replace("course", "new_course"));

    go_to(&mut vault, "Body");
    put_cursor(&mut vault, 1);
    vault
        .cx
        .dispatch_action(editor::actions::MoveToEndOfLine::default());
    vault.cx.dispatch_action(editor::actions::Newline);
    type_text(&mut vault, "status: draft");
    assert_eq!(
        note_text(&mut vault),
        note.replace("course", "status: draft\nnew_course"),
        "source visible after Find {found}, Go To Line {jumped}"
    );
    assert!(
        found && jumped,
        "source visible after Find {found}, Go To Line {jumped}"
    );
}

#[gpui::test]
async fn opening_and_closing_a_wrapped_property_keeps_the_first_draw_still(
    cx: &mut TestAppContext,
) {
    let source = format!(
        "---\ntitle: {}\n---\n\nBody text.\n",
        "long value ".repeat(80)
    );
    let mut vault = open(cx, &source).await;
    resize(&mut vault, 400.);
    let field = bounds(&mut vault, "mdlp-property-field-0");
    let click = point(field.left() + px(18.), field.top() + px(10.));
    let note = vault.editor.clone();
    editor::page_counts::take();
    vault
        .cx
        .simulate_mouse_down(click, MouseButton::Left, Modifiers::none());
    vault
        .cx
        .simulate_mouse_up(click, MouseButton::Left, Modifiers::none());
    vault.cx.update(|window, cx| {
        assert!(
            note.read(cx)
                .addon::<LivePreviewAddon>()
                .unwrap()
                .open_property()
                .is_some()
        );
        window.refresh();
        window.draw(cx).clear(cx);
        let counts = editor::page_counts::take()
            .remove(&note.entity_id())
            .expect("note drawn");
        assert_eq!(counts.new_heights, 0, "opening: {counts:?}");
    });
    editor::page_counts::take();
    vault.cx.dispatch_action(editor::actions::Cancel);
    vault.cx.update(|window, cx| {
        assert!(
            note.read(cx)
                .addon::<LivePreviewAddon>()
                .unwrap()
                .open_property()
                .is_none()
        );
        window.refresh();
        window.draw(cx).clear(cx);
        let counts = editor::page_counts::take()
            .remove(&note.entity_id())
            .expect("note drawn");
        assert_eq!(counts.new_heights, 0, "closing: {counts:?}");
    });
    assert_eq!(note_text(&mut vault), source);
}
