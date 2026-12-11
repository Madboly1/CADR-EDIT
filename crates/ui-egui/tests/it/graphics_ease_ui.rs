//! The keyframe navigator on a graphic layer's row: the arrows step between the row's keyframes,
//! the diamond adds and removes the one at the playhead, and right-clicking it sets that
//! keyframe's interpolation, the same list Effect Controls offers.

use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_project::ClipId;
use filmcraft_project::Interpolation;
use filmcraft_time::Tick;
use filmcraft_ui_egui::FilmcraftApp;
use filmcraft_ui_egui::control::ControlRequest;
use serde_json::{Value, json};

struct Driver {
    harness: Harness<'static, FilmcraftApp>,
    tx: Sender<ControlRequest>,
}

impl Driver {
    fn demo() -> Self {
        Self::demo_in(None, false)
    }

    /// The same driver, in a language and (for a snapshot) on the offscreen renderer.
    fn demo_in(language: Option<&str>, render: bool) -> Self {
        let mut session = Session::default();
        session.execute("file.openDemoProject", json!({})).expect("demo project");
        let (tx, rx) = channel();
        let mut app = FilmcraftApp::new(session).with_control(rx);
        if let Some(lang) = language {
            filmcraft_ui_egui::menus::invoke(&mut app, &egui::Context::default(), lang, json!({})).unwrap();
        }
        let mut b = Harness::builder().with_size(egui::vec2(1600.0, 1400.0)).with_max_steps(10_000);
        if render {
            b = b.wgpu();
        }
        let harness = b.build_eframe(move |_cc| app);
        let mut d = Driver { harness, tx };
        d.frames(6);
        d
    }

    /// Write the window as a PNG when `FILMCRAFT_UI_SNAPSHOT_DIR` is set.
    fn shot(&mut self, name: &str) {
        let Some(dir) = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from) else { return };
        for _ in 0..3 {
            self.frames(1);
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

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            let ctx = self.harness.ctx.clone();
            let mut raw = std::mem::take(self.harness.input_mut());
            eframe::App::raw_input_hook(self.harness.state_mut(), &ctx, &mut raw);
            *self.harness.input_mut() = raw;
            self.harness.step();
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let (req, reply) = ControlRequest::new(method, params.clone());
        self.tx.send(req).unwrap();
        for _ in 0..600 {
            self.frames(1);
            if let Ok(v) = reply.try_recv() {
                return v;
            }
        }
        panic!("no reply to {method} {params}");
    }

    fn ok(&mut self, method: &str, params: Value) -> Value {
        let v = self.call(method, params.clone());
        assert_eq!(v["ok"], json!(true), "{method} {params} failed: {v}");
        v["result"].clone()
    }

    fn exec(&mut self, command: &str, params: Value) -> Value {
        self.ok("engine.execute", json!({"command": command, "params": params}))
    }

    fn ids(&mut self, prefix: &str) -> Vec<String> {
        let v = self.ok("ui.elements", json!({"prefix": prefix}));
        v.as_array().unwrap().iter().filter_map(|e| e["id"].as_str().map(str::to_string)).collect()
    }

    /// The expression on `param` of the first layer of `clip`, as the model holds it.
    fn expr(&mut self, clip: u64, param: &str) -> Option<String> {
        let s = &self.harness.state().session;
        let (_, it) = s.active_sequence()?.find_item(ClipId(clip))?;
        // the Motion effect also has an opacity; the graphic layer's own row is the one with the formula
        it.effects.iter().filter_map(|e| e.params.get(param)).find(|p| p.expr.is_some()).and_then(|p| p.expr.clone())
    }

    /// The value `param` gives at `t` with its expression, and the keyframed value under it.
    fn values(&mut self, clip: u64, param: &str, t: Tick) -> (f64, f64) {
        let s = &self.harness.state().session;
        let (_, it) = s.active_sequence().unwrap().find_item(ClipId(clip)).unwrap();
        let p = it
            .effects
            .iter()
            .filter_map(|e| e.params.get(param))
            .find(|p| p.expr.is_some())
            .or_else(|| it.effects.iter().find_map(|e| e.params.get(param)))
            .unwrap();
        (p.value_at(t).as_f64().unwrap_or(f64::NAN), p.keyed_value_at(t).as_f64().unwrap_or(f64::NAN))
    }
}

#[test]
fn an_animated_graphic_row_gets_the_navigator_and_its_diamond_eases_the_keyframe() {
    let mut d = Driver::demo();
    d.ok("ui.set", json!({"workspace": "Captions and Graphics"}));
    let r = d.exec("graphics.newText", json!({"text": "Ease", "seconds": 4}));
    let clip = r["clip"].as_u64().unwrap();
    let t0 = clip_start(&d, clip);
    d.exec("playhead.set", json!({"seconds": t0}));
    d.frames(4);

    // a row that is not animated has no navigator
    let found = d.ids("graphics.prop.");
    assert!(!found.iter().any(|i| i == "graphics.prop.opacity.keyframe"), "no diamond before the stopwatch is on: {found:?}");

    // the stopwatch turns animation on at the playhead, and the navigator appears
    d.ok("ui.click", json!({"id": "graphics.prop.opacity.stopwatch"}));
    d.frames(3);
    let found = d.ids("graphics.prop.");
    for id in ["graphics.prop.opacity.prevKeyframe", "graphics.prop.opacity.keyframe", "graphics.prop.opacity.nextKeyframe"] {
        assert!(found.iter().any(|i| i == id), "{id} is on an animated row: {found:?}");
    }

    // right-click the diamond: the interpolation menu opens, the same rows Effect Controls has
    d.ok("ui.click", json!({"id": "graphics.prop.opacity.keyframe", "button": "right"}));
    d.frames(3);
    let menu = d.ids("graphics.keyframeMenu.");
    for key in ["clear", "linear", "bezier", "autoBezier", "continuousBezier", "hold", "easeIn", "easeOut", "easyease"] {
        let id = format!("graphics.keyframeMenu.{key}");
        assert!(menu.iter().any(|i| i == &id), "{id} is in the menu: {menu:?}");
    }
    // the stopwatch makes a smooth keyframe (auto bezier), which is what the panel has always done
    assert_eq!(interp(&d, clip, "opacity"), Some(Interpolation::AutoBezier), "a fresh keyframe is smooth");

    d.ok("ui.click", json!({"id": "graphics.keyframeMenu.bezier"}));
    d.frames(3);
    assert_eq!(interp(&d, clip, "opacity"), Some(Interpolation::Bezier), "picking Bezier sets the keyframe");

    // the diamond adds a keyframe at the playhead, and the row then interpolates between two values
    d.exec("playhead.set", json!({"seconds": t0 + 2.0}));
    d.frames(2);
    let ph = d.harness.state().session.playhead();
    assert!(
        (ph.0 as f64 / filmcraft_time::Tick::from_seconds_f64(1.0).0 as f64 - (t0 + 2.0)).abs() < 0.1,
        "the playhead moved two seconds into the clip: {ph:?}"
    );
    d.ok("ui.click", json!({"id": "graphics.prop.opacity.keyframe"}));
    d.frames(2);
    let idx = layer_index(&d, clip, "opacity");
    // the keyframe the diamond just added is the last one in the row
    let mt2 = {
        let s = &d.harness.state().session;
        let (_, it) = s.active_sequence().unwrap().find_item(ClipId(clip)).unwrap();
        it.effects[idx].params["opacity"].keyframes.iter().map(|k| k.time).max().unwrap().0
    };
    d.exec("effects.setKeyframe", json!({"clip": clip, "effect": idx, "param": "opacity", "mediaTime": mt2, "value": 0}));
    d.frames(2);
    let half = Tick::from_seconds_f64(t0 + 1.0);
    let mid = opacity_at(&d, clip, half);
    assert!(mid > 1.0 && mid < 99.0, "the row interpolates between its two keyframes: {mid}");
    assert_eq!(interp(&d, clip, "opacity"), Some(Interpolation::AutoBezier), "the keyframe the diamond added is smooth");

    // the keyframe that was eased is still eased
    let t0 = clip_start(&d, clip);
    d.exec("playhead.set", json!({"seconds": t0}));
    d.frames(2);
    assert_eq!(interp(&d, clip, "opacity"), Some(Interpolation::Bezier), "the first keyframe keeps the type the menu set");

    // one undo takes the last edit back
    d.exec("edit.undo", json!({}));
    d.frames(2);
    assert_eq!(interp(&d, clip, "opacity"), Some(Interpolation::Bezier), "undo steps back one edit");
}

/// The interpolation of the row's keyframe at the playhead.
fn interp(d: &Driver, clip: u64, param: &str) -> Option<Interpolation> {
    let s = &d.harness.state().session;
    let (_, it) = s.active_sequence()?.find_item(ClipId(clip))?;
    let p = it.effects.iter().filter_map(|e| e.params.get(param)).find(|p| p.is_animated())?;
    let mt = it.effect_time_at(s.playhead().clamp(it.start, it.end() - Tick(1)));
    p.keyframes.iter().find(|k| k.time == mt).map(|k| k.interp)
}

/// The clip's start on the timeline, in seconds.
fn clip_start(d: &Driver, clip: u64) -> f64 {
    let s = &d.harness.state().session;
    let (_, it) = s.active_sequence().unwrap().find_item(ClipId(clip)).unwrap();
    it.start.0 as f64 / filmcraft_time::Tick::from_seconds_f64(1.0).0 as f64
}

/// The index of the graphic layer's effect instance on the clip.
fn layer_index(d: &Driver, clip: u64, param: &str) -> usize {
    let s = &d.harness.state().session;
    let (_, it) = s.active_sequence().unwrap().find_item(ClipId(clip)).unwrap();
    it.effects.iter().position(|e| filmcraft_project::graphic::is_layer(e) && e.params.contains_key(param)).unwrap()
}

fn opacity_at(d: &Driver, clip: u64, t: Tick) -> f64 {
    let s = &d.harness.state().session;
    let (_, it) = s.active_sequence().unwrap().find_item(ClipId(clip)).unwrap();
    let p = it.effects.iter().filter_map(|e| e.params.get("opacity")).find(|p| p.is_animated()).unwrap();
    p.value_at(it.source_time_at(t)).as_f64().unwrap_or(f64::NAN)
}

/// The navigator and its menu as drawn, in both languages.
#[test]
fn the_navigator_and_its_menu_are_drawn_in_both_languages() {
    let render = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").is_some();
    for (name, language) in [("ease-panel", None), ("ease-panel-ar", Some("app.language.arabic"))] {
        let mut d = Driver::demo_in(language, render);
        d.ok("ui.set", json!({"workspace": "Captions and Graphics"}));
        let clip = d.exec("graphics.newText", json!({"text": "Ease", "seconds": 4}))["clip"].as_u64().unwrap();
        let t0 = clip_start(&d, clip);
        d.exec("playhead.set", json!({"seconds": t0}));
        d.frames(4);
        let idx = layer_index(&d, clip, "opacity");
        d.exec("effects.toggleAnimation", json!({"clip": clip, "effect": idx, "param": "opacity"}));
        d.frames(3);
        let ids = d.ids("graphics.prop.opacity");
        assert!(ids.iter().any(|i| i == "graphics.prop.opacity.keyframe"), "{name}: the diamond is drawn; found {ids:?}");
        d.ok("ui.click", json!({"id": "graphics.prop.opacity.keyframe", "button": "right"}));
        d.frames(3);
        let found = d.ids("graphics.keyframeMenu.");
        assert!(found.iter().any(|i| i == "graphics.keyframeMenu.bezier"), "{name}: the menu is open: {found:?}");
        d.shot(name);
    }
}
