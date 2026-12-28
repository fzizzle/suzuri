use super::beside::note_text;
use super::column::{bounds, draw, open};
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
