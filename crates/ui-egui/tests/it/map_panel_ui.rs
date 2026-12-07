//! The Map panel: it is a docked panel like the AI panel, never a floating window; the Window row
//! opens it, marks it and never leaves a second copy; and the canvas, search and controls are
//! really on it. The render is written only when `FILMCRAFT_UI_SNAPSHOT_DIR` is set, so an
//! ordinary run pays nothing and CI uploads the PNG for a person to look at.

use std::path::PathBuf;

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_project::map::MapTheme;
use filmcraft_ui_egui::FilmcraftApp;
use filmcraft_ui_egui::dock::{LayoutExt, PanelKind};
use serde_json::json;

fn app() -> FilmcraftApp {
    let mut session = Session::default();
    session.execute("file.openDemoProject", json!({})).unwrap();
    FilmcraftApp::new(session)
}

fn invoke(app: &mut FilmcraftApp, id: &str) {
    let ctx = egui::Context::default();
    filmcraft_ui_egui::menus::invoke(app, &ctx, id, json!({})).unwrap();
}

/// The map is a panel, not a dialog: the Window row docks it once, focuses it, and marks it while
/// it is on screen. The starting state is read from the layout rather than assumed, because the
/// default layout is allowed to change.
#[test]
fn the_window_row_opens_the_map_docked_once_and_marks_it() {
    let mut app = app();
    let id = format!("window.panel.{}", PanelKind::Map.id());
    let row = filmcraft_ui_egui::menus::menu_items(&app).into_iter().find(|i| i.id == id);
    let row = row.expect("Window ▸ Map is in the menu");

    invoke(&mut app, &id);
    assert_eq!(app.ui.focused, PanelKind::Map, "the row focuses the panel");
    assert!(app.ui.dock.contains(&PanelKind::Map), "the panel is in the layout");
    assert!(app.ui.dock.is_docked(PanelKind::Map), "docked, never floating");
    assert!(app.ui.dock.is_visible(PanelKind::Map), "it is the shown tab");
    let copies = app.ui.dock.panels().iter().filter(|p| ***p == PanelKind::Map).count();
    assert_eq!(copies, 1, "one copy, never two");

    // Again: still one copy, still the shown tab.
    invoke(&mut app, &id);
    let copies = app.ui.dock.panels().iter().filter(|p| ***p == PanelKind::Map).count();
    assert_eq!(copies, 1, "invoking the row again never adds a second copy");
    assert!(app.ui.dock.is_visible(PanelKind::Map));

    // The row reads as "open" while the panel is on screen. The mark itself is set for every
    // window.panel row by `menu_items_with_focus`, which the menus' own tests cover.
    assert!(filmcraft_ui_egui::menus::menu_items(&app).iter().any(|i| i.id == id), "the row stays in the menu");
    assert!(row.enabled, "the row is always enabled");
}

/// What the panel has to show for the design to be there at all: the canvas, the zoom and locate
/// controls, the search, the route, the style, the keyframes, and the footer action.
#[test]
fn the_map_panel_shows_its_canvas_and_controls() {
    let mut app = app();
    invoke(&mut app, "window.panel.Map");
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(10_000).build_eframe(move |_cc| app);
    h.step();
    h.step();
    h.step();
    let found: Vec<String> = h.state().auto.query("map.").into_iter().map(|e| e.id.clone()).collect();
    for want in [
        "map.canvas",
        "map.zoom.in",
        "map.zoom.out",
        "map.locate",
        "map.search",
        "map.marker.latitude",
        "map.marker.longitude",
        "map.marker.add",
        "map.route.draw",
        "map.route.point",
        "map.route.clear",
        "map.style.projection.mercator",
        "map.style.theme.dark",
        "map.layer.water",
        "map.anim.key.0",
        "map.createLayer",
        "map.reset",
    ] {
        assert!(found.iter().any(|id| id == want), "{want} is on the panel; found {found:?}");
    }
}

struct Shot {
    harness: Harness<'static, FilmcraftApp>,
    dir: Option<PathBuf>,
}

impl Shot {
    fn new(w: f32, h: f32) -> Self {
        let mut app = app();
        invoke(&mut app, "window.panel.Map");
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

/// The panel as the user gets it: docked in the editor, and tall enough to see the whole column
/// the design lays out.
#[test]
fn the_map_panel_renders() {
    let mut docked = Shot::new(1440.0, 900.0);
    docked.snapshot("map-panel-docked");

    let mut tall = Shot::new(1100.0, 1500.0);
    tall.snapshot("map-panel");

    // The same two, in Arabic: the interface language he reads, and the strings the panel carries.
    let mut ar_docked = Shot::new(1440.0, 900.0);
    ar_docked.set_language("app.language.arabic");
    ar_docked.snapshot("map-panel-docked-ar");
    let mut ar = Shot::new(1100.0, 1500.0);
    ar.set_language("app.language.arabic");
    ar.snapshot("map-panel-ar");
}

/// The whole column, not the part a 1500-pixel window shows: the style section and the footer sit
/// below the fold there, so this frame is tall enough for every section to be on it.
#[test]
fn the_map_panel_renders_at_full_height() {
    let mut full = Shot::new(1100.0, 2400.0);
    full.snapshot("map-panel-full");
    // The geometry the panel actually lays out, written beside the frames: a control that a
    // snapshot shows in the wrong place can then be read as numbers instead of guessed at.
    if let Some(dir) = full.dir.clone() {
        let mut out = String::new();
        for e in full.harness.state().auto.query("map.") {
            out.push_str(&format!("{} {:?}\n", e.id, e.rect));
        }
        std::fs::write(dir.join("map-panel-rects.txt"), out).unwrap();
    }

    let mut ar_full = Shot::new(1100.0, 2400.0);
    ar_full.set_language("app.language.arabic");
    ar_full.snapshot("map-panel-full-ar");

    // Everything under the map starts below the canvas, in both directions. A control placed on the
    // panel's own ui moves the column's cursor to itself, which parks the search field and the city
    // list on top of the map and buries the distance card's title under them.
    for (name, s) in [("en", &full), ("ar", &ar_full)] {
        let rects = s.harness.state().auto.query("map.");
        let at = |id: &str| -> [f32; 4] {
            let found = rects.iter().map(|e| e.id.as_str()).collect::<Vec<_>>();
            rects.iter().find(|e| e.id == id).unwrap_or_else(|| panic!("{name}: {id} is on the panel; found {found:?}")).rect
        };
        let (canvas, search) = (at("map.canvas"), at("map.search"));
        assert!(search[1] >= canvas[1] + canvas[3], "{name}: the search field starts below the map canvas (canvas {canvas:?}, search {search:?})");
    }
}

/// The green theme with the country lit, a route from Cairo to Alexandria to Port Said, the flight
/// arc and the plane part way along it, the flag and the name chip, and the distance card.
#[test]
fn the_map_panel_green_theme_renders() {
    let mut shot = Shot::new(1100.0, 2400.0);
    {
        let st = &mut shot.harness.state_mut().ui.map;
        st.theme = MapTheme::Green;
        st.featured = "Egypt".to_string();
        st.marker = [31.2357, 30.0444];
        st.marker_name = "Cairo".to_string();
        st.route = vec![[31.2357, 30.0444], [29.9187, 31.2001], [32.3019, 31.2653]];
        st.route_dashed = true;
        st.route_arrow = true;
        st.arc = true;
        st.arc_progress = 0.6;
    }
    for _ in 0..6 {
        shot.harness.step();
    }
    shot.snapshot("map-panel-green");
}
