//! The After Effects import report: what arrived, and every line that did not come across, listed in
//! full so nothing arrives quietly wrong.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use filmcraft_engine::Session;
use filmcraft_ui_egui::{Dialog, FilmcraftApp};

#[test]
fn the_import_report_lists_every_line_that_did_not_come_across() {
    let mut app = FilmcraftApp::new(Session::default());
    let lines = vec!["Trim Paths was not imported".to_string(), "Group 1 has no fill or stroke in the source; it was drawn in the default colour".to_string()];
    app.aep_import = Some((3, 4, lines.clone()));
    app.dialog = Some(Dialog::AepImport);
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(10_000).build_eframe(move |_cc| app);
    for _ in 0..12 {
        h.step();
    }
    assert!(h.query_by_label("After Effects Import").is_some(), "the report names itself");
    for line in &lines {
        assert!(h.query_by_label(line).is_some(), "the report lists {line:?}");
    }
    assert!(h.query_by_label("Close").is_some(), "the report can be closed");
}

// The After Effects import report test ends here.
