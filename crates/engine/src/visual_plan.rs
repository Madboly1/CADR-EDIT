//! Visual plan (`visual.analyze`): Gemini reads the selected audio's transcript and proposes
//! where B-roll, images, icons, maps or AI images would strengthen the edit.
//!
//! Port of the CADR-Vision plan step (`js/visual/visualPlan.js` + `js/visual/visualValidation.js`),
//! kept faithful so results match what the user already knows from his plugin.
//!
//! Privacy rules:
//! - Nothing is sent without `confirmSend: true` for THAT call (same rule as `gemini.imageToSvg`).
//!   The one confirmed click covers the transcription upload and the plan call that follows from
//!   it; the plan call itself carries only the derived transcript text, never audio.
//! - The reply is a preview only: nothing is journaled, nothing touches the timeline. Fetching a
//!   visual and adding it are always separate explicit commands.
//! - The API key travels only in the `x-goog-api-key` header and is stripped from error strings.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use filmcraft_project::ClipId;

use crate::commands::{CommandSpec, bad, bool_p, has_seq, str_p, u64_p};
use crate::gemini::{self, TimedWord};
use crate::{EngineError, Result, Session};

type Run = fn(&mut Session, &Value) -> Result<Value>;
type Enabled = fn(&Session) -> std::result::Result<(), String>;

/// The visual types a plan item may use (same set as the CADR-Vision plugin).
pub const VISUAL_TYPES: [&str; 5] = ["STOCK_VIDEO", "STOCK_IMAGE", "ICON", "MAP", "AI_IMAGE"];

/// One possible visual approach inside an opportunity (search query or generation prompt).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisualOption {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub prompt: String,
}

/// One validated visual opportunity (a scene card in the UI).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisualItem {
    pub start: f64,
    pub end: f64,
    pub said: String,
    pub idea: String,
    pub reason: String,
    #[serde(rename = "recommendedType")]
    pub recommended_type: String,
    pub options: Vec<VisualOption>,
}

/// Normalize a type string the way the plugin does: trim, upper-case, spaces/dashes to `_`,
/// keep only the supported set.
fn normalize_visual_type(t: &str) -> String {
    let out = t.trim().to_uppercase().split(|c: char| c.is_whitespace() || c == '-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("_");
    if VISUAL_TYPES.contains(&out.as_str()) { out } else { String::new() }
}

/// `Number(value)`: accept numbers and numeric strings, else `fallback`.
fn as_num(v: &Value, fallback: f64) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(fallback),
        Value::String(s) => s.trim().parse::<f64>().unwrap_or(fallback),
        _ => fallback,
    }
}

/// `String(value).trim()`: accept strings and numbers.
fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Normalize the options of one item: valid types only, at most 4, no repeated type, every
/// option needs a query or a prompt.
fn normalize_visual_options(options: Option<&Vec<Value>>) -> Vec<VisualOption> {
    let mut out: Vec<VisualOption> = Vec::new();
    let Some(list) = options else { return out };
    for option in list {
        if out.len() >= 4 {
            break;
        }
        let kind = normalize_visual_type(&as_text(&option["type"]));
        if kind.is_empty() {
            continue;
        }
        if out.iter().any(|o| o.kind == kind) {
            continue;
        }
        let query = as_text(&option["query"]);
        let prompt = as_text(&option["prompt"]);
        if query.is_empty() && prompt.is_empty() {
            continue;
        }
        out.push(VisualOption { kind, query, prompt });
    }
    out
}

/// Validate one raw plan item into a clean [`VisualItem`] (None = drop this card). Times are
/// clamped to `[0, duration]`, reversed times are swapped, zero-length cards are dropped.
fn normalize_visual_item(item: &Value, duration: f64) -> Option<VisualItem> {
    if !item.is_object() {
        return None;
    }
    let mut start = as_num(&item["start"], 0.0).max(0.0);
    let mut end = as_num(&item["end"], start).max(0.0);
    if duration > 0.0 {
        start = start.min(duration);
        end = end.min(duration);
    }
    if end < start {
        std::mem::swap(&mut start, &mut end);
    }
    if end <= start {
        return None;
    }
    let said = as_text(&item["said"]);
    let idea = as_text(&item["idea"]);
    let reason = as_text(&item["reason"]);
    if said.is_empty() && idea.is_empty() {
        return None;
    }
    let options = normalize_visual_options(item["options"].as_array());
    if options.is_empty() {
        return None;
    }
    let mut recommended_type = normalize_visual_type(&as_text(&item["recommendedType"]));
    if recommended_type.is_empty() || !options.iter().any(|o| o.kind == recommended_type) {
        recommended_type = options[0].kind.clone();
    }
    Some(VisualItem { start, end, said, idea, reason, recommended_type, options })
}

/// Validate a parsed plan: normalize every item, drop unusable ones, remove duplicates
/// (same timing within 0.15 s and same idea), sort by start. Mirrors `validateVisualPlan`.
pub fn validate_visual_plan(plan: &Value, duration: f64) -> Vec<VisualItem> {
    let mut out: Vec<VisualItem> = Vec::new();
    let Some(list) = plan["visuals"].as_array() else { return out };
    for item in list {
        let Some(normalized) = normalize_visual_item(item, duration) else { continue };
        let duplicate = out.iter().any(|existing| {
            (existing.start - normalized.start).abs() < 0.15
                && (existing.end - normalized.end).abs() < 0.15
                && !existing.idea.is_empty()
                && !normalized.idea.is_empty()
                && existing.idea.eq_ignore_ascii_case(&normalized.idea)
        });
        if !duplicate {
            out.push(normalized);
        }
    }
    out.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// `mm:ss.ss` (minutes padded to 2, seconds fixed-2 padded to 5) like the plugin's `formatTime`.
fn format_time(seconds: f64) -> String {
    let seconds = if seconds.is_sign_negative() || !seconds.is_finite() { 0.0 } else { seconds };
    let minutes = (seconds / 60.0).floor() as u64;
    let rest = seconds % 60.0;
    format!("{minutes:02}:{rest:05.2}")
}

/// Build the visual-plan prompt from timed words (port of `buildVisualPlanPrompt`).
pub fn build_visual_plan_prompt(words: &[TimedWord]) -> String {
    let mut transcript = String::new();
    for w in words {
        let text = w.word.trim();
        if text.is_empty() {
            continue;
        }
        transcript.push_str(&format!("[{} - {}] {text}\n", format_time(w.start), format_time(w.end)));
    }
    let mut p = String::new();
    p.push_str("You are a professional documentary editor,\ncommercial editor, and visual storyteller.\n\nYour job is NOT to generate visuals.\n\nYour job is to analyze the spoken Arabic transcript\nand identify the strongest moments where adding\na B-roll / visual would improve the edit.\n\nThe editor will use your visual plan later to search\nfor stock footage, stock images, icons, maps, or\ngenerate AI images.\n\nIMPORTANT:\n\n1. Use the exact spoken words and timestamps.\n2. Do NOT invent dialogue.\n3. Do NOT create a visual for every sentence.\n4. Only return strong visual opportunities.\n5. For a video around 60 seconds, usually return\n   around 3 to 8 strong opportunities.\n6. Avoid repetitive visual ideas.\n7. Prefer visuals that communicate information,\n   location, object, event, person, concept, scale,\n   comparison, or atmosphere.\n8. Think like a professional editor, not like an AI\n   image generator.\n9. Avoid generic ideas.\n10. Every visual idea must have a clear editorial reason.\n11. Do not use gore or graphic violence.\n12. Do not generate captions or subtitles.\n13. Do not add text inside the proposed visual unless\n   it is naturally part of the scene.\n14. Keep the visual timing tightly connected to the\n   spoken words.\n15. A visual opportunity may cover several words or\n   an entire phrase when appropriate.\n\nSUPPORTED VISUAL TYPES:\n\nSTOCK_VIDEO\nSTOCK_IMAGE\nICON\nMAP\nAI_IMAGE\n\nIMPORTANT ABOUT OPTIONS:\n\nEach visual opportunity should contain several possible\nvisual approaches.\n\nThe recommendedType should be the strongest choice.\n\nReturn up to 4 options.\n\nEach option must contain:\n\ntype\nquery\nprompt\n\nFor STOCK_VIDEO:\nquery = suitable stock-footage search query.\n\nFor STOCK_IMAGE:\nquery = suitable stock-image search query.\n\nFor ICON:\nquery = description of the icon/illustration.\n\nFor MAP:\nquery = description of the geographical visual.\n\nFor AI_IMAGE:\nprompt = detailed cinematic image-generation prompt.\n\nThe \"said\" field MUST contain the exact spoken Arabic\nphrase corresponding to the visual opportunity.\n\nThe \"idea\" field should describe what the viewer should see.\n\nThe \"reason\" field should explain why this visual helps\nthe edit.\n\nTIMING RULES:\n\nstart and end MUST be based on the provided timestamps.\n\nDo not place visuals outside the transcript duration.\n\nDo not invent timestamps.\n\nRETURN JSON ONLY.\n\nDO NOT use Markdown.\nDO NOT use code fences.\nDO NOT add explanations before or after the JSON.\n\nThe JSON must have exactly this general structure:\n\n");
    p.push_str("{\n  \"visuals\": [\n    {\n      \"start\": 0.0,\n      \"end\": 3.5,\n      \"said\": \"exact Arabic phrase\",\n      \"idea\": \"what the viewer should see\",\n      \"reason\": \"why this visual strengthens the edit\",\n      \"recommendedType\": \"STOCK_VIDEO\",\n      \"options\": [\n        {\n          \"type\": \"STOCK_VIDEO\",\n          \"query\": \"search query\",\n          \"prompt\": \"\"\n        },\n        {\n          \"type\": \"STOCK_IMAGE\",\n          \"query\": \"search query\",\n          \"prompt\": \"\"\n        },\n        {\n          \"type\": \"AI_IMAGE\",\n          \"query\": \"\",\n          \"prompt\": \"detailed image generation prompt\"\n        }\n      ]\n    }\n  ]\n}\n\n");
    p.push_str("SUPPORTED TYPES ONLY:\n\nSTOCK_VIDEO\nSTOCK_IMAGE\nICON\nMAP\nAI_IMAGE\n\nHere is the timed transcript:\n\n");
    p.push_str(&transcript);
    p
}

/// Parse the plan JSON out of a model reply: strip an opening code fence, fall back to the
/// outermost brace slice (port of `parseVisualPlanJSON`).
pub fn parse_visual_plan_json(text: &str) -> Result<Value> {
    let cleaned = text.trim();
    let cleaned = if let Some(rest) = cleaned.strip_prefix("```") {
        let rest = rest.strip_prefix("json").unwrap_or(rest).trim_start_matches(['\n', '\r', ' ']);
        rest.strip_suffix("```").map(str::trim_end).unwrap_or(rest)
    } else {
        cleaned
    };
    if let Ok(v) = serde_json::from_str::<Value>(cleaned)
        && v.is_object()
    {
        return Ok(v);
    }
    let first = cleaned.find('{');
    let last = cleaned.rfind('}');
    if let (Some(f), Some(l)) = (first, last)
        && l > f
        && let Ok(v) = serde_json::from_str::<Value>(&cleaned[f..=l])
        && v.is_object()
    {
        return Ok(v);
    }
    Err(bad("visual.analyze", "Gemini returned an unreadable visual plan (not JSON)"))
}

/// The plan request body: the transcript prompt only, temperature 0.4 like the plugin.
fn build_plan_request_body(prompt: &str, use_schema: bool) -> Value {
    let mut gen_cfg = json!({ "temperature": 0.4 });
    if use_schema {
        gen_cfg["responseMimeType"] = json!("application/json");
    }
    json!({
        "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
        "generationConfig": gen_cfg,
    })
}

/// `visual.analyze {"clips":[clipId]?,"clip":clipId?,"model":str?,"confirmSend":bool}`:
/// transcribe the selected audio, then build the visual plan. Preview only, never journaled.
fn analyze_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    if bool_p(p, "confirmSend") != Some(true) {
        return Err(bad("visual.analyze", "analyzing sends the selected audio to Google; it needs `confirmSend: true` for this call"));
    }
    let model = str_p(p, "model").filter(|m| !m.trim().is_empty()).unwrap_or(&s.prefs.media_analysis.gemini_model).to_string();
    let explicit_clips: Option<Vec<ClipId>> = p
        .get("clips")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_u64).map(ClipId).collect())
        .or_else(|| u64_p(p, "clip").map(|c| vec![ClipId(c)]));

    // One confirmed click covers the audio upload and the plan call derived from it.
    let (words, audio_seconds) = gemini::transcribe_selection_words(s, explicit_clips.as_deref(), &model)?;
    if words.is_empty() {
        return Err(EngineError::Other("Gemini returned no timed words for this audio".into()));
    }
    let duration = words.iter().map(|w| w.end).fold(0.0_f64, f64::max);
    let prompt = build_visual_plan_prompt(&words);

    let api_key = gemini::require_api_key(s)?;
    let url = gemini::endpoint_url(&model)?;
    let transport = gemini::active_transport(s)?;
    let env = gemini::call_gemini_with_fallback(transport.as_ref(), &url, &api_key, |use_schema| build_plan_request_body(&prompt, use_schema))?;
    let raw_text = gemini::extract_candidate_text(&env)?;
    let plan = parse_visual_plan_json(&raw_text)?;
    let visuals = validate_visual_plan(&plan, duration);
    if visuals.is_empty() {
        return Err(EngineError::Other("Gemini returned no usable visual opportunities for this audio".into()));
    }
    Ok(json!({
        "model": model,
        "audioSeconds": audio_seconds,
        "wordCount": words.len(),
        "visuals": visuals,
    }))
}

fn spec(id: &'static str, label: &'static str, params: &'static str, enabled: Enabled, run: Run, journal: bool) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled, run, journal, named: crate::commands::NamedKeys::NONE }
}

pub fn commands() -> Vec<CommandSpec> {
    // `journal: false`: a preview query; the transcript and plan must not be recorded.
    vec![spec("visual.analyze", "Analyze Visuals (AI)", r#"{"clips":[clipId]?,"clip":clipId?,"model":str?,"confirmSend":bool}"#, has_seq, analyze_cmd, false)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use filmcraft_media::{Generator, MediaSource};
    use filmcraft_project::{ItemKind, Label, MediaClip, MediaRef, SequenceSettings, TrackKind};
    use filmcraft_time::{FrameRate, Tick, TimeRange};

    use crate::gemini::{GeminiTransport, encode_wav_pcm16};
    use crate::media_test_util::tmp_dir;
    use crate::silence::ANALYSIS_SAMPLE_RATE;

    fn word(w: &str, start: f64, end: f64) -> TimedWord {
        TimedWord { word: w.to_string(), start, end }
    }

    #[test]
    fn prompt_carries_timed_words_and_the_rules() {
        let p = build_visual_plan_prompt(&[word("أهلا", 0.1, 0.25), word("بالعالم", 65.0, 65.5)]);
        assert!(p.contains("[00:00.10 - 00:00.25] أهلا"), "{p}");
        assert!(p.contains("[01:05.00 - 01:05.50] بالعالم"), "{p}");
        for t in ["STOCK_VIDEO", "STOCK_IMAGE", "ICON", "MAP", "AI_IMAGE"] {
            assert!(p.contains(t), "{t}");
        }
        assert!(p.contains("RETURN JSON ONLY."));
    }

    #[test]
    fn plan_json_parses_fenced_and_embedded_replies() {
        let v = parse_visual_plan_json("```json\n{\"visuals\": []}\n```").unwrap();
        assert!(v["visuals"].is_array());
        let v = parse_visual_plan_json("here you go: {\"visuals\": []} done").unwrap();
        assert!(v["visuals"].is_array());
        assert!(parse_visual_plan_json("no json at all").is_err());
        assert!(parse_visual_plan_json("[1,2,3]").is_err());
    }

    #[test]
    fn validation_matches_the_plugin_rules() {
        let plan = json!({"visuals": [
            // reversed times are swapped, recommendedType falls back to the first option
            {"start": 5.0, "end": 2.0, "said": "قال كده", "idea": "city skyline", "reason": "scale",
             "recommendedType": "bogus",
             "options": [{"type": "ai image", "prompt": "cinematic skyline"}, {"type": "ICON", "query": "city"}]},
            // duplicate of the previous card (same timing, same idea)
            {"start": 2.05, "end": 5.05, "said": "قال كده", "idea": "City Skyline",
             "options": [{"type": "ICON", "query": "city"}]},
            // zero length after clamping: dropped
            {"start": 99.0, "end": 120.0, "idea": "outside",
             "options": [{"type": "ICON", "query": "x"}]},
            // no said and no idea: dropped
            {"start": 1.0, "end": 2.0, "reason": "why",
             "options": [{"type": "ICON", "query": "x"}]},
            // option types dedupe and cap at 4, empty query+prompt dropped
            {"start": 8.0, "end": 9.5, "idea": "map of cairo",
             "options": [
                {"type": "MAP", "query": "Cairo"},
                {"type": "map", "query": "Cairo again"},
                {"type": "ICON", "query": ""},
                {"type": "STOCK_IMAGE", "query": "nile"},
                {"type": "STOCK_VIDEO", "query": "nile river"},
                {"type": "AI_IMAGE", "prompt": "fifth"}
             ]}
        ]});
        let items = validate_visual_plan(&plan, 10.0);
        assert_eq!(items.len(), 2, "{items:?}");
        // sorted by start; the swapped card first
        assert_eq!((items[0].start, items[0].end), (2.0, 5.0));
        assert_eq!(items[0].recommended_type, "AI_IMAGE", "invalid recommendation falls back to first option");
        assert_eq!(items[0].said, "قال كده");
        // option rules on the map card
        let kinds: Vec<&str> = items[1].options.iter().map(|o| o.kind.as_str()).collect();
        assert_eq!(kinds, ["MAP", "STOCK_IMAGE", "STOCK_VIDEO", "AI_IMAGE"]);
    }

    #[test]
    fn out_of_range_times_clamp_to_the_transcript_duration() {
        let plan = json!({"visuals": [
            {"start": -3.0, "end": 400.0, "idea": "whole thing", "options": [{"type": "ICON", "query": "x"}]}
        ]});
        let items = validate_visual_plan(&plan, 30.0);
        assert_eq!((items[0].start, items[0].end), (0.0, 30.0));
    }

    // ---- end-to-end command with a mocked transport ----

    #[derive(Clone)]
    struct MockTransport {
        calls: Arc<Mutex<Vec<Value>>>,
        responses: Arc<Mutex<Vec<std::result::Result<(u16, String), String>>>>,
    }

    impl GeminiTransport for MockTransport {
        fn post_json(&self, _url: &str, _api_key: &str, body: &Value) -> std::result::Result<(u16, String), String> {
            self.calls.lock().unwrap().push(body.clone());
            self.responses.lock().unwrap().remove(0)
        }
    }

    fn ok_envelope(inner: &Value) -> (u16, String) {
        let env = json!({"candidates": [{"content": {"parts": [{"text": serde_json::to_string(inner).unwrap()}]}}]});
        (200, serde_json::to_string(&env).unwrap())
    }

    /// Session with a synthetic WAV clip on A1 (video on V1), like the captions tests use.
    fn session_with_wav(name: &str, seconds: f64) -> (Session, std::path::PathBuf) {
        let dir = tmp_dir(name);
        let count = (seconds * f64::from(ANALYSIS_SAMPLE_RATE)).round() as usize;
        let samples: Vec<f32> = (0..count).map(|i| 0.4 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / ANALYSIS_SAMPLE_RATE as f32).sin()).collect();
        std::fs::write(dir.join("fixture.wav"), encode_wav_pcm16(&samples, ANALYSIS_SAMPLE_RATE)).unwrap();

        let mut s = Session::default();
        let r = s.execute("file.import", json!({"paths": [dir.join("fixture.wav").to_string_lossy()]})).unwrap();
        let audio_item_id = filmcraft_project::ItemId(r["items"][0].as_u64().unwrap());
        let dur = s.project.item(audio_item_id).unwrap().duration();

        let rate = FrameRate::FPS_25;
        let dur_snapped = rate.snap(dur).max(rate.frame_duration());
        let gen_kind = Generator::BlackVideo;
        let vsrc = filmcraft_media::generators::GeneratorSource::new(gen_kind.clone(), 640, 360, rate, dur_snapped);
        let vinfo = vsrc.info().clone();

        let mut p = (*s.project).clone();
        let video_clip = MediaClip {
            media: MediaRef::Generator(gen_kind),
            info: vinfo,
            interpret: Default::default(),
            mark_in: None,
            mark_out: None,
            markers: vec![],
            offline: false,
            proxy: None,
            identity: None,
        };
        let video_item_id = p.add_item("Camera 1", Label::Iris, ItemKind::Media(Box::new(video_clip)), None);
        let seq_id = p.new_sequence("Edit 1", SequenceSettings { width: 640, height: 360, frame_rate: rate, ..Default::default() }, 1, 1, None);
        let range = TimeRange::new(Tick::ZERO, dur_snapped);
        let mut vi = p.make_track_item(video_item_id, TrackKind::Video, Tick::ZERO, range, rate).unwrap();
        let mut ai = p.make_track_item(audio_item_id, TrackKind::Audio, Tick::ZERO, range, rate).unwrap();
        let link = p.next_id;
        p.next_id += 1;
        vi.link = Some(link);
        ai.link = Some(link);
        let v_id = vi.id;
        let q = p.sequence_mut(seq_id).unwrap();
        q.video_tracks[0].items.push(vi);
        q.audio_tracks[0].items.push(ai);
        q.check().unwrap();
        s.project = Arc::new(p);
        s.state.active_sequence = Some(seq_id);
        s.state.selection = vec![v_id];
        (s, dir)
    }

    fn captions_payload() -> Value {
        json!({
            "lines": [{"text": "أهلا بكم في كادر", "start": 0.0, "end": 1.0}],
            "words": [
                {"word": "أهلا", "start": 0.0, "end": 0.3},
                {"word": "بكم", "start": 0.3, "end": 0.55},
                {"word": "في", "start": 0.55, "end": 0.7},
                {"word": "كادر", "start": 0.7, "end": 1.0}
            ]
        })
    }

    fn plan_payload() -> Value {
        json!({"visuals": [{
            "start": 0.0, "end": 1.0, "said": "أهلا بكم", "idea": "studio lights", "reason": "sets the scene",
            "recommendedType": "ICON",
            "options": [{"type": "ICON", "query": "studio light"}, {"type": "AI_IMAGE", "prompt": "cinematic studio"}]
        }]})
    }

    #[test]
    fn analyze_sends_audio_once_then_transcript_text_only() {
        let (mut s, dir) = session_with_wav("visual-analyze", 2.0);
        s.execute("gemini.setApiKey", json!({"key": "AIzaSy-MOCK-ONLY-KEY-0001"})).unwrap();

        // No consent: refused before any network call.
        let transport = MockTransport { calls: Arc::new(Mutex::new(vec![])), responses: Arc::new(Mutex::new(vec![])) };
        s.gemini_transport = Some(Arc::new(transport.clone()));
        assert!(s.execute("visual.analyze", json!({})).is_err());
        assert!(transport.calls.lock().unwrap().is_empty(), "nothing is sent without confirmSend");

        let transport = MockTransport {
            calls: Arc::new(Mutex::new(vec![])),
            responses: Arc::new(Mutex::new(vec![Ok(ok_envelope(&captions_payload())), Ok(ok_envelope(&plan_payload()))])),
        };
        s.gemini_transport = Some(Arc::new(transport.clone()));
        // The fixture's `file.import` is journaled; the analysis must not add a single entry.
        let journal_before = s.journal.len();
        let v = s.execute("visual.analyze", json!({"confirmSend": true})).unwrap();

        let calls = transport.calls.lock().unwrap();
        assert_eq!(calls.len(), 2, "one transcription call + one plan call");
        let audio_carried =
            calls[0]["contents"][0]["parts"].as_array().unwrap().iter().any(|p| p["inline_data"]["data"].as_str().is_some_and(|d| !d.is_empty()));
        assert!(audio_carried, "first call carries the audio");
        let plan_text = calls[1]["contents"][0]["parts"][0]["text"].as_str().unwrap();
        assert!(plan_text.contains("أهلا"), "second call carries only the transcript text");
        assert!(calls[1]["contents"][0]["parts"][0].get("inline_data").is_none(), "no audio in the plan call");
        assert_eq!(calls[1]["generationConfig"]["temperature"], 0.4);

        let visuals = v["visuals"].as_array().unwrap();
        assert_eq!(visuals.len(), 1);
        assert_eq!(visuals[0]["recommendedType"], "ICON");
        assert_eq!(s.journal.len(), journal_before, "analysis previews are never journaled");
        drop(calls);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn analyze_surfaces_an_empty_plan_as_an_error() {
        let (mut s, dir) = session_with_wav("visual-analyze-empty", 2.0);
        s.execute("gemini.setApiKey", json!({"key": "AIzaSy-MOCK-ONLY-KEY-0001"})).unwrap();
        let transport = MockTransport {
            calls: Arc::new(Mutex::new(vec![])),
            responses: Arc::new(Mutex::new(vec![Ok(ok_envelope(&captions_payload())), Ok(ok_envelope(&json!({"visuals": []})))])),
        };
        s.gemini_transport = Some(Arc::new(transport));
        let e = s.execute("visual.analyze", json!({"confirmSend": true})).unwrap_err().to_string();
        assert!(e.contains("no usable visual opportunities"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_key_never_appears_in_errors() {
        let (mut s, dir) = session_with_wav("visual-analyze-key", 2.0);
        s.execute("gemini.setApiKey", json!({"key": "AIzaSy-MOCK-ONLY-KEY-0001"})).unwrap();
        let transport = MockTransport {
            calls: Arc::new(Mutex::new(vec![])),
            responses: Arc::new(Mutex::new(vec![Err("request failed for key AIzaSy-MOCK-ONLY-KEY-0001".into())])),
        };
        s.gemini_transport = Some(Arc::new(transport));
        let e = s.execute("visual.analyze", json!({"confirmSend": true})).unwrap_err().to_string();
        assert!(!e.contains("AIzaSy-MOCK-ONLY-KEY-0001"), "{e}");
        assert!(e.contains("[REDACTED]"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
