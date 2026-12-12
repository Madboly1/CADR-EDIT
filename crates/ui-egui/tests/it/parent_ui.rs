//! Parenting: the Parent row at the top of Transform, a child that follows its parent, a loop that
//! is refused, and the panel rendered in both languages. The renders are written only when
//! `FILMCRAFT_UI_SNAPSHOT_DIR` is set, so an ordinary run pays nothing.

use std::path::PathBuf;

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::json;

fn app() -> FilmcraftApp {
    let mut session = Session::default();
    session.execute("file.openDemoProject", json!({})).unwrap();
    FilmcraftApp::new(session)
}

fn open_properties(app: &mut FilmcraftApp) {
    let ctx = egui::Context::default();
    filmcraft_ui_egui::menus::invoke(app, &ctx, "window.panel.Properties", json!({})).unwrap();
}

/// Two video clips on the sequence: the child first, the parent second.
fn two_clips(app: &FilmcraftApp) -> (u64, u64) {
    let seq = app.session.state.active_sequence.expect("the demo project opens a sequence");
    let s = app.session.project.sequence(seq).expect("the sequence");
    let mut ids: Vec<u64> = s.video_tracks.iter().flat_map(|t| t.items.iter()).map(|i| i.id.0).collect();
    assert!(ids.len() >= 2, "the demo sequence has two video clips: {ids:?}");
    (ids.remove(0), ids.remove(0))
}

fn placement(app: &FilmcraftApp, id: u64) -> (f64, f64) {
    let seq = app.session.state.active_sequence.expect("a sequence");
    let s = app.session.project.sequence(seq).expect("the sequence");
    let (_, it) = s.find_item(filmcraft_project::ClipId(id)).expect("the clip");
    let src = filmcraft_render::source_size(&app.session.project, it.item).unwrap_or((s.settings.width, s.settings.height));
    let mt = it.effect_time_at(it.start);
    let m = filmcraft_render::motion_matrix(s, it, src, filmcraft_render::source_par(&app.session.project, it.item), mt);
    (m.e, m.f)
}

#[test]
fn parenting_keeps_the_clip_still_and_then_follows_the_parent() {
    let mut app = app();
    let (child, parent) = two_clips(&app);
    let before = placement(&app, child);
    app.session.execute("clip.setParent", json!({"clip": child, "parent": parent})).expect("parent the clip");
    let set = placement(&app, child);
    assert!((set.0 - before.0).abs() < 1e-6 && (set.1 - before.1).abs() < 1e-6, "parenting does not move the clip: {before:?} then {set:?}");
    let seq = app.session.state.active_sequence.unwrap();
    assert_eq!(
        app.session.project.sequence(seq).unwrap().find_item(filmcraft_project::ClipId(child)).unwrap().1.parent,
        Some(parent),
        "the project view reports the parent"
    );
    // the parent moves by (200, 100): the child goes with it by the same amount
    let (px, py) = {
        let seq = app.session.state.active_sequence.unwrap();
        let s = app.session.project.sequence(seq).unwrap();
        let m = s.find_item(filmcraft_project::ClipId(parent)).unwrap().1.effect("motion").unwrap();
        match m.param("position").unwrap().value.clone() {
            filmcraft_project::ParamValue::Vec2(v) => (v.x, v.y),
            _ => panic!("the parent has a Position"),
        }
    };
    app.session
        .execute("effects.setParam", json!({"clip": parent, "effect": "motion", "param": "position", "value": [px + 200.0, py + 100.0]}))
        .expect("move the parent");
    let moved = placement(&app, child);
    assert!((moved.0 - set.0 - 200.0).abs() < 1e-6 && (moved.1 - set.1 - 100.0).abs() < 1e-6, "the child follows: {set:?} then {moved:?}");
    // a loop is refused, and clearing the parent stops the follow
    assert!(app.session.execute("clip.setParent", json!({"clip": parent, "parent": child})).is_err(), "a loop is refused");
    app.session.execute("clip.setParent", json!({"clip": child, "parent": null})).expect("clear the parent");
    let cleared = placement(&app, child);
    assert!(
        (cleared.0 - before.0).abs() < 1e-6 && (cleared.1 - before.1).abs() < 1e-6,
        "unparenting leaves the clip where its own Motion puts it: {before:?} then {cleared:?}"
    );
}

#[test]
fn the_parent_row_is_on_the_panel_and_renders_in_both_languages() {
    let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
    for (name, language) in [("parent-panel", None), ("parent-panel-ar", Some("app.language.arabic"))] {
        let mut app = app();
        open_properties(&mut app);
        let (child, parent) = two_clips(&app);
        app.session.execute("clip.setParent", json!({"clip": child, "parent": parent})).unwrap();
        app.session.state.selection = vec![filmcraft_project::ClipId(child)];
        let mut b = Harness::builder().with_size(egui::vec2(1100.0, 1400.0)).with_max_steps(10_000);
        if dir.is_some() {
            b = b.wgpu();
        }
        let mut h = b.build_eframe(move |_cc| app);
        for _ in 0..6 {
            h.step();
        }
        if let Some(lang) = language {
            let ctx = h.ctx.clone();
            filmcraft_ui_egui::menus::invoke(h.state_mut(), &ctx, lang, json!({})).unwrap();
            for _ in 0..4 {
                h.step();
            }
        }
        let found: Vec<String> = h.state().auto.query("props.parent.").into_iter().map(|e| e.id.clone()).collect();
        assert!(found.iter().any(|id| id == &format!("props.parent.{child}")), "the Parent row is on the panel; found {found:?}");
        let Some(dir) = dir.clone() else { continue };
        for _ in 0..3 {
            h.step();
        }
        match h.render() {
            Ok(img) => {
                std::fs::create_dir_all(&dir).unwrap();
                img.save(dir.join(format!("{name}.png"))).unwrap();
                eprintln!("wrote {name}.png");
            }
            Err(e) => eprintln!("snapshot {name} skipped: {e}"),
        }
    }
}
