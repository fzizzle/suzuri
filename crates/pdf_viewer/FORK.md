# pdf_viewer

Read this when you change this crate or when a merge from Zed touches it. It describes; the code decides.

## PDF viewer

PDF viewer (adopted from zed#51040)

Files: `crates/pdf_viewer/`

## Sheets and figures in the light of the lamp

Sheets and figures in the light of the lamp: a drawing gets the ground and ink of the page and keeps its hues, a photo or scan is only dimmed. The pictures are made once for each side, away from the page, and no pixel is touched while the light moves. `test_an_image_with_other_pixels_is_shown_as_large` fails if `with_pixels` loses the scale, which shows SVG figures at double size; `test_image_is_painted_as_another_one` fails if a merge drops `paint_as` from the painting of `Img`, and `test_the_lamp_lights_every_picture_of_a_note` if a picture of a note no longer goes through it, `test_the_lamp_lights_the_pictures_of_the_stand` (suzuri_stand) if one on the stand does not

Files: `crates/pdf_viewer/src/lamp_pictures.rs`, `crates/pdf_viewer/src/pdf_viewer.rs` (the paper), `crates/markdown_live_preview/src/pdf_page.rs`, `crates/markdown_live_preview/src/markdown_live_preview.rs` (`paint_figure`, twice), `crates/gpui/src/assets.rs` (`with_pixels`), `crates/gpui/src/elements/img.rs` (`PaintImageAs`), `crates/markdown/src/markdown.rs` (`paint_images_as`)

## A PDF tab comes back when Suzuri starts again

A PDF tab comes back when Suzuri starts again, on its side of the split and at its page and zoom. `a_pdf_beside_a_note_comes_back_at_its_page` fails if a merge drops it

Files: `crates/pdf_viewer/src/restart.rs`
