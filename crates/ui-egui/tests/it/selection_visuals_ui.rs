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

    /// Rest the pointer on a tab that is not the chosen one, so the render shows the hover state
    /// next to the chosen tab and the plain ones. Returns the panel it hovered, if the layout has
    /// another panel on screen at all.
    fn hover_another_tab(&mut self, active: &str) -> Option<String> {
        let candidates: Vec<(String, [f32; 4])> =
            self.harness.state().auto.query("panel.tab.").into_iter().filter(|e| e.id != active).map(|e| (e.id.clone(), e.rect)).collect();
        let (id, r) = candidates.first().cloned()?;
        self.harness.hover_at(egui::pos2(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0));
        self.frames(3);
        Some(id)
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

/// The panel tab strip with the AI Captions panel chosen, then with another panel chosen, and the AI panel
/// itself so the chips are in the frame.
#[test]
fn chosen_tab_and_chosen_chip_are_visible() {
    let mut s = Shot::new();
    s.invoke("window.panel.aicaptions");
    s.snapshot("selection-ai-tab-active");

    // The pointer resting on a tab that is not chosen: hover has to read as hover, and has to be
    // told apart from both the chosen tab and the plain ones. Which panels share the strip depends
    // on the layout, so the tab is taken from what is actually on screen.
    match s.hover_another_tab("panel.tab.AiCaptions") {
        Some(id) => {
            eprintln!("hovering {id}");
            s.snapshot("selection-hover-tab");
            s.harness.remove_cursor();
            s.frames(2);
        }
        None => eprintln!("no other panel tab on screen, hover snapshot skipped"),
    }

    // Same strip, different chosen panel: the two images side by side show what "chosen" looks
    // like and that it moves with the click.
    s.invoke("window.panel.info");
    s.snapshot("selection-info-tab-active");

    s.invoke("window.panel.aicaptions");
    s.snapshot("selection-ai-panel-chips");
}

/// The Visuals (AI) flow where it belongs: in its own docked panel. This is the state the user asked
/// for, so it is rendered like the tab and chip states - the panel shows the flow, and no window
/// floats over the editor. Reached the same way the Visuals card reaches it.
#[test]
fn visuals_flow_is_docked_in_the_ai_panel() {
    let mut s = Shot::new();
    s.invoke("window.panel.aivisuals");
    filmcraft_ui_egui::visuals_ui::open(s.harness.state_mut());
    s.frames(6);
    s.snapshot("visuals-in-ai-panel");
}

/// The three AI panels as the Window menu opens them, in both directions: the split is a visible
/// change, so the images are what it is judged on.
#[test]
fn the_three_ai_panels_render() {
    let mut s = Shot::new();
    let panels =
        [("window.panel.aicaptions", "ai-panel-captions"), ("window.panel.aivisuals", "ai-panel-visuals"), ("window.panel.aisilence", "ai-panel-silence")];
    for (id, name) in panels {
        s.invoke(id);
        s.frames(6);
        s.snapshot(name);
    }
    s.invoke("app.language.arabic");
    for (id, name) in panels {
        s.invoke(id);
        s.frames(6);
        s.snapshot(&format!("{name}-ar"));
    }
}

/// The proxy offer: the one dialog in this batch that interrupts mid-work, so it is rendered like
/// the panels. The size of the job is in it, and the two answers are the only ways out.
#[test]
fn the_proxy_offer_dialog_renders() {
    let mut s = Shot::new();
    s.harness.state_mut().proxy_offer = Some((1, 6, 300));
    s.harness.state_mut().dialog = Some(filmcraft_ui_egui::Dialog::ProxyOffer);
    s.frames(6);
    s.snapshot("proxy-offer");
    s.invoke("app.language.arabic");
    s.snapshot("proxy-offer-ar");
}
