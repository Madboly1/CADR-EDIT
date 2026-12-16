//! A text layer's Properties panel: every control has an accessible name, so a screen reader (and
//! the accessibility check this harness runs) can tell the Pin To box and the Fill, Stroke,
//! Background and Shadow check boxes apart.

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_project::ClipId;
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::json;

#[test]
fn a_text_layers_properties_have_accessible_names() {
    let mut session = Session::default();
    session.execute("file.openDemoProject", json!({})).unwrap();
    let clip = session.execute("graphics.newText", json!({"text": "Night Drive", "seconds": 4})).unwrap()["clip"].as_u64().unwrap();
    let mut app = FilmcraftApp::new(session);
    app.session.state.selection = vec![ClipId(clip)];
    let ctx = egui::Context::default();
    filmcraft_ui_egui::menus::invoke(&mut app, &ctx, "window.panel.Effect Controls", json!({})).unwrap();
    // tall, so the Appearance section's check boxes are on screen; the harness fails the test on
    // any control without an accessible name
    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 2300.0)).with_max_steps(10_000).build_eframe(move |_cc| app);
    for _ in 0..9 {
        h.step();
    }
}
