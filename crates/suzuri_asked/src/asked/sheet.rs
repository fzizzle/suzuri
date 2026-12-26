//! An answer already on the page can be covered while the question is open.

use super::*;

impl NoteAsked {
    pub(super) fn follow_sheet(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let edge = suzuri_study::sheet_edge(editor, cx);
        if self.edge == edge {
            return;
        }
        self.edge = edge;
        self.going = None;
        // The reader can now ask again. Moving the sheet is never a request.
        if let Some(question) = &mut self.question
            && question.stage == Stage::UnderSheet
        {
            question.stage = Stage::Asking;
            question.asked = None;
            question.texts = Texts::default();
        }
        if let (Some(question), Some(from)) = (&mut self.question, edge)
            && let Some(reading) = &question.reading
            && match &question.stage {
                Stage::Answered(answer) => reading.under_sheet(&Reply::Says(answer.clone()), from),
                Stage::Elsewhere(range) => range.end > from,
                Stage::Agent(answer) => {
                    suzuri_study::SheetWords::new(&reading.text, from).hides(&answer.text)
                }
                _ => false,
            }
        {
            question.hold = Hold::Free;
            question.visit = None;
            question.dim = Tween::still(0., cx.background_executor().now());
            self.under_sheet(cx);
        }
        self.find_kept(cx);
    }

    pub(super) fn under_sheet(&mut self, cx: &mut Context<Self>) {
        self.show(
            Stage::UnderSheet,
            suzuri_study::UNDER_SHEET.into(),
            None,
            cx,
        );
    }
}
