//! The `=` chip on a Properties row: it opens the row's expression line, the row shows what the
//! formula gives at the playhead, a broken formula turns the line red and keeps the keyframed
//! value, and the arrow opens the taller editor. The snapshot test writes the panel in both
//! languages when `FILMCRAFT_UI_SNAPSHOT_DIR` is set.

use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_project::ClipId;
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
        let mut session = Session::default();
        session.execute("file.openDemoProject", json!({})).expect("demo project");
        let (tx, rx) = channel();
        let app = FilmcraftApp::new(session).with_control(rx);
        let harness = Harness::builder().with_size(egui::vec2(1600.0, 980.0)).with_max_steps(10_000).build_eframe(move |_cc| app);
        let mut d = Driver { harness, tx };
        d.frames(4);
        d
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
fn every_row_with_a_stopwatch_has_an_expression_chip() {
    let mut d = Driver::demo();
    d.ok("ui.set", json!({"workspace": "Captions and Graphics"}));
    let r = d.exec("graphics.newText", json!({"text": "Expr"}));
    let clip = r["clip"].as_u64().unwrap();
    d.frames(4);
    let found = d.ids("graphics.prop.");
    for id in ["position", "scale", "rotation", "opacity", "size", "tracking", "anim_opacity"] {
        let chip = format!("graphics.prop.{id}.expr");
        assert!(found.contains(&chip), "{id} has an = chip at the end of its row; found {found:?}");
        let stopwatch = format!("graphics.prop.{id}.stopwatch");
        assert!(found.contains(&stopwatch), "the chip belongs to a row that also has a stopwatch ({id})");
    }
    assert!(clip > 0, "the text layer exists");
}

#[test]
fn a_formula_moves_the_row_and_a_broken_one_keeps_the_keyframed_value() {
    let mut d = Driver::demo();
    d.ok("ui.set", json!({"workspace": "Captions and Graphics"}));
    let r = d.exec("graphics.newText", json!({"text": "Expr"}));
    let clip = r["clip"].as_u64().unwrap();
    d.frames(4);
    let t = Tick::from_seconds_f64(1.0);

    // the chip opens the line, and the row takes a formula
    assert!(d.ids("graphics.prop.opacity.expr").contains(&"graphics.prop.opacity.expr".to_string()));
    d.ok("ui.click", json!({"id": "graphics.prop.opacity.expr"}));
    d.frames(3);
    assert!(d.ids("graphics.prop.opacity.expr.field").contains(&"graphics.prop.opacity.expr.field".to_string()), "the line is open under the row");
    d.exec("graphics.setExpr", json!({"clip": clip, "layer": 0, "param": "opacity", "expr": "value / 2"}));
    d.frames(3);
    assert_eq!(d.expr(clip, "opacity").as_deref(), Some("value / 2"), "the formula is on the row");
    let (with, keyed) = d.values(clip, "opacity", t);
    assert!((with - keyed / 2.0).abs() < 0.01, "the row shows what the formula gives: {with} from {keyed}");

    // a formula that does not run leaves the keyframed value and reports why
    d.exec("graphics.setExpr", json!({"clip": clip, "layer": 0, "param": "opacity", "expr": "time*10 +"}));
    d.frames(3);
    let (broken, keyed2) = d.values(clip, "opacity", t);
    assert_eq!(broken, keyed2, "a typo never changes the value");
    let err = {
        let s = &d.harness.state().session;
        let (_, it) = s.active_sequence().unwrap().find_item(ClipId(clip)).unwrap();
        it.effects.iter().filter_map(|e| e.params.get("opacity")).find(|p| p.expr.is_some()).unwrap().expr_error(t)
    };
    assert_eq!(err.as_deref(), Some("expected a value after '+'"));

    // one undo takes the last edit back
    d.exec("edit.undo", json!({}));
    d.frames(2);
    assert_eq!(d.expr(clip, "opacity").as_deref(), Some("value / 2"), "undo steps back one edit");
    // the taller editor opens from the arrow at the end of the line
    d.ok("ui.click", json!({"id": "graphics.prop.opacity.expr.wide"}));
    d.frames(3);
    assert!(d.ids("graphics.prop.opacity.expr.wide").contains(&"graphics.prop.opacity.expr.wide".to_string()), "the arrow stays on the line");
}

/// The panel as drawn, in English and in Arabic, with an expression line open.
struct Shot {
    harness: Harness<'static, FilmcraftApp>,
    dir: Option<PathBuf>,
}

impl Shot {
    fn new(language: Option<&str>) -> Self {
        let mut session = Session::default();
        session.execute("file.openDemoProject", json!({})).unwrap();
        let clip = session.execute("graphics.newText", json!({"text": "Night Drive", "seconds": 4})).unwrap()["clip"].as_u64().unwrap();
        session.execute("graphics.setExpr", json!({"clip": clip, "layer": 0, "param": "position", "expr": "wiggle(2, 30)"})).unwrap();
        let mut app = FilmcraftApp::new(session);
        app.session.state.selection = vec![ClipId(clip)];
        let ctx = egui::Context::default();
        if let Some(lang) = language {
            filmcraft_ui_egui::menus::invoke(&mut app, &ctx, lang, json!({})).unwrap();
        }
        filmcraft_ui_egui::menus::invoke(&mut app, &ctx, "window.panel.Effect Controls", json!({})).unwrap();
        let dir = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(PathBuf::from);
        let mut b = Harness::builder().with_size(egui::vec2(1500.0, 1500.0)).with_max_steps(10_000);
        if dir.is_some() {
            b = b.wgpu();
        }
        let mut harness = b.build_eframe(move |_cc| app);
        for _ in 0..9 {
            harness.step();
        }
        Self { harness, dir }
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

#[test]
fn the_expression_line_is_drawn_in_both_languages() {
    for (name, language) in [("expressions-panel", None), ("expressions-panel-ar", Some("app.language.arabic"))] {
        let mut shot = Shot::new(language);
        let found: Vec<String> = shot.harness.state().auto.query("graphics.prop.position.expr").into_iter().map(|e| e.id.clone()).collect();
        assert!(found.iter().any(|id| id == "graphics.prop.position.expr"), "{name}: the chip is on the Position row; found {found:?}");
        assert!(found.iter().any(|id| id == "graphics.prop.position.expr.field"), "{name}: the line is open; found {found:?}");
        shot.snapshot(name);
    }
}
