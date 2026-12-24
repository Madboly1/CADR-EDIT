//! Headless UI tests for the Image to editable shapes (AI) dialog: choosing or having an image
//! never sends it, sending needs the per-image tick, the result is a preview first, and adding
//! layers is a separate undoable step. A mock transport stands in for Google: no real call.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_engine::gemini::GeminiTransport;
use filmcraft_ui_egui::FilmcraftApp;
use filmcraft_ui_egui::control::ControlRequest;
use serde_json::{Value, json};

struct MockTransport {
    calls: Mutex<usize>,
    reply: String,
}

impl GeminiTransport for MockTransport {
    fn post_json(&self, _url: &str, _api_key: &str, _body: &Value) -> Result<(u16, String), String> {
        *self.calls.lock().unwrap() += 1;
        Ok((200, self.reply.clone()))
    }
}

const SVG: &str = "<svg viewBox=\"0 0 100 100\"><rect x=\"5\" y=\"5\" width=\"30\" height=\"30\" fill=\"#ff0000\"/><circle cx=\"60\" cy=\"60\" r=\"20\" fill=\"#0000ff\"/></svg>";

fn setup() -> (Driver, Arc<MockTransport>, std::path::PathBuf) {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("cadr-ui-imgsvg-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let img = dir.join("pic.png");
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    bytes.extend_from_slice(&[0u8; 64]);
    std::fs::write(&img, bytes).unwrap();
    let env = json!({"candidates": [{"content": {"parts": [{"text": SVG}]}}]});
    let transport = Arc::new(MockTransport { calls: Mutex::new(0), reply: env.to_string() });
    let mut s = Session::default();
    s.secrets.set_dir(dir.clone());
    s.execute("gemini.setApiKey", json!({"key": "AIzaSy-MOCK-UI-KEY"})).unwrap();
    s.execute("file.newSequence", json!({"name": "T", "fps": 24, "width": 200, "height": 200, "video": 2, "audio": 1})).unwrap();
    s.gemini_transport = Some(transport.clone());
    let mut d = Driver::from_session(s);
    {
        let st = &mut d.harness.state_mut().ui.image_svg;
        st.open = true;
        st.path = img.to_string_lossy().into_owned();
    }
    d.frames(3);
    (d, transport, dir)
}

struct Driver {
    harness: Harness<'static, FilmcraftApp>,
    tx: Sender<ControlRequest>,
}

impl Driver {
    fn from_session(session: Session) -> Self {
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

    fn ok(&mut self, method: &str, params: Value) -> Value {
        let (req, reply) = ControlRequest::new(method, params.clone());
        self.tx.send(req).unwrap();
        for _ in 0..600 {
            self.frames(1);
            if let Ok(v) = reply.try_recv() {
                assert_eq!(v["ok"], json!(true), "{method} {params} failed: {v}");
                return v["result"].clone();
            }
        }
        panic!("no reply to {method} {params}");
    }

    fn ids(&mut self, prefix: &str) -> Vec<String> {
        let v = self.ok("ui.elements", json!({"prefix": prefix}));
        v.as_array().unwrap().iter().filter_map(|e| e["id"].as_str().map(str::to_string)).collect()
    }
}

fn clip_count(d: &Driver) -> usize {
    let q = d.harness.state().session.active_sequence().unwrap();
    q.video_tracks.iter().map(|t| t.items.len()).sum()
}

#[test]
fn a_chosen_image_alone_sends_nothing() {
    let (mut d, transport, dir) = setup();
    d.frames(5);
    assert!(d.ids("imagesvg.").contains(&"imagesvg.send".to_string()));
    assert_eq!(*transport.calls.lock().unwrap(), 0, "nothing may be sent before the per-image click");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn send_previews_first_then_add_is_a_separate_undoable_step() {
    let (mut d, transport, dir) = setup();
    d.ok("ui.click", json!({"id": "imagesvg.understand"}));
    d.frames(2);
    d.ok("ui.click", json!({"id": "imagesvg.send"}));
    d.frames(3);
    assert_eq!(*transport.calls.lock().unwrap(), 1);
    assert_eq!(clip_count(&d), 0, "the preview must not add anything");
    assert!(d.ids("imagesvg.").contains(&"imagesvg.add".to_string()));
    assert!(!d.harness.state().ui.image_svg.understood, "consent is for one send only");
    d.ok("ui.click", json!({"id": "imagesvg.add"}));
    d.frames(3);
    assert_eq!(clip_count(&d), 1);
    assert_eq!(*transport.calls.lock().unwrap(), 1, "adding must not call Google again");
    d.harness.state_mut().session.execute("edit.undo", json!({})).unwrap();
    assert_eq!(clip_count(&d), 0);
    let _ = std::fs::remove_dir_all(&dir);
}
