//! Image to editable SVG shapes with the user's own Gemini key (`gemini.imageToSvg`).
//!
//! Privacy rules, all enforced here and covered by tests:
//! - The image is sent only when the caller passes `confirmSend: true` for THAT call. There is no
//!   stored consent, and picking or dropping a file never reaches this command by itself.
//! - Only the image bytes and a short fixed instruction (plus the user's optional note) are sent.
//!   Nothing from the project is included.
//! - The key comes from the user's own key store (the same one the captions feature uses). There
//!   is no embedded key, and the key is never logged or put in the journal.
//! - The model's reply is untrusted text: only the first `<svg>` element is cut out and it goes
//!   through the whitelist parser in `filmcraft_text::svg`. Nothing is executed or fetched.
//! - The command only returns a preview. Adding layers to the project is a separate step.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, bool_p, str_p};
use crate::gemini::{active_transport, call_gemini_with_fallback, endpoint_url, extract_candidate_text, require_api_key, strip_code_fences};
use crate::svg_import::svg_to_layers;
use crate::{EngineError, Result, Session};

/// Largest image file accepted (bytes). Larger images are refused before anything is sent.
pub const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;
/// Longest optional user note (characters).
const MAX_NOTE_CHARS: usize = 400;

const PROMPT: &str = "Redraw this image as a simple flat SVG made of closed filled shapes. \
Reply with ONLY one <svg> element, no markdown and no explanation. Use a viewBox. \
Use only <path>, <rect>, <circle>, <ellipse>, <polygon> with fill colours. \
Do not use text, images, filters, gradients, scripts, links or styles.";

/// The image type from its first bytes, as a MIME type, or `None` for anything else.
pub fn sniff_image_mime(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// The request body: one text part and one inline image part. Nothing else.
pub fn build_request_body(image: &[u8], mime: &str, note: &str) -> Value {
    let mut text = PROMPT.to_string();
    let note = note.trim();
    if !note.is_empty() {
        text.push_str("\nUser note: ");
        text.push_str(&note.chars().take(MAX_NOTE_CHARS).collect::<String>());
    }
    json!({
        "contents": [{
            "parts": [
                { "text": text },
                { "inline_data": { "mime_type": mime, "data": B64.encode(image) } }
            ]
        }],
        "generationConfig": { "temperature": 0.2 },
    })
}

/// Cut the first `<svg ...>...</svg>` out of a model reply (which may carry fences or chatter).
pub fn extract_svg(reply: &str) -> Option<&str> {
    let s = strip_code_fences(reply);
    let lower = s.to_ascii_lowercase();
    let start = lower.find("<svg")?;
    let end = lower.rfind("</svg>")? + "</svg>".len();
    (end > start).then(|| &s[start..end])
}

fn image_to_svg_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    // Consent first: nothing is read, keyed or sent without an explicit yes for this call.
    if bool_p(p, "confirmSend") != Some(true) {
        return Err(bad("gemini.imageToSvg", "sending an image to Google needs `confirmSend: true` for this image"));
    }
    let path = str_p(p, "path").filter(|x| !x.trim().is_empty()).ok_or_else(|| bad("gemini.imageToSvg", "`path` is required"))?;
    let meta = std::fs::metadata(path).map_err(|e| EngineError::Other(format!("cannot read image: {e}")))?;
    if meta.len() as usize > MAX_IMAGE_BYTES {
        return Err(EngineError::Other(format!("image is larger than {} MB; nothing was sent", MAX_IMAGE_BYTES / 1024 / 1024)));
    }
    let bytes = std::fs::read(path).map_err(|e| EngineError::Other(format!("cannot read image: {e}")))?;
    let mime = sniff_image_mime(&bytes).ok_or_else(|| EngineError::Other("only PNG, JPEG or WebP images are supported; nothing was sent".into()))?;
    let api_key = require_api_key(s)?;
    let model = str_p(p, "model").filter(|m| !m.trim().is_empty()).unwrap_or(&s.prefs.media_analysis.gemini_model).to_string();
    let url = endpoint_url(&model)?;
    let note = str_p(p, "instruction").unwrap_or("");
    let transport = active_transport(s)?;
    let env = call_gemini_with_fallback(transport.as_ref(), &url, &api_key, |_| build_request_body(&bytes, mime, note))?;
    let reply = extract_candidate_text(&env)?;
    let svg = extract_svg(&reply).ok_or_else(|| EngineError::Other("Gemini did not return an SVG".into()))?;
    let doc = filmcraft_text::svg::parse(svg).map_err(|e| EngineError::Other(format!("Gemini's SVG was not usable: {e}")))?;
    let built = svg_to_layers(&doc, (doc.width, doc.height));
    Ok(json!({
        "model": model,
        "svg": svg,
        "width": doc.width,
        "height": doc.height,
        "shapes": built.layers.len(),
        "skipped": built.skipped,
    }))
}

pub fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "gemini.imageToSvg",
        label: "Image to Editable Shapes (Gemini)",
        menu: &[],
        shortcut: None,
        params: r#"{"path":str,"confirmSend":bool,"instruction":str?,"model":str?}"#,
        enabled: always,
        run: image_to_svg_cmd,
        // never journal: the call carries a file path and the response carries model output
        journal: false,
        named: crate::commands::NamedKeys::NONE,
    }]
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};

    use super::*;
    use crate::gemini::GeminiTransport;
    use crate::media_test_util::tmp_dir;

    struct Mock {
        calls: Mutex<Vec<Value>>,
        reply: (u16, String),
    }
    impl GeminiTransport for Mock {
        fn post_json(&self, _url: &str, _key: &str, body: &Value) -> std::result::Result<(u16, String), String> {
            self.calls.lock().unwrap().push(body.clone());
            Ok(self.reply.clone())
        }
    }

    fn reply_with(text: &str) -> (u16, String) {
        (200, json!({"candidates":[{"content":{"parts":[{"text": text}]}}]}).to_string())
    }

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];

    fn session(reply: (u16, String), with_key: bool) -> (Session, Arc<Mock>, String) {
        let dir = tmp_dir("img2svg");
        let img = dir.join("a.png");
        std::fs::write(&img, PNG).unwrap();
        let mut s = Session::default();
        if with_key {
            s.execute("gemini.setApiKey", json!({"key": "AIzaSy-MOCK-ONLY-KEY-0002"})).unwrap();
        }
        let m = Arc::new(Mock { calls: Mutex::new(Vec::new()), reply });
        s.gemini_transport = Some(m.clone());
        (s, m, img.to_string_lossy().to_string())
    }

    #[test]
    fn nothing_is_sent_without_confirm_send_for_this_call() {
        let (mut s, m, img) = session(reply_with("<svg/>"), true);
        assert!(s.execute("gemini.imageToSvg", json!({"path": img})).is_err());
        assert!(s.execute("gemini.imageToSvg", json!({"path": img, "confirmSend": false})).is_err());
        assert!(m.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn nothing_is_sent_without_a_user_key_or_for_non_images() {
        let (mut s, m, img) = session(reply_with("<svg/>"), false);
        assert!(s.execute("gemini.imageToSvg", json!({"path": img, "confirmSend": true})).is_err());
        let (mut s2, m2, _) = session(reply_with("<svg/>"), true);
        let dir = tmp_dir("img2svg-txt");
        let txt = dir.join("a.txt");
        std::fs::write(&txt, b"hello").unwrap();
        assert!(s2.execute("gemini.imageToSvg", json!({"path": txt.to_string_lossy(), "confirmSend": true})).is_err());
        assert!(m.calls.lock().unwrap().is_empty() && m2.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn request_has_only_the_prompt_the_note_and_the_image() {
        let svg = "<svg viewBox=\"0 0 10 10\"><rect x=\"1\" y=\"1\" width=\"4\" height=\"4\" fill=\"#ff0000\"/></svg>";
        let (mut s, m, img) = session(reply_with(&format!("```svg\n{svg}\n```")), true);
        let r = s.execute("gemini.imageToSvg", json!({"path": img, "confirmSend": true, "instruction": "max 3 colours"})).unwrap();
        assert_eq!((r["shapes"].as_u64(), r["skipped"].as_u64()), (Some(1), Some(0)));
        let calls = m.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        let parts = calls[0]["contents"][0]["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts[0]["text"].as_str().unwrap().contains("max 3 colours"));
        assert_eq!(parts[1]["inline_data"]["mime_type"], "image/png");
        let sent = calls[0].to_string();
        assert!(!sent.contains("AIzaSy"), "the key must never be in the body");
    }

    #[test]
    fn unsafe_or_missing_svg_in_the_reply_is_rejected() {
        let (mut s, _m, img) = session(reply_with("sorry, I cannot do that"), true);
        assert!(s.execute("gemini.imageToSvg", json!({"path": img, "confirmSend": true})).is_err());
        let (mut s2, _m2, img2) = session(reply_with("<svg viewBox=\"0 0 10 10\"><script>alert(1)</script></svg>"), true);
        let r = s2.execute("gemini.imageToSvg", json!({"path": img2, "confirmSend": true}));
        // either refused outright or parsed with no shapes; never executed
        if let Ok(v) = r {
            assert_eq!(v["shapes"].as_u64(), Some(0));
        }
    }

    #[test]
    fn mime_is_sniffed_from_bytes_not_the_name() {
        assert_eq!(sniff_image_mime(PNG), Some("image/png"));
        assert_eq!(sniff_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff_image_mime(b"RIFFxxxxWEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff_image_mime(b"<svg/>"), None);
    }
}
