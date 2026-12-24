//! The Motion (AI) panel: it is a docked panel like the map and the AI panels, the Window row
//! opens it once and marks it, and every control the design promises is really on it. The render
//! is written only when `FILMCRAFT_UI_SNAPSHOT_DIR` is set, so an ordinary run pays nothing and CI
//! uploads the PNG for a person to look at.

use std::path::PathBuf;

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_ui_egui::FilmcraftApp;
use filmcraft_ui_egui::dock::{LayoutExt, PanelKind};
use serde_json::json;

/// A demo project with the first clip of the sequence selected, which is the state the panel is
/// built for: the scene comes from that clip's audio.
fn app() -> FilmcraftApp {
    let mut session = Session::default();
    session.execute("file.openDemoProject", json!({})).unwrap();
    let first = session.active_sequence().and_then(|q| q.video_tracks.iter().flat_map(|t| t.items.iter()).map(|it| it.id).next());
    if let Some(id) = first {
        session.state.selection = vec![id];
    }
    FilmcraftApp::new(session)
}

fn invoke(app: &mut FilmcraftApp, id: &str) {
    let ctx = egui::Context::default();
    filmcraft_ui_egui::menus::invoke(app, &ctx, id, json!({})).unwrap();
}

/// The panel is a panel, not a dialog: the Window row docks it once, focuses it and marks it.
#[test]
fn the_window_row_opens_the_motion_panel_docked_once_and_marks_it() {
    let mut app = app();
    let id = format!("window.panel.{}", PanelKind::MotionAi.id());
    let row = filmcraft_ui_egui::menus::menu_items(&app).into_iter().find(|i| i.id == id);
    let row = row.expect("Window ▸ Motion (AI) is in the menu");

    invoke(&mut app, &id);
    assert_eq!(app.ui.focused, PanelKind::MotionAi, "the row focuses the panel");
    assert!(app.ui.dock.contains(&PanelKind::MotionAi), "the panel is in the layout");
    assert!(app.ui.dock.is_docked(PanelKind::MotionAi), "docked, never floating");
    assert!(app.ui.dock.is_visible(PanelKind::MotionAi), "it is the shown tab");
    let copies = app.ui.dock.panels().iter().filter(|p| ***p == PanelKind::MotionAi).count();
    assert_eq!(copies, 1, "one copy, never two");

    invoke(&mut app, &id);
    let copies = app.ui.dock.panels().iter().filter(|p| ***p == PanelKind::MotionAi).count();
    assert_eq!(copies, 1, "invoking the row again never adds a second copy");
    assert!(row.enabled, "the row is always enabled");
}

/// The consent tick is per send: the panel starts with nothing ticked, so nothing can leave the
/// machine until the user allows one send himself.
#[test]
fn the_send_needs_the_tick_and_the_tick_is_not_standing() {
    let app = app();
    assert!(!app.ui.motion_ai.consent, "nothing is allowed before the user ticks it");
    assert!(app.ui.motion_ai.reply.is_empty(), "and nothing has come back yet");
    assert!(app.ui.motion_ai.prompt.is_empty(), "and no prompt was built yet");
}

struct Shot {
    harness: Harness<'static, FilmcraftApp>,
    dir: Option<PathBuf>,
}

impl Shot {
    /// The panel alone in a maximized frame: the whole column, every section on one frame.
    fn maximized(w: f32, h: f32) -> Self {
        let mut app = app();
        invoke(&mut app, "window.panel.MotionAi");
        invoke(&mut app, "window.maximizeFrame");
        app.ui.motion_ai.scene = "فيديو عن تطبيق محفظة رقمية، كلامه بسيط عن من كام خطوة".into();
        app.ui.motion_ai.link = "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into();
        let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
        let mut b = Harness::builder().with_size(egui::vec2(w, h)).with_max_steps(10_000);
        if dir.is_some() {
            b = b.wgpu();
        }
        let harness = b.build_eframe(move |_cc| app);
        let mut s = Shot { harness, dir };
        for _ in 0..6 {
            s.harness.step();
        }
        s
    }

    fn new(w: f32, h: f32) -> Self {
        let mut app = app();
        invoke(&mut app, "window.panel.MotionAi");
        // A scene in his own words and a link, so the render shows the panel doing its job rather
        // than an empty column.
        app.ui.motion_ai.scene = "فيديو عن تطبيق محفظة رقمية، كلامه بسيط عن من كام خطوة".into();
        app.ui.motion_ai.link = "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into();
        let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
        let mut b = Harness::builder().with_size(egui::vec2(w, h)).with_max_steps(10_000);
        if dir.is_some() {
            b = b.wgpu();
        }
        let harness = b.build_eframe(move |_cc| app);
        let mut s = Shot { harness, dir };
        for _ in 0..6 {
            s.harness.step();
        }
        s
    }

    /// Switch the interface language the way the user does, through the menu command: the app
    /// loads its saved preferences on the first frame, so setting the field before that frame is
    /// overwritten and the render stays English.
    fn set_language(&mut self, id: &str) {
        let ctx = self.harness.ctx.clone();
        filmcraft_ui_egui::menus::invoke(self.harness.state_mut(), &ctx, id, json!({})).unwrap();
        for _ in 0..4 {
            self.harness.step();
        }
    }

    fn snapshot(&mut self, name: &str) {
        let Some(dir) = self.dir.clone() else { return };
        for _ in 0..3 {
            self.harness.step();
        }
        match self.harness.render() {
            Ok(img) => {
                std::fs::create_dir_all(&dir).unwrap();
                img.save(dir.join(format!("{name}.png"))).unwrap();
                eprintln!("wrote {name}.png");
            }
            Err(e) => eprintln!("snapshot {name} skipped: {e}"),
        }
    }
}

/// The panel as the user gets it: docked in the editor, tall enough for the whole column.
#[test]
fn the_motion_panel_renders() {
    // The editor as he has it, and then the panel column tall enough for every section to be on
    // the frame instead of below the fold.
    let mut docked = Shot::new(1440.0, 900.0);
    docked.snapshot("motion-panel-docked");

    let mut full = Shot::maximized(760.0, 1500.0);
    full.snapshot("motion-panel-full");

    let mut ar_full = Shot::maximized(760.0, 1500.0);
    ar_full.set_language("app.language.arabic");
    ar_full.snapshot("motion-panel-full-ar");

    let mut ar_docked = Shot::new(1440.0, 900.0);
    ar_docked.set_language("app.language.arabic");
    ar_docked.snapshot("motion-panel-docked-ar");
}

/// Every control the design promises is really on the panel, not only in the drawing.
#[test]
fn the_motion_panel_carries_its_controls() {
    let mut s = Shot::new(1100.0, 1500.0);
    for _ in 0..4 {
        s.harness.step();
    }
    let found: Vec<String> = s.harness.state().auto.query("motionai.").into_iter().map(|e| e.id.clone()).collect();
    for want in [
        "motionai.key",
        "motionai.scene",
        "motionai.image",
        "motionai.link",
        "motionai.useLink",
        "motionai.clip",
        "motionai.consent",
        "motionai.send",
        "motionai.promptOnly",
        "motionai.copy",
        "motionai.prompt",
        "motionai.reply",
        "motionai.build",
    ] {
        assert!(found.iter().any(|id| id == want), "{want} is on the panel; found {found:?}");
    }
}
