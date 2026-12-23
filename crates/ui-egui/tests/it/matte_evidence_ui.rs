//! Subject/background separation inside the app: a real photo goes in through `matte.preview` and
//! `matte.splitSubject`, the base clip and the subject layer land on the timeline, and the Program
//! monitor draws the composite. Set `FILMCRAFT_UI_SNAPSHOT_DIR=<dir>` to render the states to PNGs
//! (the UI snapshots workflow does, and prints them); without it the test still asserts the result.
//!
//! The photo is a 480-pixel-wide JPEG carried here as base64 so the fixture needs no binary file.
//! `matte.download` fetches the 4.6 MB model on first use; a runner with no network skips the
//! renders with a line on stderr rather than failing, because the model is not part of the repo.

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

    /// Switch the interface language the way the user does, through the menu command.
    fn set_language(&mut self, id: &str) {
        let ctx = self.harness.ctx.clone();
        filmcraft_ui_egui::menus::invoke(self.harness.state_mut(), &ctx, id, json!({})).unwrap();
        self.frames(4);
    }

    /// Automation ids under `prefix`, in draw order.
    fn ids(&mut self, prefix: &str) -> Vec<String> {
        let v = self.ok("ui.elements", json!({"prefix": prefix}));
        v.as_array().map(|a| a.iter().filter_map(|e| e["id"].as_str().map(str::to_string)).collect()).unwrap_or_default()
    }

    /// Offscreen render of the window to `<dir>/<name>.png` when a snapshot directory is set.
    fn snapshot(&mut self, name: &str) {
        let Some(dir) = self.snapshots.clone() else { return };
        self.frames(2);
        let img = match self.harness.render() {
            Ok(i) => i,
            Err(e) => {
                eprintln!("snapshot {name} skipped: {e}");
                return;
            }
        };
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.png"));
        img.save(&path).unwrap();
        eprintln!("snapshot: {}", path.display());
    }
}

/// A 480-pixel-wide phone photo, base64 of a JPEG.
const PHOTO_B64: &str = "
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
1fPZVh7hbRZHcpkn/9k=";

fn photo_bytes() -> Vec<u8> {
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits = 0;
    for c in PHOTO_B64.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

fn photo_path() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("filmcraft-matte-evidence");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("matte-photo.jpg");
    std::fs::write(&path, photo_bytes()).unwrap();
    path
}

/// A project with one empty sequence, ready for the two clips.
fn session_with_sequence() -> Session {
    let mut s = Session::default();
    s.execute("file.newProject", json!({"name": "Subject separation"})).expect("project");
    s.execute("file.newSequence", json!({"name": "Subject", "width": 1280, "height": 720, "fps": 24})).expect("sequence");
    s
}

/// The photo goes through the model, and the app shows the base clip with the subject layer above
/// it: the Program monitor draws the composite, and the timeline carries both clips.
#[test]
fn selection_visuals_subject_separation_puts_two_layers_on_the_timeline() {
    let mut s = session_with_sequence();
    let photo = photo_path().to_string_lossy().to_string();
    if let Err(e) = s.execute("matte.download", json!({})) {
        eprintln!("matte model unavailable, skipping the render: {e}");
        return;
    }
    let preview = s.execute("matte.preview", json!({"path": photo})).expect("preview");
    eprintln!("matte.preview: coverage={} ms={}", preview["coverage"], preview["ms"]);
    assert!(preview["ms"].is_number(), "the preview reports how long it took: {preview}");
    let cover = preview["coverage"].as_f64().expect("coverage");
    assert!((0.02..=0.95).contains(&cover), "the photo has one subject, not the whole frame: {cover}");

    let split = s.execute("matte.splitSubject", json!({"path": photo})).expect("split");
    eprintln!("matte.splitSubject: quality={} coverage={} ms={}", split["quality"], split["coverage"], split["ms"]);
    let base = split["baseClips"].as_array().cloned().unwrap_or_default();
    let layer = split["subjectClips"].as_array().cloned().unwrap_or_default();
    assert!(!base.is_empty(), "the base clip is on the timeline: {split}");
    assert!(!layer.is_empty(), "the subject layer is on the timeline: {split}");
    assert_ne!(base[0], layer[0], "the two are separate clips: {split}");

    let mut d = Driver::with(s);
    d.ok("ui.menu.invoke", json!({"id": "mode.edit"}));
    d.frames(6);
    d.snapshot("matte-two-layers-window");
}

/// Settings ▸ Media Analysis & Transcription carries the model choice, the fast model is the one
/// selected out of the box, and the row is drawn in the dialog.
#[test]
fn selection_visuals_settings_offer_the_subject_cut_out_model() {
    let mut s = Session::default();
    let schema = s.execute("prefs.schema", json!({"category": "mediaAnalysis"})).expect("prefs.schema");
    let cats = schema["categories"].as_array().cloned().unwrap_or_default();
    assert_eq!(cats.len(), 1, "{schema}");
    let field = cats[0]["fields"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .find(|f| f["key"] == json!("mediaAnalysis.matteQuality"))
        .unwrap_or_else(|| panic!("the model choice is in the schema: {schema}"));
    assert_eq!(field["value"], json!("u2netp"), "the fast model is the default: {field}");
    assert_eq!(field["wired"], json!(true), "the engine acts on it: {field}");

    let mut d = Driver::with(s);
    d.ok("ui.menu.invoke", json!({"id": "app.settings.mediaAnalysis"}));
    d.frames(6);
    let row = d.ok("ui.elements", json!({"prefix": "settings.mediaAnalysis.matteQuality"}));
    let rows = row.as_array().cloned().unwrap_or_default();
    assert!(!rows.is_empty(), "the row is drawn in the dialog: {row}");
    d.snapshot("matte-settings-model-row");
}

/// The dialog in the app: the clip properties header opens it, it shows the photo it will cut, and
/// it offers to put the two layers on the timeline only after a preview has run. Closing leaves the
/// timeline exactly as it was.
#[test]
fn selection_visuals_the_subject_dialog_asks_before_it_touches_the_timeline() {
    let mut s = session_with_sequence();
    let photo = photo_path().to_string_lossy().to_string();
    if let Err(e) = s.execute("matte.download", json!({})) {
        eprintln!("matte model unavailable, skipping the render: {e}");
        return;
    }
    let split = s.execute("matte.splitSubject", json!({"path": photo})).expect("split");
    let clip = split["baseClips"][0].as_u64().unwrap_or_else(|| panic!("a clip to select: {split}"));

    let mut d = Driver::with(s);
    d.ok("ui.menu.invoke", json!({"id": "mode.edit"}));
    d.ok("ui.panel.show", json!({"panel": "Properties"}));
    d.frames(6);
    let at = d.ok("ui.timeline.locate", json!({"clip": clip}));
    d.ok("ui.click", json!({"x": at["x"], "y": at["y"]}));
    d.frames(4);
    let selection = d.ok("ui.inspect", json!({}))["selection"].clone();
    assert!(selection.as_array().is_some_and(|a| !a.is_empty()), "the clip is selected so the properties panel shows it: {selection}");

    d.ok("ui.click", json!({"id": "matte.open"}));
    d.frames(4);
    let ids = d.ids("matte.");
    assert!(ids.iter().any(|i| i == "matte.dialog"), "the header button opens the dialog: {ids:?}");
    assert!(!ids.iter().any(|i| i == "matte.apply"), "no apply before a preview: {ids:?}");
    d.snapshot("matte-dialog");

    // the photo the user picked in the file dialog: choosing it runs nothing
    d.harness.state_mut().ui.matte.path = photo.clone();
    d.frames(2);
    d.ok("ui.click", json!({"id": "matte.preview"}));
    d.frames(6);
    let ids = d.ids("matte.");
    assert!(ids.iter().any(|i| i == "matte.apply"), "the preview offers the two layers: {ids:?}");
    let drawn = d.ok("ui.elements", json!({"prefix": "matte."})).to_string();
    assert!(drawn.contains('%'), "the dialog reports the share of the frame: {drawn}");
    d.snapshot("matte-dialog-preview");

    d.ok("ui.click", json!({"id": "matte.close"}));
    d.frames(4);
    let ids = d.ids("matte.");
    assert!(!ids.iter().any(|i| i == "matte.dialog"), "close takes the dialog away: {ids:?}");
    assert_eq!(d.ok("ui.inspect", json!({}))["selection"], selection, "closing changes nothing on the timeline");
}

/// The dialog as the user first meets it, with no model on disk: the clip properties header opens
/// it, it names the photo it will cut, and there is nothing to press that changes the timeline yet.
/// This one needs no download, so the UI snapshots workflow can always render it.
#[test]
fn selection_visuals_the_subject_dialog_opens_from_the_clip_header() {
    let mut s = session_with_sequence();
    let item =
        s.execute("file.newColorMatte", json!({"color": "#2a2a2a", "seconds": 5.0})).expect("matte")["item"].as_u64().unwrap_or_else(|| panic!("a bin item"));
    let clip = s.execute("timeline.place", json!({"item": item, "track": "V1", "time": 0, "insert": true})).expect("place")["clips"][0]
        .as_u64()
        .unwrap_or_else(|| panic!("a clip on the timeline"));

    let mut d = Driver::with(s);
    d.ok("ui.menu.invoke", json!({"id": "mode.edit"}));
    d.ok("ui.panel.show", json!({"panel": "Properties"}));
    d.frames(6);
    let at = d.ok("ui.timeline.locate", json!({"clip": clip}));
    d.ok("ui.click", json!({"x": at["x"], "y": at["y"]}));
    d.frames(4);
    let selection = d.ok("ui.inspect", json!({}))["selection"].clone();
    assert!(selection.as_array().is_some_and(|a| !a.is_empty()), "the clip is selected: {selection}");

    d.ok("ui.click", json!({"id": "matte.open"}));
    d.frames(4);
    let ids = d.ids("matte.");
    assert!(ids.iter().any(|i| i == "matte.dialog"), "the header button opens the dialog: {ids:?}");
    assert!(!ids.iter().any(|i| i == "matte.apply"), "nothing offers to change the timeline yet: {ids:?}");
    assert!(ids.iter().any(|i| i == "matte.choose"), "the dialog offers to choose a photo: {ids:?}");

    d.harness.state_mut().ui.matte.path = photo_path().to_string_lossy().to_string();
    d.frames(3);
    d.snapshot("matte-dialog");

    // the same dialog in Arabic: he reads the interface in Arabic, so the strings have to be there
    d.set_language("app.language.arabic");
    d.frames(4);
    let ids = d.ids("matte.");
    assert!(ids.iter().any(|i| i == "matte.dialog"), "the dialog stays open when the language changes: {ids:?}");
    let drawn = d.ok("ui.elements", json!({"prefix": "matte."})).to_string();
    assert!(drawn.contains("اختار صورة…"), "the dialog is drawn in Arabic: {drawn}");
    d.snapshot("matte-dialog-ar");

    d.ok("ui.click", json!({"id": "matte.close"}));
    d.frames(4);
    let ids = d.ids("matte.");
    assert!(!ids.iter().any(|i| i == "matte.dialog"), "close takes the dialog away: {ids:?}");
    assert_eq!(d.ok("ui.inspect", json!({}))["selection"], selection, "closing changes nothing on the timeline");
}
