//! The Home screen a launch lands on: start a new project, open one from disk, or switch to a
//! recent one. The render is written only when `FILMCRAFT_UI_SNAPSHOT_DIR` is set, so an ordinary
//! run pays nothing and CI uploads the PNG for a person to look at.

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
    fn new(w: f32, h: f32) -> Self {
        let mut session = Session::default();
        session.execute("file.openDemoProject", json!({})).unwrap();
        session.prefs.general.recent_projects = vec![
            "/home/madboly/Projects/reel-2026.kadr".to_string(),
            "/home/madboly/Projects/wedding-hamza.kadr".to_string(),
            "/home/madboly/Projects/promo-teaser.kadr".to_string(),
        ];
        let mut app = FilmcraftApp::new(session);
        let ctx = egui::Context::default();
        filmcraft_ui_egui::menus::invoke(&mut app, &ctx, "mode.home", json!({})).unwrap();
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

    fn ids(&self) -> Vec<String> {
        self.harness.state().auto.query("import.").iter().map(|e| e.id.clone()).collect()
    }

    /// The screen rect the app registered for `id` (automation ids carry their rect every frame).
    fn rect(&self, id: &str) -> egui::Rect {
        let found = self.harness.state().auto.query("import.").into_iter().find(|e| e.id == id).map(|e| e.rect);
        let [x, y, w, h] = found.unwrap_or_else(|| panic!("{id} is not registered; found {:?}", self.ids()));
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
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

/// The screen the launch lands on, in both directions: the two ways to choose a project, the way
/// back into the open one, and the recent list he switches with.
#[test]
fn the_home_screen_offers_new_open_and_recent_projects() {
    let mut en = Shot::new(1440.0, 900.0);
    en.snapshot("home");
    let ids = en.ids();
    for want in ["import.file.newProject", "import.file.open", "import.currentProject", "import.recent.0"] {
        assert!(ids.iter().any(|id| id == want), "{want} is on the Home screen; found {ids:?}");
    }

    let mut ar = Shot::new(1440.0, 900.0);
    ar.set_language("app.language.arabic");
    ar.snapshot("home-ar");
    let ar_ids = ar.ids();
    for want in ["import.file.newProject", "import.file.open", "import.recent.0"] {
        assert!(ar_ids.iter().any(|id| id == want), "{want} is on the Arabic Home screen; found {ar_ids:?}");
    }

    // The app's floor is a 900x560 window: all four source cards still have to fit inside it.
    // They used to keep a fixed 260px width and the fourth ran off the right edge.
    let mut narrow = Shot::new(900.0, 560.0);
    narrow.snapshot("home-narrow");
    let bars = narrow.rect("import.file.newBarsAndTone");
    assert!(bars.max.x <= 900.0, "the Bars and Tone card ends at x={} in a 900px window", bars.max.x);
    assert!(bars.width() >= 150.0, "the fourth card is {} wide, too narrow to read", bars.width());

    // The menu bar degrades instead of colliding: at 900px two titles used to draw over each
    // other ("Graphics and Titles" ran into "View", and the search icon sat on "Window").
    let menus: Vec<(String, egui::Rect)> = narrow
        .harness
        .state()
        .auto
        .query("menu.")
        .into_iter()
        .map(|e| (e.id.clone(), egui::Rect::from_min_size(egui::pos2(e.rect[0], e.rect[1]), egui::vec2(e.rect[2], e.rect[3]))))
        .collect();
    assert!(!menus.is_empty(), "the menu bar registered no titles at 900px");
    for (id, r) in &menus {
        assert!(r.max.x <= 900.0, "{id} is drawn past the window edge, ending at x={}", r.max.x);
    }
    for (i, (ida, ra)) in menus.iter().enumerate() {
        for (idb, rb) in menus.iter().skip(i + 1) {
            assert!(!ra.intersects(*rb), "{ida} and {idb} overlap in a 900px window: {ra:?} and {rb:?}");
        }
    }
    assert!(
        menus.iter().any(|(id, _)| id == "menu.overflow"),
        "nine titles cannot fit at 900px, so the bar has to offer the overflow menu; it registered {:?}",
        menus.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>()
    );
}
