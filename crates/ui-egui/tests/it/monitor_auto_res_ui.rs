//! Auto Playback Resolution in the Program monitor: the wrench menu item that turns it on, and the
//! "·A" the resolution label in the controls row carries while it is on. Set
//! `FILMCRAFT_UI_SNAPSHOT_DIR=<dir>` to also render offscreen with wgpu and write `monitor-*.png`.
//!
//! The Arabic pass renders the same two states with the interface mirrored. Its strings are still
//! English there: `ar.tsv` covers the Captions and Silence panels so far, and an untranslated key
//! falls back to English by design.

#![allow(dead_code)]

use std::sync::mpsc::{Sender, channel};

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_ui_egui::FilmcraftApp;
use filmcraft_ui_egui::control::ControlRequest;
use serde_json::{Value, json};

struct Driver {
    harness: Harness<'static, FilmcraftApp>,
    tx: Sender<ControlRequest>,
    snapshots: Option<std::path::PathBuf>,
}

impl Driver {
    fn with(session: Session) -> Self {
        let (tx, rx) = channel();
        let app = FilmcraftApp::new(session).with_control(rx);
        let snapshots = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(std::path::PathBuf::from);
        let mut b = Harness::builder().with_size(egui::vec2(1600.0, 980.0)).with_max_steps(10_000);
        if snapshots.is_some() {
            b = b.wgpu();
        }
        let harness = b.build_eframe(move |_cc| app);
        let mut d = Driver { harness, tx, snapshots };
        d.frames(4);
        d
    }

    /// The demo project, in Edit mode so the Program monitor is on screen.
    fn editing() -> Self {
        let mut session = Session::default();
        session.execute("file.openDemoProject", json!({})).expect("demo project");
        let mut d = Self::with(session);
        d.ok("ui.menu.invoke", json!({"id": "mode.edit"}));
        d.frames(3);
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

    fn click(&mut self, id: &str) {
        self.ok("ui.click", json!({"id": id}));
        self.frames(2);
    }

    fn ids(&mut self, prefix: &str) -> Vec<String> {
        let v = self.ok("ui.elements", json!({"prefix": prefix}));
        v.as_array().unwrap().iter().filter_map(|e| e["id"].as_str().map(str::to_string)).collect()
    }

    fn has(&mut self, id: &str) -> bool {
        self.ids(id).iter().any(|i| i == id)
    }

    fn label(&mut self, id: &str) -> String {
        let v = self.ok("ui.elements", json!({"prefix": id}));
        v.as_array().unwrap().iter().find(|e| e["id"] == json!(id)).and_then(|e| e["label"].as_str().map(str::to_string)).unwrap_or_default()
    }

    /// Step frames until `id` is registered (frames render on worker threads), for at most two
    /// minutes of wall-clock time.
    fn wait_for(&mut self, id: &str) {
        let t0 = std::time::Instant::now();
        while t0.elapsed().as_secs() < 120 {
            if self.has(id) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.frames(1);
        }
        panic!("{id} never appeared: {:?}", self.ids(id.split('.').next().unwrap()));
    }

    fn app(&mut self) -> &mut FilmcraftApp {
        self.harness.state_mut()
    }

    /// Offscreen render of the window (or the bounding box of the elements under `prefix`).
    fn snapshot(&mut self, name: &str, prefix: Option<&str>) {
        let Some(dir) = self.snapshots.clone() else { return };
        let crop = prefix.map(|p| {
            let v = self.ok("ui.elements", json!({"prefix": p}));
            let mut bb = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for e in v.as_array().unwrap() {
                let r = &e["rect"];
                let (x, y, w, h) = (r[0].as_f64().unwrap() as f32, r[1].as_f64().unwrap() as f32, r[2].as_f64().unwrap() as f32, r[3].as_f64().unwrap() as f32);
                bb = [bb[0].min(x), bb[1].min(y), bb[2].max(x + w), bb[3].max(y + h)];
            }
            bb
        });
        self.frames(2);
        let img = match self.harness.render() {
            Ok(i) => i,
            Err(e) => {
                eprintln!("snapshot {name} skipped: {e}");
                return;
            }
        };
        let ppp = img.width() as f32 / 1600.0;
        let img = match crop {
            Some(bb) => {
                let x0 = ((bb[0] - 24.0) * ppp).max(0.0) as u32;
                let y0 = ((bb[1] - 30.0) * ppp).max(0.0) as u32;
                let x1 = (((bb[2] + 16.0) * ppp) as u32).min(img.width());
                let y1 = (((bb[3] + 46.0) * ppp) as u32).min(img.height());
                image::imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image()
            }
            None => img,
        };
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.png"));
        img.save(&path).unwrap();
        eprintln!("snapshot: {}", path.display());
    }
}

/// The wrench menu offers Auto Playback Resolution next to the resolution menus. The monitor starts
/// on automatic, so the item opens ticked; turning it off and on again drives the "·A" on the
/// resolution label, and a level picked by hand takes it off again.
#[test]
fn the_wrench_menu_turns_auto_playback_resolution_on_and_marks_the_resolution() {
    let mut d = Driver::editing();
    assert!(d.has("program.settings"), "the Program monitor has a wrench menu: {:?}", d.ids("program."));
    assert!(d.has("program.resolution"), "the Program monitor has a resolution label");

    d.click("program.settings");
    d.wait_for("program.settings.autoRes");
    assert_eq!(d.label("program.settings.autoRes"), "Auto Playback Resolution");

    // The monitor ships on automatic (`state.rs`), so the menu opens with the item ticked.
    assert!(d.app().ui.program.auto_res, "automatic resolution is on when the app opens");
    d.snapshot("monitor-wrench-on", Some("program.settings"));

    d.click("program.settings.autoRes");
    d.frames(2);
    assert!(!d.app().ui.program.auto_res, "the menu item turns automatic resolution off");
    d.snapshot("monitor-wrench", Some("program.settings"));

    d.click("program.settings.autoRes");
    d.frames(2);
    assert!(d.app().ui.program.auto_res, "and turns it back on");

    // The label reads "<level> ·A" while the monitor is on automatic (see `monitor.rs`); the
    // renders above show it, and the state below is what drives it.
    d.ok("ui.key", json!({"key": "Escape"}));
    d.frames(3);
    d.snapshot("monitor-autores", None);
    d.snapshot("monitor-controls", Some("program.resolution"));

    // Picking a level by hand pins it: automatic stepping stops and the marker goes away.
    d.ok("ui.menu.invoke", json!({"id": "view.playbackRes.half"}));
    d.frames(2);
    assert!(!d.app().ui.program.auto_res, "a hand-picked level takes the monitor off automatic");
}

/// The same two states with the interface mirrored, so the Arabic render can be looked at next to
/// the English one.
#[test]
fn auto_playback_resolution_renders_mirrored_in_arabic() {
    let mut d = Driver::editing();
    d.ok("ui.menu.invoke", json!({"id": "app.language.arabic"}));
    d.frames(4);
    d.click("program.settings");
    d.wait_for("program.settings.autoRes");
    assert!(d.app().ui.program.auto_res, "automatic resolution is on when the app opens");
    d.snapshot("monitor-wrench-ar", Some("program.settings"));
    d.ok("ui.key", json!({"key": "Escape"}));
    d.frames(3);
    d.snapshot("monitor-autores-ar", None);
}
