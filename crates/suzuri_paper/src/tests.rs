use std::{path::Path, sync::Arc};

use editor::Editor;
use fs::{FakeFs, Fs as _};
use gpui::{
    Entity, Modifiers, TestAppContext, UpdateGlobal as _, VisualTestContext, point, px, size,
};
use language::{Language, LanguageConfig};
use markdown_export::{Page, PageText, test_support::tool, typeset_page};
use markdown_live_preview::{
    formulas_on_page,
    reading::{ToggleReadingMode, is_reading},
};
use pretty_assertions::assert_eq;
use project::Project;
use settings::SettingsStore;
use typeset_preview::Downloader;
use util::{command::new_command, path};
use workspace::{MultiWorkspace, Workspace};

use crate::{
    CoverThisStep,
    blank::{Sheet, answers_in, sheet},
    cover::{self, COVER, FORMULA_COVER, LINE},
    page,
    print::cover_kept,
    steps::exercise_at,
    storage::SheetsDb,
};

const SHELF: &str = include_str!("../examples/shelf/Shelf.md");
const SHELF_ANSWERS: &str = include_str!("../examples/shelf/Shelf.study");
const BEAM: &str = include_str!("../examples/shelf/beam.svg");

/// Every working says "namely" and the number of its step, and nothing else does.
const ROD: &str = "\
# A copper rod

It is $2\\,\\text{m}$ long. How warm is its middle?

| Property | Value |
| --- | --- |
| Conductivity | 390 |

**Step 1, balance a slice.** It is namely-1 the flow in, less the flow out.

$$q = 14x + 91$$

**Step 2, let it shrink.** With $q = 14x + 91$ divide by the length:

It is namely-2 a derivative.

### Step 3: the ends

- The left one is namely-3 cold.
- So is the right one, namely-3 too.

**Step 4, the middle.** It is namely-4 warm.
";

const THREE: &str = "\
---
title: Lenses
---
# Lenses

## Exercise 1

Where is the image?

> [!success]- Solution
> It is namely-1 behind the lens.

## Exercise 2

How large is it?

> [!note]- Working
> #### Step 1: the ratio
> It is namely-2 a third.
>
> #### Step 2: the size
> It is namely-3 small.

## Exercise 3

Is it upright?
";

fn sheet_of(text: &str, at: &str, is_covered: &[bool], second_file: &str) -> Sheet {
    let exercise = exercise_at(text, text.find(at).expect("a place in the note"));
    assert_eq!(exercise.steps.len(), is_covered.len());
    let (answers, is_read) = answers_in(second_file).expect("a second file");
    let mut sheet = sheet(text, &exercise, is_covered, &answers);
    sheet.may_show_a_result |= !is_read;
    sheet
}

/// The numbers of lines that are left for the pen, for each covered step.
fn lines_for_pen(sheet: &Sheet) -> Vec<usize> {
    let calls = sheet.markdown.split("#rules((").skip(1);
    calls
        .filter_map(|call| call.split_once(",))"))
        .map(|(rows, _)| {
            rows.split(',')
                .filter_map(|row| row.trim().parse::<usize>().ok())
                .sum()
        })
        .collect()
}

#[test]
fn test_only_the_working_of_covered_steps_is_empty() {
    for covered in 0..16_u32 {
        let is_covered: Vec<bool> = (0..4).map(|step| covered & (1 << step) != 0).collect();
        let sheet = sheet_of(ROD, "How warm", &is_covered, "{}");
        for (step, is_covered) in is_covered.iter().enumerate() {
            let namely = format!("namely-{}", step + 1);
            assert_eq!(sheet.markdown.contains(&namely), !is_covered, "{covered}");
            let name = format!("Step {}", step + 1);
            assert_eq!(sheet.markdown.matches(&name).count(), 1);
        }
        // The next step says again what the first one found.
        let is_told = sheet.markdown.contains("14x");
        assert_eq!(is_told, covered & 1 == 0);
        assert_eq!(lines_for_pen(&sheet).len(), covered.count_ones() as usize);
        assert!(sheet.markdown.contains("| Conductivity | 390 |"));
        assert!(sheet.markdown.contains("divide by the length:"));
        assert!(!sheet.may_show_a_result);
    }
}

#[test]
fn test_a_sheet_is_of_the_exercise_that_is_read() {
    let first = sheet_of(THREE, "Where is", &[true], "{}").markdown;
    assert!(first.contains("Where is the image?") && !first.contains("Exercise 2"));
    assert!(!first.contains("namely"), "{first}");
    let second = sheet_of(THREE, "How large", &[true, false], "{}").markdown;
    assert!(!second.contains("Exercise 1") && !second.contains("Exercise 3"));
    assert!(!second.contains("namely-2") && second.contains("namely-3"));
    assert!(second.contains("#### Step 1: the ratio"));
    let of = exercise_at(THREE, THREE.find("Is it").expect("the third exercise"));
    assert_eq!(of.note_title.as_deref(), Some("Lenses"));
    assert!(of.steps.is_empty());
}

#[test]
fn test_answers_further_down_are_empty_as_the_second_file_says() {
    let all = [true; 6];
    let told = sheet_of(SHELF, "Bending", &all, SHELF_ANSWERS);
    assert!(!told.may_show_a_result);
    for result in ["3.0", "\\frac{5F}{16}", "\\frac{3FL}{16}", "40.5", "48EI"] {
        assert!(!told.markdown.contains(result), "{result}");
    }
    for given in ["\\tag{1}", "F = 180", "Thickness", "](beam.svg)", "Given"] {
        assert!(told.markdown.contains(given), "{given}");
    }
    // Step 6 stays, and says what step 5 found.
    let but_last = [true, true, true, true, true, false];
    let told = sheet_of(SHELF, "Bending", &but_last, SHELF_ANSWERS);
    assert!(!told.markdown.contains("3.0") && told.markdown.contains("Pine carries"));
    // It is kept with the step it belongs to.
    let but_two = [true, true, true, true, false, false];
    let told = sheet_of(SHELF, "Bending", &but_two, SHELF_ANSWERS);
    assert!(told.markdown.contains("with 3.0 MPa it holds"));
    let wrong = r#"{"answers": [{"text": "the lamp hums loudly", "step": "Step 5"}]}"#;
    assert!(sheet_of(SHELF, "Bending", &all, wrong).may_show_a_result);
    // One that cannot be read harms no other, but what it hides can still show.
    let with_bad_one = SHELF_ANSWERS.replacen('[', r#"[{"step": "Step 5"}, "#, 1);
    let told = sheet_of(SHELF, "Bending", &all, &with_bad_one);
    assert!(!told.markdown.contains("3.0") && told.may_show_a_result);
}

#[test]
fn test_a_box_around_a_part_of_a_row_hides_nothing_else() {
    let note = |row: &str| {
        format!(
            "# A spring\n\n**Step 1, pull.** So it is:\n\n$${row}$$\n\n\
             **Step 2, on.** With $\\frac{{F}}{{17k}}$ and $\\frac{{k}}{{23c}}$ go on:\n\nDone.\n"
        )
    };
    for row in [
        r"\boxed{u = \frac{F}{17k}}, \qquad \alpha = \frac{k}{23c}",
        r"\alpha = \frac{k}{23c}, \qquad \boxed{u = \frac{F}{17k}}.",
        r"\boxed{u = \frac{F}{17k}} \qquad \boxed{\alpha = \frac{k}{23c}}",
    ] {
        let sheet = sheet_of(&note(row), "A spring", &[true, false], "{}").markdown;
        assert!(!sheet.contains("17k") && !sheet.contains("23c"), "{sheet}");
        assert!(sheet.contains("go on"), "{sheet}");
    }
}

#[test]
fn test_there_are_lines_enough_for_each_working() {
    let sheet = sheet_of(SHELF, "Bending", &[true; 6], "{}");
    let lines = lines_for_pen(&sheet);
    // Of the source, where a formula in rows is written in at least as many.
    let least = [3, 4, 3, 4, 3, 3];
    assert_eq!(lines.len(), least.len());
    for (lines, least) in lines.iter().zip(least) {
        assert!((least..least * 3).contains(lines), "{lines} for {least}");
    }
    let long = format!(
        "# A proof\n\nShow it.\n\n**Step 1, all of it.** {}\n",
        "It follows from what was said before, as it does each time.\n\n".repeat(50)
    );
    let sheet = sheet_of(&long, "Show", &[true], "{}");
    assert!(lines_for_pen(&sheet).iter().sum::<usize>() >= 50);
}

// --- The PDF ---

#[test]
fn test_the_numbers_of_rows_have_room_on_the_sheet() {
    let width_of = |formula: &str| {
        let (markdown, _) = page::typeset(&format!("Text\n\n$${formula}$$\n"));
        let width = markdown.split(", ").nth(1).expect("the width is said");
        width.parse::<f32>().expect("a number")
    };
    let plain = width_of(r"\begin{aligned} a &= b \\ &= c \end{aligned}");
    let numbered = width_of(r"\begin{aligned} a &= b \tag{1} \\ &= c \tag{2} \end{aligned}");
    assert!(numbered > plain + 2., "{numbered} for {plain}");
}

#[test]
fn test_a_single_number_stands_at_the_edge_and_not_in_the_drawing() {
    let (tagged, tagged_files) = page::typeset("Text\n\n$$a = b \\tag{1}$$\n");
    let (plain, plain_files) = page::typeset("Text\n\n$$a = b$$\n");
    assert_eq!(tagged_files.len(), 1, "{tagged}");
    let drawing = tagged_files.first().expect("a drawing");
    assert!(!drawing.content.is_empty(), "{tagged}");
    assert!(
        tagged.contains(&format!("#shown(\"{}\", ", drawing.name)),
        "{tagged}"
    );
    assert!(tagged.contains(r#", "1")"#), "{tagged}");
    assert_eq!(tagged.replacen(r#", "1")"#, ")", 1), plain);
    assert_eq!(tagged_files, plain_files);
}

#[gpui::test]
async fn test_nothing_of_a_covered_step_is_in_the_pdf(cx: &mut TestAppContext) {
    let (Some(_), Some(_), Some(pdftotext)) = (tool("pandoc"), tool("typst"), tool("pdftotext"))
    else {
        return;
    };
    cx.executor().allow_parking();
    cx.update(|cx| {
        let settings = SettingsStore::test(cx);
        cx.set_global(settings);
    });
    let folder = tempfile::tempdir().expect("a folder");
    std::fs::write(folder.path().join("beam.svg"), BEAM).expect("a figure");
    let project = Project::test(FakeFs::new(cx.executor()), [], cx).await;
    // Enough to go over several pages.
    let mut long = ROD.replace("How warm", "![](beam.svg)\n\nHow warm");
    for step in 5..20 {
        long.push_str(&format!(
            "\n**Step {step}, and so on.** It is namely-{step} so.\n\n$$x_{step} = {step}1.5$$\n"
        ));
    }
    let mut is_covered = vec![true; 19];
    is_covered[3] = false;
    let mut sheet = sheet_of(&long, "How warm", &is_covered, "{}");
    sheet
        .markdown
        .push_str("\nThe end.\n\n$$a = b \\tag{1}$$\n");
    let mut text = cx.update(|cx| PageText::new(&sheet.markdown, folder.path(), &project, cx));
    let (markdown, files) = page::typeset(&text.markdown);
    text.markdown = markdown;
    let output = folder.path().join("sheet.pdf");
    let http = cx.update(|cx| Downloader::new(cx));
    let page = Page {
        text,
        opening: page::page("A \"copper\" rod", None),
        files,
        directory: folder.path().to_path_buf(),
        output: output.clone(),
    };
    typeset_page(page, http).await.expect("a sheet");

    let read = new_command(&pdftotext)
        .arg("-layout")
        .arg(&output)
        .arg("-")
        .output()
        .await
        .expect("its text");
    let told = String::from_utf8_lossy(&read.stdout).into_owned();
    assert_eq!(told.matches("namely").count(), 1, "{told}");
    assert!(told.contains("namely-4"));
    let pages: Vec<&str> = told.trim_end_matches('\u{c}').split('\u{c}').collect();
    assert!(pages.len() > 2, "{}", pages.len());
    assert!(pages[0].contains("Property") && pages[0].contains("390"));
    for step in 1..20 {
        let name = format!("Step {step}");
        assert!(told.contains(&name), "{name}");
    }
    for (index, page) in pages.iter().enumerate() {
        assert!(page.contains(&format!("{} / {}", index + 1, pages.len())));
        assert!(page.contains("A \"copper\" rod"));
    }

    let boxes = new_command(pdftotext)
        .arg("-bbox")
        .arg(&output)
        .arg("-")
        .output()
        .await
        .expect("the positions of the words");
    let boxes = String::from_utf8_lossy(&boxes.stdout);
    let mut numbers = boxes.lines().filter(|line| line.contains(">(1)</word>"));
    let number = numbers.next().expect("the printed equation number");
    assert_eq!(numbers.next(), None);
    let right = number
        .split_once("xMax=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .and_then(|(value, _)| value.parse::<f32>().ok())
        .expect("the right edge in points");
    // A4 is 210 mm wide, with a 20 mm right margin on the sheet.
    let right_mm = right * 25.4 / 72.;
    assert!((188.0..=192.0).contains(&right_mm), "{number}");
}

// --- The page on the screen ---

struct Desk {
    note: Entity<Editor>,
}

/// A diagram of two settings, each with its drawing.
fn moving_page() -> String {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 200 100'>\
               <rect width='200' height='100' fill='#fafafa'/></svg>";
    // No `<` that could end the script.
    let svg = svg.replace('<', "\\u003c");
    format!(
        "<!DOCTYPE html><html><head><title>A diagram</title></head><body>\
         <script id=\"frames\" type=\"application/json\">\
         {{\"label\":\"a\",\"values\":[0,1],\"start\":0,\"unit\":\"\",\
         \"svgs\":[\"{svg}\",\"{svg}\"]}}</script></body></html>"
    )
}

impl Desk {
    async fn read<'a>(text: &str, cx: &'a mut TestAppContext) -> (Self, &'a mut VisualTestContext) {
        Self::read_with(text, None, cx).await
    }

    async fn read_with<'a>(
        text: &str,
        second_file: Option<&str>,
        cx: &'a mut TestAppContext,
    ) -> (Self, &'a mut VisualTestContext) {
        let folder = Path::new(path!("/notes"));
        Self::read_in(folder, &[], text, second_file, cx).await
    }

    /// Reads a note in `folder`, with `beside` in it too. Pictures and pages are looked for on
    /// the disk, so a test that shows one has them there as well.
    async fn read_in<'a>(
        folder: &Path,
        beside: &[(&str, &str)],
        text: &str,
        second_file: Option<&str>,
        cx: &'a mut TestAppContext,
    ) -> (Self, &'a mut VisualTestContext) {
        cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            markdown_live_preview::init(cx);
            suzuri_clock::init(cx);
            command_palette_hooks::init(cx);
            suzuri_stand::init(cx);
            suzuri_study::init(cx);
            crate::init(cx);
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(
                settings::DEFAULT_KEYMAP_PATH,
                cx,
            );
            cx.bind_keys(keys.expect("the shipped keys are read"));
        });
        let file_system = FakeFs::new(cx.executor());
        file_system.create_dir(folder).await.expect("a folder");
        for (name, content) in beside {
            let content = content.as_bytes().to_vec();
            file_system.insert_file(folder.join(name), content).await;
        }
        let file = folder.join("note.md");
        file_system
            .insert_file(&file, text.as_bytes().to_vec())
            .await;
        if let Some(second_file) = second_file {
            let path = file.with_extension("study");
            file_system.insert_file(path, second_file.into()).await;
        }
        let project = Project::test(file_system, [folder], cx).await;
        project.read_with(cx, |project, _| {
            let formulas = LanguageConfig {
                name: "Markdown-Inline".into(),
                hidden: true,
                ..LanguageConfig::default()
            };
            let grammar = tree_sitter_md::INLINE_LANGUAGE.into();
            let languages = project.languages();
            languages.add(language::markdown_lang());
            languages.add(Arc::new(Language::new(formulas, Some(grammar))));
        });
        let (root, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        cx.simulate_resize(size(px(1000.), px(900.)));
        let workspace: Entity<Workspace> = root.read_with(cx, |root, _| root.workspace().clone());
        let item = workspace
            .update_in(cx, |workspace, window, cx| {
                let options = workspace::OpenOptions::default();
                workspace.open_abs_path(file.to_path_buf(), options, window, cx)
            })
            .await
            .expect("the note opens");
        draw(cx);
        let note = item.downcast::<Editor>().expect("in an editor");
        cx.dispatch_action(ToggleReadingMode);
        for _ in 0..6 {
            draw(cx);
        }
        assert!(note.read_with(cx, |note, _| is_reading(note)));
        (Self { note }, cx)
    }

    /// Which steps of the exercise are covered.
    fn covered(&self, cx: &mut VisualTestContext) -> Vec<bool> {
        self.note.update_in(cx, |note, window, cx| {
            let (_, is_covered) = cover::exercise(note, window, cx);
            is_covered
        })
    }

    /// Covers steps, as a sheet that is ready does.
    fn lay(&self, is_covered: &[bool], cx: &mut VisualTestContext) {
        self.note.update_in(cx, |note, window, cx| {
            let (exercise, _) = cover::exercise(note, window, cx);
            cover::lay(note, &exercise, is_covered, true, window, cx);
        });
        draw(cx);
    }

    /// Which steps the next sheet leaves empty for what went wrong on earlier ones.
    fn kept(&self, cx: &mut VisualTestContext) -> Vec<bool> {
        self.note.update_in(cx, |note, window, cx| {
            let database = SheetsDb::try_global(cx).expect("a database");
            let path = cover::path(note, cx).expect("a file");
            let kept = database.asked_again(path).expect("what is kept");
            let (exercise, is_covered) = cover::exercise(note, window, cx);
            let mut is_covered = vec![false; is_covered.len()];
            cover_kept(&note.text(cx), &exercise, &mut is_covered, &kept);
            is_covered
        })
    }

    /// Where the line at `offset` stands in the window.
    fn top_of(&self, offset: usize, cx: &mut VisualTestContext) -> gpui::Pixels {
        self.note.update_in(cx, |note, window, cx| {
            let map = note.display_snapshot(cx);
            let line = map
                .buffer_snapshot()
                .anchor_before(multi_buffer::MultiBufferOffset(offset));
            let y = note.window_y_of_text(line, &map, window, cx);
            y.expect("the page is drawn").start
        })
    }

    fn page(&self, cx: &mut VisualTestContext) -> String {
        self.note.update(cx, |note, cx| note.display_text(cx))
    }
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.simulate_next_frame(cx);
    });
    cx.run_until_parked();
}

fn tap(key: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    draw(cx);
}

#[gpui::test]
async fn test_steps_are_uncovered_one_at_a_time(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::read(ROD, cx).await;
    let before = desk.page(cx);
    let place = desk.note.update(cx, |note, cx| note.scroll_position(cx));
    cx.dispatch_action(CoverThisStep);
    draw(cx);
    assert!(cx.debug_bounds(COVER).is_some() && cx.debug_bounds(LINE).is_none());
    assert_eq!(desk.covered(cx), [true, false, false, false]);
    cx.dispatch_action(CoverThisStep);
    draw(cx);
    assert_eq!(desk.covered(cx), [true, true, false, false]);
    tap("escape", cx);
    assert!(cx.debug_bounds(COVER).is_none());
    assert_eq!(desk.covered(cx), [false; 4]);

    desk.lay(&[true; 4], cx);
    assert!(cx.debug_bounds(LINE).is_some());
    tap("space", cx);
    assert_eq!(desk.covered(cx), [false, true, true, true]);
    tap("space", cx);
    assert_eq!(desk.covered(cx), [false, false, true, true]);
    // The second one went wrong. Space goes past it.
    tap("tab", cx);
    assert_eq!(desk.covered(cx), [false, true, true, true]);
    assert_eq!(desk.kept(cx), [false, true, false, false]);
    tap("space", cx);
    assert_eq!(desk.covered(cx), [false, true, false, true]);
    tap("tab", cx);
    assert_eq!(desk.kept(cx), [false, true, true, false]);
    tap("tab", cx);
    assert_eq!(desk.kept(cx), [false, true, false, false]);
    tap("space", cx);
    assert_eq!(desk.covered(cx), [false, true, false, false]);
    tap("space", cx);
    tap("space", cx);
    // The page is as it was, and what went wrong comes with the next sheet.
    assert!(cx.debug_bounds(COVER).is_none() && cx.debug_bounds(LINE).is_none());
    assert_eq!(desk.page(cx), before);
    assert_eq!(
        desk.note.update(cx, |note, cx| note.scroll_position(cx)),
        place
    );
    let kept = desk.kept(cx);
    assert_eq!(kept, [false, true, false, false]);
    let sheet = sheet_of(ROD, "How warm", &kept, "{}").markdown;
    assert!(!sheet.contains("namely-2") && sheet.contains("namely-1"));
    // It went well this time.
    desk.lay(&kept, cx);
    tap("space", cx);
    assert_eq!(desk.kept(cx), [false; 4]);
    desk.note.read_with(cx, |note, cx| {
        assert_eq!(note.text(cx), ROD);
        assert!(!note.buffer().read(cx).is_dirty(cx));
    });
}

#[gpui::test]
async fn test_a_click_uncovers_and_writing_takes_the_covers_away(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::read(ROD, cx).await;
    desk.lay(&[true, false, false, false], cx);
    let cover = cx.debug_bounds(COVER).expect("a cover");
    let inside = point(cover.center().x, cover.bottom() - px(4.));
    cx.simulate_click(inside, Modifiers::default());
    draw(cx);
    assert_eq!(desk.covered(cx), [false; 4]);
    desk.lay(&[true; 4], cx);
    cx.dispatch_action(ToggleReadingMode);
    for _ in 0..4 {
        draw(cx);
    }
    assert!(cx.debug_bounds(COVER).is_none());
    assert_eq!(desk.covered(cx), [false; 4]);
    // Space writes again.
    tap("space", cx);
    let is_written = desk.note.read_with(cx, |note, cx| note.text(cx) != ROD);
    assert!(is_written);
}

#[gpui::test]
async fn test_steps_in_a_callout_are_taken_off_the_page(cx: &mut TestAppContext) {
    let text = THREE
        .replace("]-", "]")
        .replace("## Exercise 1", "## Part 1");
    let text = text.replace("## Exercise 3", "## Part 3");
    let (desk, cx) = Desk::read(&text, cx).await;
    let steps = desk.covered(cx).len();
    assert_eq!(steps, 2);
    let before = desk.page(cx);
    desk.lay(&[true, true], cx);
    assert!(desk.page(cx) != before);
    tap("space", cx);
    tap("space", cx);
    assert_eq!(desk.covered(cx), [false, false]);
    assert_eq!(desk.page(cx), before);
}

/// What is covered in it would be covered in the next window with the same note as well.
fn close_window(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
}

#[gpui::test]
async fn test_a_cover_lies_over_all_of_the_working(cx: &mut TestAppContext) {
    // Its second step is a formula of two rows, and its last lines are a formula too.
    let text = SHELF.split("**Step 6").next().expect("five steps");
    for text in [text, text.trim_end()] {
        let (desk, cx) = Desk::read(text, cx).await;
        cx.simulate_resize(size(px(1000.), px(1800.)));
        draw(cx);
        draw(cx);
        let named_at: Vec<usize> = (1..=5)
            .filter_map(|step| text.find(&format!("**Step {step}")))
            .collect();
        for step in 0..5 {
            let mut is_covered = vec![false; 5];
            is_covered[step] = true;
            desk.lay(&is_covered, cx);
            let cover = cx.debug_bounds(COVER).expect("a cover");
            let name = desk.top_of(named_at[step], cx);
            assert!(cover.top() > name, "the name of a step stays");
            let Some(next) = named_at.get(step + 1) else {
                // As high as the formula in it, and not only as its first row.
                assert!(cover.size.height > px(50.), "{:?}", cover.size);
                continue;
            };
            let next = desk.top_of(*next, cx);
            assert!(cover.bottom() <= next + px(6.));
            assert!(
                next - cover.bottom() < px(30.),
                "{:?}",
                next - cover.bottom()
            );
        }
        close_window(cx);
    }
}

#[gpui::test]
async fn test_a_covered_step_keeps_its_room_whatever_it_ends_with(cx: &mut TestAppContext) {
    let endings = [
        (
            "a callout",
            "> [!tip] To keep\n> A thing to keep in mind.\n> And another.",
        ),
        (
            "a callout that is folded",
            "> [!tip]- To keep\n> A thing to keep in mind.",
        ),
        ("a quote", "> A thing that was said.\n> And another."),
        ("a table", "| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |"),
        ("a picture", "![](beam.svg)"),
        ("an embedded picture", "![[beam.svg]]"),
        ("a diagram that moves", "![[moves.html]]"),
        ("a list", "- one\n- two\n- three"),
        ("code", "```\nlet a = 1;\nlet b = 2;\n```"),
        ("a formula", "$$\n\\frac{a}{b}\n$$"),
    ];
    let directory = tempfile::tempdir().expect("a folder");
    let folder = std::fs::canonicalize(directory.path()).expect("its path");
    let page = moving_page();
    let beside = [("beam.svg", BEAM), ("moves.html", page.as_str())];
    for (name, content) in beside {
        std::fs::write(folder.join(name), content).expect("a file");
    }
    let mut wrong = Vec::new();
    for (kind, ending) in endings {
        for has_next in [true, false] {
            let mut text = format!(
                "# A rod\n\nHow warm is it?\n\n## Step 1: the flow\n\nIt is so.\n\n{ending}\n"
            );
            if has_next {
                text.push_str("\n## Step 2: the ends\n\nThey are cold.\n");
            }
            std::fs::write(folder.join("note.md"), &text).expect("the note");
            let (desk, cx) = Desk::read_in(&folder, &beside, &text, None, cx).await;
            cx.simulate_resize(size(px(1000.), px(1800.)));
            for _ in 0..6 {
                draw(cx);
            }
            let below = text.find("## Step 2").unwrap_or(text.len());
            // The line under what the step ends with.
            let after = text.find(ending).expect("the ending") + ending.len() + 1;
            let after_top = desk.top_of(after, cx);
            if kind == "a diagram that moves" {
                assert!(cx.debug_bounds("mdlp-page-moves").is_some(), "it is drawn");
            }
            let below_top = desk.top_of(below, cx);
            let steps = if has_next { 2 } else { 1 };
            let mut is_covered = vec![false; steps];
            is_covered[0] = true;
            desk.lay(&is_covered, cx);
            for _ in 0..3 {
                draw(cx);
            }
            if has_next {
                let moved = desk.top_of(below, cx) - below_top;
                if moved.abs() > px(1.) {
                    wrong.push(format!("{kind}: the next step moved by {moved:?}"));
                }
            }
            match cx.debug_bounds(COVER) {
                None => wrong.push(format!("{kind}: no cover")),
                Some(cover) => {
                    if cover.bottom() < after_top || cover.bottom() > below_top + px(6.) {
                        wrong.push(format!(
                            "{kind}, next step {has_next}: a cover to {:?}, the block to {after_top:?}",
                            cover.bottom()
                        ));
                    }
                }
            }
            close_window(cx);
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// Where a note names no steps, the answer to a question is one.
#[test]
fn test_only_what_stands_in_a_callout_is_in_a_quote() {
    let callout = "> [!tip] To keep\n> A thing to keep in mind.\n";
    for text in [
        format!("## Step 1: the flow\n\nIt is so.\n\n{callout}"),
        format!("## Question 1\n\nWhy?\n\n## Solution\n\nIt is so.\n\n{callout}"),
    ] {
        let exercise = exercise_at(&text, 0);
        let is_in_quote: Vec<bool> = exercise.steps.iter().map(|step| step.is_in_quote).collect();
        assert_eq!(is_in_quote, [false], "{text}");
    }
    let text = "## Question 1\n\nWhy?\n\n> [!success]- Solution\n> It is so.\n";
    let exercise = exercise_at(text, 0);
    assert!(exercise.steps.iter().all(|step| step.is_in_quote));
    assert_eq!(exercise.steps.len(), 1);
}

/// How far a colour stands from the page it is on: 1 is not at all.
fn contrast(color: gpui::Hsla, page: gpui::Hsla) -> f32 {
    let light = |color: gpui::Hsla| {
        let channel = |value: f32| {
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        let color = color.to_rgb();
        0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b) + 0.05
    };
    let (color, page) = (light(color), light(page));
    color.max(page) / color.min(page)
}

#[gpui::test]
async fn test_the_rules_of_a_cover_are_quiet_and_seen(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::read(ROD, cx).await;
    // The first step alone, which has room for a few rules.
    desk.lay(&[true, false, false, false], cx);
    // The pages of the themes that come with the app, and of two from elsewhere, which give their
    // borders the colour of the page.
    for (page, words, border) in [
        ("#121314", "#bbbebf", "#333536"),
        ("#ffffff", "#202020", "#e5e5e5"),
        ("#1c1d28", "#cdd6f4", "#1c1d28"),
        ("#eeeff8", "#4c4f69", "#eeeff8"),
    ] {
        cx.update(|_, cx| {
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.theme.experimental_theme_overrides =
                        Some(settings::ThemeStyleContent {
                            colors: settings::ThemeColorsContent {
                                editor_background: Some(page.to_string().into()),
                                editor_foreground: Some(words.to_string().into()),
                                border: Some(border.to_string().into()),
                                ..Default::default()
                            },
                            ..Default::default()
                        });
                });
            });
        });
        draw(cx);
        draw(cx);
        let cover = cx.debug_bounds(COVER).expect("a cover");
        let (quads, scale) = cx.update(|window, _| (window.painted_quads(), window.scale_factor()));
        let cover = cover.scale(scale);
        let rules: Vec<f32> = quads
            .iter()
            .filter(|quad| {
                (quad.bounds.size.height.0 - scale).abs() < 0.5
                    && quad.bounds.size.width.0 > cover.size.width.0 / 2.
                    && quad.bounds.top() >= cover.top()
                    && quad.bounds.bottom() <= cover.bottom()
            })
            .filter_map(|quad| quad.background.as_solid())
            .map(|color| {
                let page = gpui::Rgba::try_from(page).expect("the page has a colour");
                let page = gpui::Hsla::from(page);
                contrast(page.blend(color), page)
            })
            .collect();
        eprintln!("rules on {page}: {:?}", rules.first());
        assert!(!rules.is_empty(), "{page}: no rules");
        for seen in rules {
            assert!((1.35..2.).contains(&seen), "{page}: {seen}");
        }
    }
}

#[gpui::test]
async fn test_while_covers_lie_the_note_is_partly_kept_from_view(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::read(ROD, cx).await;
    let is_kept = |cx: &mut VisualTestContext| {
        desk.note.read_with(cx, |note, _| {
            markdown_live_preview::is_partly_off_page(note)
        })
    };
    let has_sheet = |cx: &mut VisualTestContext| {
        desk.note.update(cx, |note, cx| {
            markdown_live_preview::covered_from(note, cx).is_some()
        })
    };
    // The stand moves as it opens and closes.
    let wait = |cx: &mut VisualTestContext| {
        for _ in 0..50 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(20));
            draw(cx);
        }
    };
    let open_stand = |cx: &mut VisualTestContext| {
        cx.dispatch_action(suzuri_stand::TheStand);
        wait(cx);
    };
    assert!(!is_kept(cx), "nothing is covered yet");
    open_stand(cx);
    assert!(cx.debug_bounds("stand").is_some());

    // A sheet of one's own goes, and so does a stand, which reads the whole note.
    cx.dispatch_action(CoverThisStep);
    draw(cx);
    assert!(is_kept(cx));
    wait(cx);
    assert!(cx.debug_bounds("stand").is_none());
    open_stand(cx);
    assert!(cx.debug_bounds("stand").is_none(), "it does not open");
    cx.dispatch_action(markdown_live_preview::ToggleSheet);
    draw(cx);
    assert!(!has_sheet(cx), "no sheet is laid by hand");

    // With every step uncovered nothing is in the way any more.
    tap("space", cx);
    assert_eq!(desk.covered(cx), [false; 4]);
    assert!(!is_kept(cx));
    open_stand(cx);
    assert!(cx.debug_bounds("stand").is_some());
    tap("escape", cx);
}

#[gpui::test]
async fn test_covers_lift_a_sheet_of_ones_own(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::read(ROD, cx).await;
    let has_sheet = |cx: &mut VisualTestContext| {
        desk.note.update(cx, |note, cx| {
            markdown_live_preview::covered_from(note, cx).is_some()
        })
    };
    let sheet_from = |cx: &mut VisualTestContext| {
        desk.note
            .update(cx, |note, cx| markdown_live_preview::covered_from(note, cx))
    };
    cx.dispatch_action(markdown_live_preview::ToggleSheet);
    draw(cx);
    assert!(has_sheet(cx));
    let laid = sheet_from(cx);
    desk.lay(&[true; 4], cx);
    assert!(!has_sheet(cx), "Space is for the covers");
    tap("space", cx);
    assert_eq!(desk.covered(cx), [false, true, true, true]);

    // When the covers go, the reader's sheet lies where it was.
    tap("escape", cx);
    assert_eq!(desk.covered(cx), [false; 4]);
    assert_eq!(sheet_from(cx), laid);
}

/// A working with a formula of several rows, which study has a look at.
const DERIVATION: &str = "\
# A plate

**Step 1, take it across.** It follows.

$$
\\begin{aligned}
u + a &= b \\\\
u &= b - a \\\\
u c &= (b - a) c
\\end{aligned}
$$

Take $a$ across. Then multiply by $c$.
";

const DERIVATION_STUDY: &str = r#"{"study": 1, "rows": [
    {"row": "\\begin{aligned} @1{u} + @2{a} &= @3{b}"},
    {"row": "@1{u} &= @3{b} - @2{a}", "why": "Take $a$ across.", "under": 2},
    {"row": "@1{u} @4{c} &= (@3{b} - @2{a}) @4{c} \\end{aligned}", "why": "Then multiply by $c$.", "under": 3}
]}"#;

/// A look that was kept open lies over what is about to be covered, and has Space and Tab.
#[gpui::test]
async fn test_laying_covers_closes_a_look(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::read_with(DERIVATION, Some(DERIVATION_STUDY), cx).await;
    let note = desk.note.clone();
    let row = cx.update(|_, cx| {
        let formula = markdown_live_preview::formulas_on_page(&note, cx).remove(0);
        let em = formula.picture.size.width / formula.width_em;
        let row = formula.rows.get(1).expect("a second row");
        point(
            formula.picture.center().x,
            formula.picture.top() + em * (row.top_em + row.bottom_em) / 2.,
        )
    });
    let has_look = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let owner = markdown_live_preview::LayerOwner::Study;
            markdown_live_preview::dismiss_page_layer(&note, owner, window, cx)
        })
    };
    let wait = |cx: &mut VisualTestContext| {
        for _ in 0..30 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(100));
            draw(cx);
        }
    };
    let space = gpui::Keystroke::parse("space").expect("a key");
    let hold_and_keep = |cx: &mut VisualTestContext| {
        // Never twice in the same spot, which would not count as having moved.
        cx.simulate_mouse_move(row - point(px(3.), px(0.)), None, Modifiers::none());
        wait(cx);
        cx.simulate_mouse_move(row, None, Modifiers::none());
        draw(cx);
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: space.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        wait(cx);
        tap("enter", cx);
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: space.clone(),
        });
        wait(cx);
    };
    hold_and_keep(cx);
    assert!(has_look(cx), "the look is kept open");
    wait(cx);
    hold_and_keep(cx);

    cx.dispatch_action(CoverThisStep);
    draw(cx);
    wait(cx);
    assert_eq!(desk.covered(cx), [true]);
    assert!(!has_look(cx), "it is closed");
    tap("space", cx);
    assert_eq!(desk.covered(cx), [false], "Space uncovers");

    desk.lay(&[true], cx);
    tap("space", cx);
    tap("tab", cx);
    assert_eq!(desk.covered(cx), [true], "Tab covers it again");
}

/// Set like a page of a book, a formula stands to the left of the line that names its step.
#[gpui::test]
async fn test_a_cover_lies_over_a_formula_beside_its_reason(cx: &mut TestAppContext) {
    let text = r"# A spring

**Step 1.** Take the force from the scale.

$$
F = \frac{\frac{a}{b}}{\frac{c}{d}}
$$

**Step 2.** Insert it and all of the others.

$$
x = \frac{F}{k} = 1000 a + 2000 a + 3000 a + 4000 a + 5000 a = 6000 b + 7000 b + 8000 b
$$

**Step 3.** Only this is left:

$$
x = 9 t
$$
";
    let (desk, cx) = Desk::read(text, cx).await;
    let page = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| formulas_on_page(&desk.note, cx))
            .into_iter()
            .map(|formula| (formula.picture, formula.source.contains(r"\\")))
            .collect::<Vec<_>>()
    };
    let before = page(cx);
    assert_eq!(before.len(), 3);
    assert!(before[1].1, "the second is cut");
    for step in 0..3 {
        let mut is_covered = vec![false; 3];
        is_covered[step] = true;
        desk.lay(&is_covered, cx);
        assert_eq!(page(cx), before, "nothing moves");
        let (formula, _) = before[step];
        let all = cx.debug_bounds(COVER).expect("a cover");
        let beside = cx.debug_bounds(FORMULA_COVER).expect("beside the line");
        assert!(beside.top() <= formula.top(), "{beside:?} {formula:?}");
        assert!(beside.left() <= formula.left() && beside.right() >= formula.right());
        assert!(all.top() <= beside.bottom() && all.bottom() >= formula.bottom());
        // It ends above the formulas of the others, and left of the words that name the step.
        for (other, _) in before.iter().filter(|(other, _)| *other != formula) {
            assert!(!all.intersects(other), "{all:?} {other:?}");
        }
        let named_at = text
            .find(&format!("**Step {}", step + 1))
            .expect("the step has a name");
        let name = desk.top_of(named_at, cx);
        assert!(beside.bottom() > name, "{beside:?} {name:?}");
        assert!(all.top() >= name, "the name of a step stays");
    }
}

#[gpui::test]
async fn test_text_from_elsewhere_leaves_the_covers(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::read(ROD, cx).await;
    desk.lay(&[true; 4], cx);
    for (from, to) in [("# ", "# A "), ("namely-1", "namely-9")] {
        desk.note.update(cx, |note, cx| {
            let buffer = note.buffer().read(cx).as_singleton().expect("one file");
            buffer.update(cx, |buffer, cx| {
                let at = buffer.text().find(from).expect("it is in the note");
                buffer.edit([(at..at + from.len(), to)], None, cx);
                buffer.did_reload(buffer.version(), buffer.line_ending(), None, cx);
            });
        });
        draw(cx);
        assert!(cx.debug_bounds(COVER).is_some(), "{to}");
        assert_eq!(desk.covered(cx), [true; 4], "{to}");
    }
}

/// Two exercises, whose headings read the same.
const TWO_ALIKE: &str = "\
# Two bars

## Exercise

How long is the first?

**Step 1, look at it.** It is namely-1 short.

## Exercise

How long is the second?

**Step 1, look at it.** It is namely-2 long.

**Step 2, measure it.** It is namely-3 two metres.
";

/// The words of the note that a cover keeps from view.
fn kept_from_view(desk: &Desk, cx: &mut VisualTestContext) -> String {
    desk.note.read_with(cx, |note, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let kept = markdown_live_preview::covered_in_view(note, cx).into_iter();
        let at = multi_buffer::MultiBufferOffset;
        let kept = kept.map(|range| at(range.start)..at(range.end));
        let words = kept.map(|range| snapshot.text_for_range(range).collect::<String>());
        words.collect::<Vec<_>>().join("|")
    })
}

fn go_to(desk: &Desk, words: &str, cx: &mut VisualTestContext) {
    desk.note.update_in(cx, |note, window, cx| {
        let at = note.text(cx).rfind(words).expect("it is in the note");
        let at = multi_buffer::MultiBufferOffset(at);
        note.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([at..at]);
        });
    });
    draw(cx);
}

#[gpui::test]
async fn test_a_cover_stays_when_another_exercise_is_covered(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::read(TWO_ALIKE, cx).await;
    go_to(&desk, "How long is the first", cx);
    cx.dispatch_action(CoverThisStep);
    draw(cx);
    assert!(kept_from_view(&desk, cx).contains("namely-1"));
    go_to(&desk, "measure it", cx);
    cx.dispatch_action(CoverThisStep);
    draw(cx);
    let kept = kept_from_view(&desk, cx);
    assert!(kept.contains("namely-3"), "{kept}");
    assert!(kept.contains("namely-1"), "{kept}");
}

#[gpui::test]
async fn test_covers_of_two_exercises_are_uncovered_in_turn(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::read(TWO_ALIKE, cx).await;
    go_to(&desk, "How long is the first", cx);
    cx.dispatch_action(CoverThisStep);
    draw(cx);
    go_to(&desk, "How long is the second", cx);
    desk.lay(&[true; 2], cx);
    let mended = |from: &str, to: &str, cx: &mut VisualTestContext| {
        desk.note.update(cx, |note, cx| {
            let buffer = note.buffer().read(cx).as_singleton().expect("one file");
            buffer.update(cx, |buffer, cx| {
                let at = buffer.text().rfind(from).expect("it is in the note");
                buffer.edit([(at..at + from.len(), to)], None, cx);
                buffer.did_reload(buffer.version(), buffer.line_ending(), None, cx);
            });
        });
        draw(cx);
    };
    let kept = |cx: &mut VisualTestContext| {
        let kept = kept_from_view(&desk, cx);
        let steps = ["namely-1", "namely-2", "namely-3"];
        steps.map(|step| kept.contains(step))
    };
    assert_eq!(kept(cx), [true; 3]);
    mended("# Two bars", "# Both bars", cx);
    assert_eq!(kept(cx), [true; 3]);
    // The heading of the second reads otherwise now, and that of the first does not.
    mended("## Exercise", "## Exercise B", cx);
    assert_eq!(kept(cx), [true; 3]);
    // The one that is being checked comes first.
    tap("space", cx);
    assert_eq!(kept(cx), [true, false, true]);
    tap("space", cx);
    assert_eq!(kept(cx), [true, false, false]);
    tap("space", cx);
    assert_eq!(kept(cx), [false; 3]);
}

#[gpui::test]
async fn test_text_from_elsewhere_leaves_the_covers_on_their_exercise(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::read(TWO_ALIKE, cx).await;
    go_to(&desk, "How long is the second", cx);
    desk.lay(&[true; 2], cx);
    let kept = kept_from_view(&desk, cx);
    assert!(
        kept.contains("namely-2") && kept.contains("namely-3"),
        "{kept}"
    );
    // A word is mended far from what is covered.
    desk.note.update(cx, |note, cx| {
        let buffer = note.buffer().read(cx).as_singleton().expect("one file");
        buffer.update(cx, |buffer, cx| {
            buffer.edit([(2..5, "Both")], None, cx);
            buffer.did_reload(buffer.version(), buffer.line_ending(), None, cx);
        });
    });
    draw(cx);
    let kept = kept_from_view(&desk, cx);
    assert!(
        kept.contains("namely-2") && kept.contains("namely-3"),
        "{kept}"
    );
}

#[gpui::test]
async fn an_edit_in_another_view_keeps_both_exercises_covered(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::read(TWO_ALIKE, cx).await;
    go_to(&desk, "How long is the first", cx);
    desk.lay(&[true], cx);
    go_to(&desk, "How long is the second", cx);
    desk.lay(&[true; 2], cx);
    desk.note.update(cx, |note, cx| {
        let buffer = note.buffer().read(cx).as_singleton().expect("shared note");
        buffer.update(cx, |buffer, cx| {
            buffer.edit([(2..5, "Both")], None, cx);
        });
    });
    draw(cx);
    let kept = kept_from_view(&desk, cx);
    for answer in ["namely-1", "namely-2", "namely-3"] {
        assert!(kept.contains(answer), "{answer} is visible: {kept}");
    }
}

#[gpui::test]
async fn the_offer_to_print_leaves_the_new_page_clear(cx: &mut TestAppContext) {
    use workspace::{Toast, notifications::NotificationId};
    let text = ROD.replace("# A copper rod", "# A copper rod\n\n## Question 1");
    let (desk, cx) = Desk::read(&text, cx).await;
    let workspace = desk
        .note
        .read_with(cx, |editor, _| editor.workspace().expect("workspace"));
    let offer = NotificationId::unique::<crate::print::SheetToast>();
    let other = NotificationId::Named("some other work".into());
    workspace.update(cx, |workspace, cx| {
        workspace.show_toast(Toast::new(other.clone(), "Other work"), cx)
    });
    for page in ["sheet", "stand", "exam"] {
        workspace.update(cx, |workspace, cx| {
            workspace.show_toast(Toast::new(offer.clone(), "Install the printer?"), cx)
        });
        draw(cx);
        assert!(workspace.read_with(cx, |workspace, _| workspace.has_notification(&offer)));
        match page {
            "sheet" => cx.dispatch_action(markdown_live_preview::ToggleSheet),
            "stand" => cx.dispatch_action(suzuri_stand::TheStand),
            _ => cx.dispatch_action(suzuri_clock::AnExam),
        }
        draw(cx);
        let id = match page {
            "sheet" => "sheet-lift",
            "stand" => "stand",
            _ => "exam-begin",
        };
        assert!(cx.debug_bounds(id).is_some(), "{page} opens");
        assert!(
            !workspace.read_with(cx, |workspace, _| workspace.has_notification(&offer)),
            "{page}"
        );
        assert!(workspace.read_with(cx, |workspace, _| workspace.has_notification(&other)));
        tap("escape", cx);
        draw(cx);
    }
}
