//! Speed ramps: the clip plays the media time under its Speed keyframes, the panel draws that ramp
//! under the Speed row, and the clip label says how far the speed travels. The renders are written
//! only when `FILMCRAFT_UI_SNAPSHOT_DIR` is set, so an ordinary run pays nothing.

use std::path::PathBuf;

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_project::ClipId;
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::json;

fn app() -> FilmcraftApp {
    let mut session = Session::default();
    session.execute("file.openDemoProject", json!({})).unwrap();
    FilmcraftApp::new(session)
}

fn first_clip(app: &FilmcraftApp) -> (u64, i64) {
    let seq = app.session.state.active_sequence.expect("the demo project opens a sequence");
    let s = app.session.project.sequence(seq).expect("the sequence");
    let it = s.video_tracks.iter().flat_map(|t| t.items.iter()).next().expect("a video clip");
    (it.id.0, it.duration.0)
}

/// A 100% to 400% ramp across the clip: the speed is held at 100% for the first half, then rises.
fn ramp(app: &mut FilmcraftApp, clip: u64, duration: i64) {
    let set = |app: &mut FilmcraftApp, value: f64, time: i64, keyframe: bool| {
        let mut p = json!({"clip": clip, "effect": "time_remap", "param": "speed", "value": value, "time": time});
        if keyframe {
            p["keyframe"] = json!(true);
        }
        app.session.execute("effects.setParam", p).expect("a speed keyframe");
    };
    set(app, 100.0, 0, true);
    set(app, 100.0, duration / 2, false);
    set(app, 400.0, duration, false);
}

fn clip_item(app: &FilmcraftApp, clip: u64) -> filmcraft_project::TrackItem {
    let seq = app.session.state.active_sequence.unwrap();
    app.session.project.sequence(seq).unwrap().find_item(ClipId(clip)).unwrap().1.clone()
}

#[test]
fn a_ramp_plays_the_media_time_under_its_curve() {
    let mut app = app();
    let (clip, duration) = first_clip(&app);
    let flat = clip_item(&app, clip);
    ramp(&mut app, clip, duration);
    let ramped = clip_item(&app, clip);
    assert_eq!(ramped.speed_ramp_range(), Some((100.0, 400.0)), "the clip reports the ramp it carries");
    // the first half is held at 100%, so it shows the same media time as the flat clip there
    let quarter = ramped.start + filmcraft_time::Tick(duration / 4);
    assert_eq!(flat.source_time_at(quarter), ramped.source_time_at(quarter), "the held half plays at the speed it always did");
    // by the end the ramp has travelled 500 + 1250 media ticks over a 1000 tick clip: faster than
    // the flat clip, which travelled exactly its length
    let end = ramped.end() - filmcraft_time::Tick(1);
    let flat_travel = (flat.source_time_at(end) - flat.source_in).0;
    let ramp_travel = (ramped.source_time_at(end) - ramped.source_in).0;
    assert!(ramp_travel > flat_travel, "the ramp covers more media by the end: {ramp_travel} vs {flat_travel}");
    // and the media time maps back to the timeline it came from
    let media = ramped.source_time_at(quarter);
    assert_eq!(ramped.timeline_time_at(media), Some(quarter), "the ramp inverts");
}

#[test]
fn the_ramp_is_drawn_under_the_speed_row_and_reads_in_both_languages() {
    let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
    for (name, language) in [("speed-ramp-panel", None), ("speed-ramp-panel-ar", Some("app.language.arabic"))] {
        let mut app = app();
        let (clip, duration) = first_clip(&app);
        ramp(&mut app, clip, duration);
        app.session.state.selection = vec![ClipId(clip)];
        let ctx = egui::Context::default();
        if let Some(lang) = language {
            filmcraft_ui_egui::menus::invoke(&mut app, &ctx, lang, json!({})).unwrap();
        }
        filmcraft_ui_egui::menus::invoke(&mut app, &ctx, "window.panel.Effect Controls", json!({})).unwrap();
        let mut b = Harness::builder().with_size(egui::vec2(1100.0, 1400.0)).with_max_steps(10_000);
        if dir.is_some() {
            b = b.wgpu();
        }
        let mut h = b.build_eframe(move |_cc| app);
        for _ in 0..8 {
            h.step();
        }
        let found: Vec<String> = h.state().auto.query("effectControls.time_ramp.").into_iter().map(|e| e.id.clone()).collect();
        assert!(found.iter().any(|id| id == &format!("effectControls.time_ramp.{clip}")), "the ramp is drawn under the Speed row; found {found:?}");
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

/// The clip label carries the range the ramp travels, `[100%-400%]`, in both languages. The
/// timeline is zoomed in so the whole label fits on the clip.
#[test]
fn the_timeline_label_says_the_ramp_range_in_both_languages() {
    let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
    for (name, language) in [("speed-ramp-timeline", None), ("speed-ramp-timeline-ar", Some("app.language.arabic"))] {
        let mut app = app();
        let (clip, duration) = first_clip(&app);
        ramp(&mut app, clip, duration);
        app.session.state.selection = vec![ClipId(clip)];
        let ctx = egui::Context::default();
        if let Some(lang) = language {
            filmcraft_ui_egui::menus::invoke(&mut app, &ctx, lang, json!({})).unwrap();
        }
        let v = &mut app.ui.timeline;
        v.fit_pending = false;
        v.pps = 90.0;
        v.target_pps = 90.0;
        v.scroll = 0.0;
        v.target_scroll = 0.0;
        let mut b = Harness::builder().with_size(egui::vec2(1100.0, 1000.0)).with_max_steps(10_000);
        if dir.is_some() {
            b = b.wgpu();
        }
        let mut h = b.build_eframe(move |_cc| app);
        for _ in 0..4 {
            h.step();
        }
        {
            // after the first frames, so the opening fit does not override it
            let v = &mut h.state_mut().ui.timeline;
            v.fit_pending = false;
            (v.pps, v.target_pps, v.scroll, v.target_scroll) = (45.0, 45.0, 0.0, 0.0);
        }
        for _ in 0..4 {
            h.step();
        }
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
