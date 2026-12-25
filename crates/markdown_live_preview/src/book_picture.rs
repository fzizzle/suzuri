//! A formula book may keep a formula as a picture. Which one that is.

use pulldown_cmark::{Event, Options, Parser, Tag};

/// The one picture that a piece of a note shows, as it is named there, where no formula is written
/// in it. With two it cannot be told which is meant.
pub fn only_picture(section: &str) -> Option<String> {
    let mut picture = None;
    for event in Parser::new_ext(section, Options::ENABLE_MATH | Options::ENABLE_WIKILINKS) {
        match event {
            Event::DisplayMath(_) => return None,
            Event::Start(Tag::Image { dest_url, .. }) if is_picture(&dest_url) => {
                if picture.replace(dest_url.to_string()).is_some() {
                    return None;
                }
            }
            _ => {}
        }
    }
    picture
}

fn is_picture(target: &str) -> bool {
    const KINDS: [&str; 7] = ["svg", "png", "jpg", "jpeg", "gif", "webp", "bmp"];
    !target.contains("://")
        && target
            .rsplit_once('.')
            .is_some_and(|(_, kind)| KINDS.contains(&kind.to_lowercase().as_str()))
}
