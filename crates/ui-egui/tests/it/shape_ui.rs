//! A shape layer's Shape Contents and Trim Paths rows: a star shows its own rows, every new row
//! has the stopwatch and the `=` chip, and the panel is drawn in both languages when
//! `FILMCRAFT_UI_SNAPSHOT_DIR` is set.

use std::path::PathBuf;

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_project::ClipId;
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::json;

fn app_with_star() -> (FilmcraftApp, u64) {
    app_with_star_props(json!({"trim_end": 60, "dash_len": 30, "dash_gap": 20, "stroke": true}))
}

fn app_with_star_props(props: serde_json::Value) -> (FilmcraftApp, u64) {
    let mut session = Session::default();
    session.execute("file.openDemoProject", json!({})).unwrap();
    let clip = session.execute("graphics.newShape", json!({"shape": "star", "position": [960, 540], "size": [500, 500]})).unwrap()["clip"].as_u64().unwrap();
    session.execute("graphics.set", json!({"clip": clip, "layer": 0, "props": props})).unwrap();
    let mut app = FilmcraftApp::new(session);
    app.session.state.selection = vec![ClipId(clip)];
    let ctx = egui::Context::default();
    filmcraft_ui_egui::menus::invoke(&mut app, &ctx, "window.panel.Effect Controls", json!({})).unwrap();
    (app, clip)
}

#[test]
fn a_star_shows_the_shape_contents_and_trim_paths_rows() {
    let (app, _clip) = app_with_star();
    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 1400.0)).with_max_steps(10_000).build_eframe(move |_cc| app);
    for _ in 0..9 {
        h.step();
    }
    let ids: Vec<String> = h.state().auto.query("graphics.prop.").into_iter().map(|e| e.id.clone()).collect();
    for id in [
        "shape",
        "merge",
        "corner_radius",
        "star_type",
        "star_points",
        "star_inner",
        "star_outer",
        "star_rotation",
        "fill_opacity",
        "stroke_cap",
        "stroke_join",
        "dash_len",
        "dash_gap",
        "trim_start",
        "trim_end",
        "trim_offset",
    ] {
        assert!(ids.iter().any(|i| *i == format!("graphics.prop.{id}")), "{id} has a row on a star layer; found {ids:?}");
    }
    // everything a number carries the stopwatch and the = chip; the two content choices do not
    for id in [
        "size",
        "shape_pos",
        "corner_radius",
        "star_points",
        "star_inner",
        "star_outer",
        "star_rotation",
        "fill_opacity",
        "dash_len",
        "dash_gap",
        "trim_start",
        "trim_end",
        "trim_offset",
    ] {
        assert!(ids.iter().any(|i| *i == format!("graphics.prop.{id}.expr")), "{id} carries the = chip");
        assert!(ids.iter().any(|i| *i == format!("graphics.prop.{id}.stopwatch")), "{id} carries the stopwatch");
    }
    // Merge Paths is a choice like the shape itself: no stopwatch, no = chip
    assert!(!ids.iter().any(|i| *i == "graphics.prop.merge.stopwatch"), "a choice carries no stopwatch");
    assert!(!ids.iter().any(|i| *i == "graphics.prop.merge.expr"), "a choice carries no = chip");
    // a star has no polygon-sides row: that belongs to the polygon
    assert!(!ids.iter().any(|i| *i == "graphics.prop.sides"), "Polygon Sides is not on a star");
}

#[test]
fn the_shape_rows_are_drawn_in_both_languages() {
    let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
    for (name, language) in [("shape-panel", None), ("shape-panel-ar", Some("app.language.arabic"))] {
        let (mut app, clip) = app_with_star();
        let ctx = egui::Context::default();
        if let Some(lang) = language {
            filmcraft_ui_egui::menus::invoke(&mut app, &ctx, lang, json!({})).unwrap();
        }
        let mut b = Harness::builder().with_size(egui::vec2(1500.0, 2100.0)).with_max_steps(10_000);
        if dir.is_some() {
            b = b.wgpu();
        }
        let mut h = b.build_eframe(move |_cc| app);
        for _ in 0..12 {
            h.step();
        }
        let ids: Vec<String> = h.state().auto.query("graphics.prop.trim_end").into_iter().map(|e| e.id.clone()).collect();
        assert!(ids.iter().any(|i| i == "graphics.prop.trim_end"), "{name}: Trim End is drawn; found {ids:?}");
        assert!(clip > 0);
        if let Some(dir) = &dir {
            match h.render() {
                Ok(img) => {
                    std::fs::create_dir_all(dir).unwrap();
                    img.save(dir.join(format!("{name}.png"))).unwrap();
                    eprintln!("wrote {name}.png");
                }
                Err(e) => eprintln!("snapshot {name} skipped: {e}"),
            }
        }
    }
}

/// Each of the two new controls on its own, so the cut and the gaps can be told apart.
#[test]
fn the_trim_and_the_dashes_are_drawn_one_at_a_time() {
    let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
    let cases = [
        ("shape-trim-only", None, json!({"trim_end": 60, "stroke": true, "stroke_width": 6})),
        ("shape-trim-only-ar", Some("app.language.arabic"), json!({"trim_end": 60, "stroke": true, "stroke_width": 6})),
        ("shape-dash-only", None, json!({"dash_len": 30, "dash_gap": 20, "stroke": true, "stroke_width": 6})),
        ("shape-dash-only-ar", Some("app.language.arabic"), json!({"dash_len": 30, "dash_gap": 20, "stroke": true, "stroke_width": 6})),
    ];
    for (name, language, props) in cases {
        let (mut app, _clip) = app_with_star_props(props);
        let ctx = egui::Context::default();
        if let Some(lang) = language {
            filmcraft_ui_egui::menus::invoke(&mut app, &ctx, lang, json!({})).unwrap();
        }
        let mut b = Harness::builder().with_size(egui::vec2(1500.0, 2100.0)).with_max_steps(10_000);
        if dir.is_some() {
            b = b.wgpu();
        }
        let mut h = b.build_eframe(move |_cc| app);
        for _ in 0..12 {
            h.step();
        }
        if let Some(dir) = &dir {
            match h.render() {
                Ok(img) => {
                    std::fs::create_dir_all(dir).unwrap();
                    img.save(dir.join(format!("{name}.png"))).unwrap();
                    eprintln!("wrote {name}.png");
                }
                Err(e) => eprintln!("snapshot {name} skipped: {e}"),
            }
        }
    }
}

/// A text layer gets none of the shape rows: its Font Size row is the only row on the `size`
/// parameter, and no two rows share a widget id.
#[test]
fn a_text_layer_has_no_shape_rows_and_no_duplicate_widget_ids() {
    let mut session = Session::default();
    session.execute("file.openDemoProject", json!({})).unwrap();
    let clip = session.execute("graphics.newText", json!({"text": "Night Drive", "seconds": 4})).unwrap()["clip"].as_u64().unwrap();
    let mut app = FilmcraftApp::new(session);
    app.session.state.selection = vec![ClipId(clip)];
    let ctx = egui::Context::default();
    filmcraft_ui_egui::menus::invoke(&mut app, &ctx, "window.panel.Effect Controls", json!({})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1500.0, 2300.0)).with_max_steps(10_000).build_eframe(move |_cc| app);
    for _ in 0..10 {
        h.step();
    }
    let ids: Vec<String> = h.state().auto.query("graphics.prop.").into_iter().map(|e| e.id.clone()).collect();
    for bad in [
        "graphics.prop.shape",
        "graphics.prop.shape_pos.x",
        "graphics.prop.corner_radius",
        "graphics.prop.star_points",
        "graphics.prop.trim_end",
        "graphics.prop.dash_len",
    ] {
        assert!(!ids.iter().any(|i| i == bad), "a text layer shows no shape row, so not {bad}");
    }
    let mut sorted = ids.clone();
    sorted.sort();
    let dupes: Vec<String> = sorted.windows(2).filter(|w| w[0] == w[1]).map(|w| w[0].clone()).collect();
    assert!(dupes.is_empty(), "no two rows share a widget id: {dupes:?}");
    assert!(ids.iter().any(|i| i == "graphics.prop.size"), "and Font Size is still there");
}

/// The Motion Blur section: the checkbox and the two rows that set its cost, on a layer that has it
/// on, scrolled into view. Also writes the panel picture when the snapshot switch is set.
#[test]
fn the_motion_blur_rows_are_drawn() {
    let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
    let (app, _clip) = app_with_star_props(json!({"motion_blur": true, "shutter_angle": 180, "blur_samples": 6}));
    let mut b = Harness::builder().with_size(egui::vec2(1500.0, 1300.0)).with_max_steps(10_000);
    if dir.is_some() {
        b = b.wgpu();
    }
    let mut h = b.build_eframe(move |_cc| app);
    for _ in 0..12 {
        h.step();
    }
    // the section sits below the shape's own rows, so scroll the panel down to it
    h.input_mut().events.push(egui::Event::PointerMoved(egui::pos2(300.0, 600.0)));
    h.step();
    for _ in 0..8 {
        h.input_mut().events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: egui::vec2(0.0, -120.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
        h.step();
    }
    let ids: Vec<String> = h.state().auto.query("graphics.prop.").into_iter().map(|e| e.id.clone()).collect();
    for id in ["motion_blur", "shutter_angle", "blur_samples"] {
        assert!(ids.iter().any(|i| *i == format!("graphics.prop.{id}")), "{id} has a row; found {ids:?}");
    }
    if let Some(dir) = &dir {
        std::fs::create_dir_all(dir).unwrap();
        match h.render() {
            Ok(img) => {
                img.save(dir.join("shape-motion-blur.png")).unwrap();
                eprintln!("wrote shape-motion-blur.png");
            }
            Err(e) => eprintln!("motion blur shot skipped: {e}"),
        }
    }
}
