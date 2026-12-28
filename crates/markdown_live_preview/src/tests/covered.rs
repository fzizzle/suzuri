//! What a view tells the rest of the app of its covers.

use super::note_files::Vault;
use super::reading_behaviour::{active, frames, read};
use super::*;
use crate::{Cover, CoverOf, NoteCovers, NoteKey, covered, lay_cover};
use workspace::CloseActiveItem;

const NOTE: &str = "The kiln is hot.\n\nThe secret is a mango.\n\nThe end.\n";

fn lay(vault: &mut Vault, by: CoverOf) {
    active(vault).update_in(vault.cx, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let at = MultiBufferOffset(NOTE.find("The secret").expect("in the note"));
        let secret = vec![text.anchor_after(at)..text.anchor_before(text.len())];
        let cover = match by {
            CoverOf::Sheet => {
                return crate::sheet::lay_sheet(note, text.anchor_before(at), window, cx);
            }
            CoverOf::Exam => Cover::parts(secret, vec![]),
            CoverOf::Paper => Cover::parts(vec![], secret),
            CoverOf::GoodNight => Some(Cover::All),
        };
        lay_cover(note, by, cover, window, cx);
    });
    frames(vault);
}

/// How many views tell of a cover, and whether what quotes `note` leaves it out.
fn told(note: &NoteKey, cx: &App) -> (usize, bool) {
    (
        covered::covers_told(cx).count(),
        covered::is_covered(note, cx),
    )
}

#[gpui::test]
async fn a_view_that_is_closed_covers_nothing_any_more(cx: &mut TestAppContext) {
    for by in [
        CoverOf::Sheet,
        CoverOf::Exam,
        CoverOf::Paper,
        CoverOf::GoodNight,
    ] {
        for is_window in [false, true] {
            let mut vault = read(cx, &[("Note.md", NOTE)], "Note.md").await;
            // Something can hold on to the editor of a closed tab.
            let held = active(&mut vault);
            let note = held.read_with(vault.cx, |editor, cx| NoteKey::of(editor, cx));
            let covers_words = by != CoverOf::GoodNight;
            lay(&mut vault, by);
            assert_eq!(
                vault.cx.update(|_, cx| told(&note, cx)),
                (1, covers_words),
                "{by:?}"
            );
            if is_window {
                vault.cx.update(|window, _| window.remove_window());
            } else {
                let closed = vault
                    .workspace
                    .update_in(vault.cx, |workspace, window, cx| {
                        workspace.active_pane().update(cx, |pane, cx| {
                            pane.close_active_item(&CloseActiveItem::default(), window, cx)
                        })
                    });
                closed.await.expect("the note closes");
            }
            vault.cx.run_until_parked();
            let after = vault.cx.cx.update(|cx| told(&note, cx));
            assert_eq!(after, (0, false), "{by:?}, the window closes: {is_window}");
            vault.cx.cx.update(|cx| cx.remove_global::<NoteCovers>());
            drop(held);
        }
    }
}

#[test]
fn what_is_covered_is_covered_in_another_version_and_the_rest_shows() {
    let old = "The kiln\n\n## Answer\nis a mango\n\n## Next\nThe wheel\n";
    let answer = old.find("## Answer").expect("there")..old.find("## Next").expect("there");
    for (new, shown) in [
        // Written in above it, and below.
        (
            "The kiln\nis hot\n\n## Answer\nis a mango\n\n## Next\nThe wheel turns\n",
            "The kiln\nis hot\n\n## Next\nThe wheel turns\n",
        ),
        // Another answer in its place.
        (
            "The kiln\n\n## Answer\nis a papaya\nor a quince\n\n## Next\nThe wheel\n",
            "The kiln\n\n## Next\nThe wheel\n",
        ),
        // The answer stood somewhere else.
        (
            "is a mango\nThe kiln\n\n## Next\nThe wheel\n",
            "The kiln\n\n## Next\nThe wheel\n",
        ),
    ] {
        let mut seen = new.to_owned();
        for range in covered::carried(old, std::slice::from_ref(&answer), new)
            .iter()
            .rev()
        {
            seen.replace_range(range.clone(), "");
        }
        let words = |text: &str| {
            text.split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(words(&seen), words(shown), "{new}");
    }
}
