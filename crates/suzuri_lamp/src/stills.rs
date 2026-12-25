//! Headless screenshot capture for visually inspecting "The lamp" beside the
//! mockup without opening any window on the user's desktop.
//!
//! Run with `SUZURI_LAMP_STILLS_DIR=/mnt/data/tests/suzuri/lamp-keep`.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use assets::Assets;
use client::{Client, UserStore};
use editor::Editor;
use fs::RealFs;
use gpui::{AppContext as _, Entity, Focusable as _, HeadlessAppContext, px, size};
use language::{Language, LanguageRegistry};
use markdown_live_preview::reading::ToggleReadingMode;
use project::{LocalProjectFlags, Project};
use session::{AppSession, Session};
use settings::{AutosaveSetting, SettingsStore};
use theme::LoadThemes;
use workspace::{AppState, MultiWorkspace, Workspace, WorkspaceStore};

use crate::{
    TheLamp,
    color::{DAY_EDGE, DEEP_NIGHT, NIGHT_USUAL},
    controller, init,
};

const NOTE: &str = r"# Heat flow across a layered wall

A flat composite wall carries a steady heat flux $q''$ from its warm face to its cool face.

![[wall.svg]]

The total thermal resistance of two layers in series is:

$$
R_{\text{tot}} = \frac{L_1}{k_1} + \frac{L_2}{k_2}
$$

![[worksheet.pdf#page=1]]

##### Step 1

At the interface between layer 1 and layer 2, the heat flux is continuous, so the temperature gradient steepens in the less conductive material:

$$
\begin{aligned}
T_m &= T_1 - q'' \frac{L_1}{k_1} \\
q'' &= \frac{T_1 - T_2}{R_{\text{tot}}}
\end{aligned}
$$

##### Step 2

A continuous-tone photograph keeps its own colours and is only dimmed at night:

![[sphere.png|380]]

After the figure, the derivation continues calmly.
";

const WALL_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="760" height="190" viewBox="-40 0 760 190">
<rect x="-40" y="0" width="760" height="190" fill="white"/>
<rect x="140" y="34" width="190" height="116" fill="#e6ecf8" stroke="#222222" stroke-width="2"/>
<rect x="330" y="34" width="210" height="116" fill="#f5e9dc" stroke="#222222" stroke-width="2"/>
<path d="M40 62H124M40 92H124M40 122H124" stroke="#c0392b" stroke-width="3"/>
<path d="M122 56l12 6-12 6zM122 86l12 6-12 6zM122 116l12 6-12 6z" fill="#c0392b"/>
<path d="M554 62H638M554 92H638M554 122H638" stroke="#2456a6" stroke-width="3"/>
<path d="M636 56l12 6-12 6zM636 86l12 6-12 6zM636 116l12 6-12 6z" fill="#2456a6"/>
<path d="M140 166H330M330 166H540" stroke="#227a52" stroke-width="2"/>
<path d="M140 160v12M330 160v12M540 160v12" stroke="#227a52" stroke-width="2"/>
</svg>"##;

fn invented_worksheet_pdf() -> String {
    let mut drawing = String::new();
    let mut write = |font: &str, size: u32, x: u32, y: u32, text: &str| {
        drawing.push_str(&format!("BT /{font} {size} Tf {x} {y} Td ({text}) Tj ET\n"));
    };
    write("F2", 15, 56, 480, "Problem 4 - Composite Wall");
    for (y, text) in [
        (
            452,
            "A wall consists of brick (L1 = 0.20 m, k1 = 0.80 W/mK) bonded to",
        ),
        (
            436,
            "insulation (L2 = 0.08 m, k2 = 0.04 W/mK). The outer faces stay at",
        ),
        (420, "T1 = 22 C and T2 = -6 C."),
        (
            230,
            "1. Compute the thermal resistance of each layer per square meter.",
        ),
        (
            206,
            "2. Determine the steady heat flux q'' across the wall.",
        ),
        (
            182,
            "3. Find the interface temperature Tm between brick and insulation.",
        ),
        (
            158,
            "4. Sketch the temperature profile T(x) from x = 0 to x = L1 + L2.",
        ),
    ] {
        write("F1", 12, 56, y, text);
    }
    // Pale cream note box, brick & insulation blocks, red/blue/green arrows.
    drawing.push_str("1 0.96 0.82 rg 56 88 470 46 re f\n");
    write(
        "F1",
        11,
        68,
        108,
        "Given: steady 1D conduction, negligible contact resistance.",
    );
    drawing.push_str("0.88 0.91 0.97 rg 0.14 G 1.5 w 150 290 130 84 re B\n");
    drawing.push_str("0.96 0.91 0.85 rg 0.14 G 1.5 w 280 290 150 84 re B\n");
    drawing.push_str("0.75 0.22 0.17 RG 0.75 0.22 0.17 rg 2.5 w 84 332 m 140 332 l S\n");
    drawing.push_str("138 327 m 138 337 l 148 332 l f\n");
    drawing.push_str("0.14 0.34 0.65 RG 0.14 0.34 0.65 rg 2.5 w 440 332 m 496 332 l S\n");
    drawing.push_str("494 327 m 494 337 l 504 332 l f\n");
    drawing.push_str("0.08 0.48 0.32 RG 1.5 w 150 272 m 430 272 l S\n");
    drawing.push_str("150 267 m 150 277 l S 280 267 m 280 277 l S 430 267 m 430 277 l S\n");

    let font = |name| format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} >>");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 530] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> >>"
            .to_string(),
        format!(
            "<< /Length {} >>\nstream\n{drawing}endstream",
            drawing.len()
        ),
        font("Times-Roman"),
        font("Times-Bold"),
    ];
    let mut pdf = "%PDF-1.7\n".to_string();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (index, object) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n \n", pdf.len()));
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let start = pdf.len();
    pdf.push_str(&table);
    pdf.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n",
        objects.len() + 1
    ));
    pdf
}

fn write_sphere_photo(path: &Path) {
    let sphere = image::RgbImage::from_fn(720, 440, |x, y| {
        let (nx, ny) = ((x as f32 - 360.0) / 165.0, (y as f32 - 220.0) / 165.0);
        let light = if nx * nx + ny * ny < 1.0 {
            let nz = (1.0 - nx * nx - ny * ny).sqrt();
            0.14 + 0.86 * (nz * 0.65 - nx * 0.52 - ny * 0.52).max(0.0)
        } else {
            0.22 - 0.05 * ny
        };
        image::Rgb([220.0, 142.0, 96.0].map(|c: f32| (c * light).clamp(0.0, 255.0) as u8))
    });
    sphere.save(path).expect("save sphere photo");
}

const SETTINGS: &str = r#"{
    "theme": {
        "mode": "light",
        "light": "Suzuri Light",
        "dark": "Suzuri Dark"
    },
    "tab_bar": { "show": false },
    "status_bar": { "experimental.show": false },
    "toolbar": { "breadcrumbs": false, "quick_actions": false, "selections_menu": false },
    "scrollbar": { "show": "never" }
}"#;

fn await_task<T: 'static>(cx: &mut HeadlessAppContext, task: gpui::Task<T>) -> T {
    let result = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = result.clone();
    cx.foreground_executor()
        .spawn(async move {
            *slot.borrow_mut() = Some(task.await);
        })
        .detach();
    for _ in 0..400 {
        cx.run_until_parked();
        if let Some(value) = result.borrow_mut().take() {
            return value;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("headless task timed out");
}

fn pump(cx: &mut HeadlessAppContext, window: gpui::AnyWindowHandle, frames: usize) {
    for _ in 0..frames {
        cx.advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.simulate_next_frame(cx);
        })
        .expect("simulate headless frame");
        cx.run_until_parked();
    }
}

#[test]
fn test_render_lamp_stills() {
    let Some(out_dir) = std::env::var_os("SUZURI_LAMP_STILLS_DIR") else {
        return;
    };
    let out_dir = PathBuf::from(out_dir);
    std::fs::create_dir_all(&out_dir).expect("create stills dir");

    let scratch = tempfile::tempdir_in(&out_dir).expect("scratch dir");
    let notes_dir = scratch.path().join("notes");
    std::fs::create_dir_all(&notes_dir).expect("notes dir");
    let note_path = notes_dir.join("Wall.md");
    std::fs::write(&note_path, NOTE).expect("write note");
    std::fs::write(notes_dir.join("wall.svg"), WALL_SVG).expect("write svg");
    std::fs::write(notes_dir.join("worksheet.pdf"), invented_worksheet_pdf()).expect("write pdf");
    write_sphere_photo(&notes_dir.join("sphere.png"));

    let mut cx = HeadlessAppContext::with_platform(
        gpui_platform::current_text_system(),
        Arc::new(Assets),
        || gpui_platform::current_headless_renderer(),
    );
    cx.allow_parking();

    let (project, _app_state) = cx.update(|cx| {
        zlog::init_test();
        cx.set_global(db::AppDatabase::test_new());
        settings::init(cx);
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store
                .set_user_settings(SETTINGS, cx)
                .result()
                .expect("settings");
            store.update_user_settings(cx, |s| {
                s.workspace.autosave = Some(AutosaveSetting::Off);
            });
        });

        let fs = RealFs::new(None, cx.background_executor().clone());
        <dyn fs::Fs>::set_global(fs.clone(), cx);
        let languages = Arc::new(LanguageRegistry::new(cx.background_executor().clone()));
        for (name, grammar) in [
            ("markdown", tree_sitter_md::LANGUAGE.into()),
            ("markdown-inline", tree_sitter_md::INLINE_LANGUAGE.into()),
        ] {
            let language = Language::new(grammars::load_config(name), Some(grammar))
                .with_queries(grammars::load_queries(name))
                .expect("markdown grammar");
            languages.add(Arc::new(language));
        }

        let managed_resources = AppState::create_managed_resources(fs.clone(), cx);
        let client = Client::production(cx);
        Client::set_global(client.clone(), cx);
        Project::init(&client, cx);
        client::init(&client, cx);
        let app_state = Arc::new(AppState {
            managed_resources,
            languages: languages.clone(),
            user_store: cx.new(|cx| UserStore::new(client.clone(), cx)),
            workspace_store: cx.new(|cx| WorkspaceStore::new(client.clone(), cx)),
            client: client.clone(),
            fs: fs.clone(),
            build_window_options: |_, _| Default::default(),
            session: cx.new(|cx| AppSession::new(Session::test(), cx)),
        });
        AppState::set_global(app_state.clone(), cx);

        theme_settings::init(LoadThemes::All(Box::new(Assets)), cx);
        Assets.load_fonts(cx).expect("load fonts");
        languages.set_theme(theme::GlobalTheme::theme(cx).clone());
        {
            let languages = languages.clone();
            cx.observe_global::<theme::GlobalTheme>(move |cx| {
                languages.set_theme(theme::GlobalTheme::theme(cx).clone());
            })
            .detach();
        }
        editor::init(cx);
        pdf_viewer::init(cx);
        workspace::init(app_state.clone(), cx);
        markdown_live_preview::init(cx);
        init(cx);

        let project = Project::local(
            client,
            app_state.managed_resources.clone(),
            app_state.user_store.clone(),
            languages,
            fs,
            None,
            LocalProjectFlags::default(),
            cx,
        );
        (project, app_state)
    });

    // Add worktree for our invented notes folder.
    let wt_task = cx.update(|cx| {
        project.update(cx, |project, cx| {
            project.find_or_create_worktree(&notes_dir, true, cx)
        })
    });
    let worktree = await_task(&mut cx, wt_task).expect("worktree").0;
    let worktree_id = cx.read_entity(&worktree, |wt, _| wt.id());

    let open_scene = |cx: &mut HeadlessAppContext,
                      width: f32,
                      height: f32|
     -> (gpui::AnyWindowHandle, Entity<Workspace>) {
        let project = project.clone();
        let window = cx
            .open_window(size(px(width), px(height)), |window, cx| {
                cx.new(|cx| MultiWorkspace::test_new(project, window, cx))
            })
            .expect("open headless window");
        let workspace = cx
            .read_window(&window, |mw, cx| mw.read(cx).workspace().clone())
            .expect("workspace");
        let handle: gpui::AnyWindowHandle = window.into();

        let open_task = cx
            .update_window(handle, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_path(
                        (worktree_id, Arc::from(util::rel_path::rel_path("Wall.md"))),
                        None,
                        true,
                        window,
                        cx,
                    )
                })
            })
            .expect("open_path");
        let _ = await_task(cx, open_task).expect("opened Wall.md");

        pump(cx, handle, 25);

        // Switch to Reading Mode.
        cx.update_window(handle, |_, window, cx| {
            if let Some(editor) = workspace.read(cx).active_item_as::<Editor>(cx) {
                window.focus(&editor.focus_handle(cx), cx);
            }
            window.dispatch_action(Box::new(ToggleReadingMode), cx);
        })
        .expect("toggle reading mode");
        // Give hayro, math_render, and image loading time on background threads.
        for _ in 0..8 {
            std::thread::sleep(Duration::from_millis(80));
            pump(cx, handle, 5);
        }
        (handle, workspace)
    };

    let (wide, wide_workspace) = open_scene(&mut cx, 1280.0, 820.0);
    let lamp = cx.update(|cx| controller(cx).expect("lamp"));

    let save = |cx: &mut HeadlessAppContext, handle: gpui::AnyWindowHandle, name: &str| {
        pump(cx, handle, 4);
        let img = cx.capture_screenshot(handle).expect("capture screenshot");
        img.save(out_dir.join(name)).expect("save png");
    };

    // 1. Day (noon) with lamp open.
    cx.update_window(wide, |_, window, cx| {
        window.dispatch_action(Box::new(TheLamp), cx);
    })
    .expect("open lamp");
    save(&mut cx, wide, "01-day-noon.png");

    // 2. Day shade (u = 0.25).
    cx.update_window(wide, |_, window, cx| {
        lamp.update(cx, |l, cx| l.drag_to(DAY_EDGE, window, cx));
    })
    .expect("drag to day edge");
    std::thread::sleep(Duration::from_millis(150));
    save(&mut cx, wide, "02-day-shade.png");

    // 3. Horizon passage mid-sweep (u = 0.375): day above, night below!
    // First ensure night mapped images are ready, then step from day_edge into passage.
    cx.update_window(wide, |_, window, cx| {
        lamp.update(cx, |l, cx| l.drag_to(NIGHT_USUAL, window, cx));
    })
    .expect("prime night images");
    for _ in 0..6 {
        std::thread::sleep(Duration::from_millis(80));
        pump(&mut cx, wide, 4);
    }
    cx.update_window(wide, |_, window, cx| {
        lamp.update(cx, |l, cx| l.drag_to(DAY_EDGE, window, cx));
    })
    .expect("return to day edge");
    pump(&mut cx, wide, 4);
    cx.update_window(wide, |_, window, cx| {
        lamp.update(cx, |l, cx| l.drag_to(0.375, window, cx));
    })
    .expect("enter horizon passage");
    save(&mut cx, wide, "03-horizon-passage.png");

    // 4. Night (u = 0.75).
    cx.update_window(wide, |_, window, cx| {
        lamp.update(cx, |l, cx| l.drag_to(NIGHT_USUAL, window, cx));
    })
    .expect("drag to night");
    std::thread::sleep(Duration::from_millis(120));
    save(&mut cx, wide, "04-night.png");

    // 5. Deep night (u = 1.0).
    cx.update_window(wide, |_, window, cx| {
        lamp.update(cx, |l, cx| l.drag_to(DEEP_NIGHT, window, cx));
    })
    .expect("drag to deep night");
    save(&mut cx, wide, "05-deep-night.png");

    // 6. Night with Space held ("as printed" — sheet & drawing on white paper).
    cx.update_window(wide, |_, window, cx| {
        let entity = lamp.clone();
        lamp.update(cx, |l, cx| {
            l.drag_to(NIGHT_USUAL, window, cx);
            l.space_down(entity, window, cx);
        });
    })
    .expect("hold space");
    pump(&mut cx, wide, 20);
    save(&mut cx, wide, "06-as-printed.png");

    // Release Space and scroll down to capture the dimmed photo at night.
    cx.update_window(wide, |_, window, cx| {
        let entity = lamp.clone();
        lamp.update(cx, |l, cx| l.space_up(entity, window, cx));
        if let Some(editor) = wide_workspace.read(cx).active_item_as::<Editor>(cx) {
            editor.update(cx, |editor, cx| {
                let map = editor.display_snapshot(cx);
                let max_row = f64::from(map.max_point().row().0);
                editor.set_scroll_position(gpui::point(0.0, (max_row - 18.0).max(0.0)), window, cx);
            });
        }
    })
    .expect("scroll to photo");
    for _ in 0..6 {
        std::thread::sleep(Duration::from_millis(80));
        pump(&mut cx, wide, 4);
    }
    save(&mut cx, wide, "07-night-photo.png");

    // 7. Narrow window (640x820) at night (u = 0.75) with lamp open.
    let (narrow, _) = open_scene(&mut cx, 640.0, 820.0);
    cx.update_window(narrow, |_, window, cx| {
        lamp.update(cx, |l, cx| {
            l.open(window, cx);
            l.drag_to(NIGHT_USUAL, window, cx);
        });
    })
    .expect("open lamp narrow");
    std::thread::sleep(Duration::from_millis(120));
    save(&mut cx, narrow, "08-narrow-night.png");

    // Clean up scratch explicitly (TempDir drop removes scratch inside out_dir).
    drop(scratch);
}
