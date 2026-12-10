//! A text layer's Properties panel in both languages: the Text Animator section's rows are drawn
//! (the harness fails the test on any control without an accessible name), and the Arabic panel
//! is written out when `FILMCRAFT_UI_SNAPSHOT_DIR` is set.

use std::path::PathBuf;

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_project::ClipId;
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::json;

#[test]
fn the_text_layer_shows_its_animator_rows_in_both_languages() {
    let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
    for (name, language, rows) in [
        ("text-animator-panel", None, ["Animate", "Range Start", "Range End", "Range Offset", "Position", "Scale", "Rotation", "Opacity"]),
        (
            "text-animator-panel-ar",
            Some("app.language.arabic"),
            ["التحريك على", "بداية النطاق", "نهاية النطاق", "إزاحة النطاق", "الموضع", "المقياس", "الدوران", "العتامة"],
        ),
    ] {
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
        let mut b = Harness::builder().with_size(egui::vec2(1500.0, 2300.0)).with_max_steps(10_000);
        if dir.is_some() {
            b = b.wgpu();
        }
        let mut h = b.build_eframe(move |_cc| app);
        for _ in 0..9 {
            h.step();
        }
        for row in rows {
            assert!(h.query_by_label(row).is_some(), "{name}: the {row:?} row is not drawn");
        }
        let Some(dir) = dir.clone() else { continue };
        if let Ok(img) = h.render() {
            std::fs::create_dir_all(&dir).unwrap();
            img.save(dir.join(format!("{name}.png"))).unwrap();
        }
    }
}
