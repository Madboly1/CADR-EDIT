//! The 3D Camera panel: the camera's controls, the selected clip's depth and the top view are on
//! it, and the camera is off until it is turned on. The render is written only when
//! `FILMCRAFT_UI_SNAPSHOT_DIR` is set, so an ordinary run pays nothing.

use std::path::PathBuf;

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::json;

fn app() -> FilmcraftApp {
    let mut session = Session::default();
    session.execute("file.openDemoProject", json!({})).unwrap();
    FilmcraftApp::new(session)
}

fn open_panel(app: &mut FilmcraftApp) {
    let ctx = egui::Context::default();
    filmcraft_ui_egui::menus::invoke(app, &ctx, "window.panel.Camera3d", json!({})).unwrap();
}

fn select_first_clip(app: &mut FilmcraftApp) {
    let seq = app.session.state.active_sequence.expect("the demo project opens a sequence");
    let id = app
        .session
        .project
        .sequence(seq)
        .and_then(|s| s.video_tracks.iter().flat_map(|t| t.items.iter()).map(|i| i.id).next())
        .expect("the demo sequence has a clip");
    app.session.state.selection = vec![id];
}

#[test]
fn the_camera_panel_shows_the_camera_and_the_selected_clip() {
    let mut app = app();
    open_panel(&mut app);
    select_first_clip(&mut app);
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 980.0)).with_max_steps(10_000).build_eframe(move |_cc| app);
    for _ in 0..4 {
        h.step();
    }
    let found: Vec<String> = h.state().auto.query("camera.").into_iter().map(|e| e.id.clone()).collect();
    for want in [
        "camera.enabled",
        "camera.position.x",
        "camera.position.y",
        "camera.position.z",
        "camera.rotation.x",
        "camera.rotation.y",
        "camera.zoom",
        "camera.animate",
        "camera.reset",
        "camera.topView",
        "camera.clip.threeD",
        "camera.clip.depth",
    ] {
        assert!(found.iter().any(|id| id == want), "{want} is on the panel; found {found:?}");
    }
}

/// The camera is off until it is turned on, so a project made before it existed draws as it did.
#[test]
fn the_camera_starts_off() {
    let app = app();
    let seq = app.session.state.active_sequence.expect("a sequence");
    assert!(!app.session.project.sequence(seq).expect("the sequence").camera.enabled);
}

struct Shot {
    harness: Harness<'static, FilmcraftApp>,
    dir: Option<PathBuf>,
}

impl Shot {
    fn new(w: f32, h: f32) -> Self {
        let mut app = app();
        open_panel(&mut app);
        select_first_clip(&mut app);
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

#[test]
fn the_camera_panel_renders() {
    let mut en = Shot::new(1100.0, 1400.0);
    en.snapshot("camera-panel");
    let mut ar = Shot::new(1100.0, 1400.0);
    ar.set_language("app.language.arabic");
    ar.snapshot("camera-panel-ar");
}
