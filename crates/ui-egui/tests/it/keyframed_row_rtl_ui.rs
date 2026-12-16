//! A keyframed parameter row in Arabic: the keyframe arrows and diamond, the stopwatch, the reset
//! button and the name each have their own place, and the rows sit beside the keyframe lane (on
//! the left in a right-to-left panel) instead of over it.

use std::path::PathBuf;

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_project::ClipId;
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::json;

fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

#[test]
fn a_keyframed_row_in_arabic_keeps_its_controls_apart() {
    let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
    let mut session = Session::default();
    session.execute("file.openDemoProject", json!({})).unwrap();
    let mut app = FilmcraftApp::new(session);
    let seq = app.session.state.active_sequence.unwrap();
    let clip = app.session.project.sequence(seq).unwrap().video_tracks.iter().flat_map(|t| t.items.iter()).next().unwrap().id.0;
    app.session
        .execute("effects.setParam", json!({"clip": clip, "effect": "opacity", "param": "opacity", "value": 50.0, "time": 0, "keyframe": true}))
        .unwrap();
    app.session.state.selection = vec![ClipId(clip)];
    let ctx = egui::Context::default();
    filmcraft_ui_egui::menus::invoke(&mut app, &ctx, "app.language.arabic", json!({})).unwrap();
    filmcraft_ui_egui::menus::invoke(&mut app, &ctx, "window.panel.Effect Controls", json!({})).unwrap();
    let mut b = Harness::builder().with_size(egui::vec2(1100.0, 1400.0)).with_max_steps(10_000);
    if dir.is_some() {
        b = b.wgpu();
    }
    let mut h = b.build_eframe(move |_cc| app);
    for _ in 0..9 {
        h.step();
    }
    let auto = &h.state().auto;
    let rect = |suffix: &str| -> [f32; 4] {
        auto.query("effectControls.opacity.").into_iter().find(|e| e.id.ends_with(suffix)).unwrap_or_else(|| panic!("no element ending {suffix}")).rect
    };
    let parts =
        ["opacity.name", "opacity.stopwatch", "opacity.prevKeyframe", "opacity.addKeyframe", "opacity.nextKeyframe", "opacity.reset"].map(|s| (s, rect(s)));
    for (i, (na, ra)) in parts.iter().enumerate() {
        for (nb, rb) in &parts[i + 1..] {
            assert!(!overlap(*ra, *rb), "{na} {ra:?} overlaps {nb} {rb:?}");
        }
    }
    // the name is on the right and the arrows on the left: mirrored, as the rest of the panel is
    assert!(parts[3].1[0] < parts[0].1[0], "the keyframe arrows sit on the far side of the name");
    if let Some(dir) = dir {
        for _ in 0..3 {
            h.step();
        }
        if let Ok(img) = h.render() {
            std::fs::create_dir_all(&dir).unwrap();
            img.save(dir.join("keyframed-row-ar.png")).unwrap();
        }
    }
}
