//! A text layer's Properties panel in both languages: the Text Animator section's rows are drawn
//! (the harness runs the accessibility check, so an unnamed control fails the test), and the panel
//! is written out when `FILMCRAFT_UI_SNAPSHOT_DIR` is set.

use std::path::PathBuf;

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_project::ClipId;
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::json;

/// The animator's rows, by the ids the panel registers for automation.
const ROWS: [&str; 8] = [
    "graphics.prop.anim_based",
    "graphics.prop.anim_start",
    "graphics.prop.anim_end",
    "graphics.prop.anim_offset",
    "graphics.prop.anim_position.x",
    "graphics.prop.anim_scale",
    "graphics.prop.anim_rotation",
    "graphics.prop.anim_opacity",
];

struct Panel {
    harness: Harness<'static, FilmcraftApp>,
    dir: Option<PathBuf>,
}

impl Panel {
    fn new(language: Option<&str>) -> Self {
        let mut session = Session::default();
        session.execute("file.openDemoProject", json!({})).unwrap();
        let clip = session.execute("graphics.newText", json!({"text": "Night Drive", "seconds": 4})).unwrap()["clip"].as_u64().unwrap();
        let mut app = FilmcraftApp::new(session);
        app.session.state.selection = vec![ClipId(clip)];
        let ctx = egui::Context::default();
        if let Some(lang) = language {
            filmcraft_ui_egui::menus::invoke(&mut app, &ctx, lang, json!({})).unwrap();
        }
        filmcraft_ui_egui::menus::invoke(&mut app, &ctx, "window.panel.Effect Controls", json!({})).unwrap();
        let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
        let mut b = Harness::builder().with_size(egui::vec2(1500.0, 2300.0)).with_max_steps(10_000);
        if dir.is_some() {
            b = b.wgpu();
        }
        let mut harness = b.build_eframe(move |_cc| app);
        for _ in 0..9 {
            harness.step();
        }
        Self { harness, dir }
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
fn the_text_layer_shows_its_animator_rows_in_both_languages() {
    for (name, language) in [("text-animator-panel", None), ("text-animator-panel-ar", Some("app.language.arabic"))] {
        let mut panel = Panel::new(language);
        let found: Vec<String> = panel.harness.state().auto.query("graphics.prop.anim_").into_iter().map(|e| e.id.clone()).collect();
        for row in ROWS {
            assert!(found.iter().any(|id| id == row), "{name}: {row} is on the panel; found {found:?}");
        }
        panel.snapshot(name);
    }
}
