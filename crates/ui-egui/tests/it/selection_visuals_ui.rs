//! Offscreen renders of the states a user has to be able to tell apart: which panel tab is the
//! chosen one, and which chip in the AI panel is chosen (#395). The images are written only when
//! `FILMCRAFT_UI_SNAPSHOT_DIR` is set, so an ordinary test run pays nothing; CI sets it, renders
//! with wgpu (software Vulkan on the runner) and uploads the PNGs for a person to look at.

use std::path::PathBuf;

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::json;

struct Shot {
    harness: Harness<'static, FilmcraftApp>,
    dir: Option<PathBuf>,
}

impl Shot {
    fn new() -> Self {
        let mut session = Session::default();
        session.execute("file.openDemoProject", json!({})).unwrap();
        let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
        let app = FilmcraftApp::new(session);
        let mut b = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(10_000);
        if dir.is_some() {
            b = b.wgpu();
        }
        let harness = b.build_eframe(move |_cc| app);
        let mut s = Shot { harness, dir };
        s.frames(4);
        s
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.harness.step();
        }
    }

    fn invoke(&mut self, id: &str) {
        let ctx = self.harness.ctx.clone();
        filmcraft_ui_egui::menus::invoke(self.harness.state_mut(), &ctx, id, json!({})).unwrap();
        self.frames(4);
    }

    fn snapshot(&mut self, name: &str) {
        let Some(dir) = self.dir.clone() else { return };
        self.frames(3);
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

/// The panel tab strip with the AI panel chosen, then with another panel chosen, and the AI panel
/// itself so the chips are in the frame.
#[test]
fn chosen_tab_and_chosen_chip_are_visible() {
    let mut s = Shot::new();
    s.invoke("window.panel.ai");
    s.snapshot("selection-ai-tab-active");

    // Same strip, different chosen panel: the two images side by side show what "chosen" looks
    // like and that it moves with the click.
    s.invoke("window.panel.info");
    s.snapshot("selection-info-tab-active");

    s.invoke("window.panel.ai");
    s.snapshot("selection-ai-panel-chips");
}
