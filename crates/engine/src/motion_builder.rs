//! The Gemini-assisted motion tool: prompt building, the audio path and recipe materialization.
//!
//! Two ways in. By hand, free of any paid API: the user describes a scene, the app hands him a
//! prepared prompt ([`build_prompt`]) to paste into an external Gemini conversation, and the reply
//! he pastes back is a declarative [`MotionRecipe`](crate::motion_recipe) - data, never code. Or
//! with his own Gemini key and his explicit yes for that one call: the audio of the clip he selects
//! goes to Google together with the prompt, the speech in it is what the scene animates, and the
//! recipe comes back into the app. The look comes from a style preset (plain text, nothing sent) or
//! from a reference picture he chooses. [`from_recipe`] turns a validated recipe into a **new sequence** holding one graphic clip
//! per layer on its own video track (back to front), every animation a real keyframe the user can
//! inspect and edit afterwards. The user's current edit is never touched.
//!
//! Every value was already bounded by the recipe validator; this builder still never panics and
//! skips anything inconsistent instead of applying it half-way.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use filmcraft_geom::Vec2;
use filmcraft_project::keyframe::Keyframe;
use filmcraft_project::{ClipId, EffectInstance, Param, ParamValue, SequenceSettings, TrackKind, graphic};
use filmcraft_time::{FrameRate, TICKS_PER_SECOND, Tick, TimeRange};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, bool_p, clip_p, str_p};
use crate::gemini::{active_transport, call_gemini_with_fallback, encode_wav_pcm16, endpoint_url, extract_candidate_text, require_api_key, strip_code_fences};
use crate::image_to_svg::{MAX_IMAGE_BYTES, sniff_image_mime};
use crate::motion_recipe::{AnimParam, KeyValue, LayerKind, MotionRecipe, ParamTrack, RecipeLayer, parse_recipe};
use crate::silence::{ANALYSIS_SAMPLE_RATE, extract_timeline_audio};
use crate::{EngineError, Result, Session};

type Run = fn(&mut Session, &Value) -> Result<Value>;

fn spec(id: &'static str, label: &'static str, params: &'static str, run: Run) -> CommandSpec {
    // No menu path: the command is agent/automation-only until the tool's UI is approved.
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: true, named: crate::commands::NamedKeys::NONE }
}
fn query(id: &'static str, label: &'static str, params: &'static str, run: Run) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false, named: crate::commands::NamedKeys::NONE }
}

/// The motion tool's commands: build the Gemini prompt, and materialize a pasted reply.
pub fn commands() -> Vec<CommandSpec> {
    vec![
        query(
            "motion.prompt",
            "Build Motion Prompt",
            r#"{"description":str (the scene, any language),"reference":str? (one line about the optional reference image),"referencePath":str? (an image Gemini describes for the prompt, needs confirmSend),"confirmSend":bool?,"width":px?,"height":px?,"fps":rate?}"#,
            motion_prompt,
        ),
        query(
            "motion.describeReference",
            "Describe Motion Reference Image (Gemini)",
            r#"{"path":str,"confirmSend":bool,"instruction":str?,"model":str?}"#,
            motion_describe_reference,
        ),
        query("motion.styles", "Motion Style Presets", r#"{}"#, motion_styles),
        query(
            "motion.recipe",
            "Motion Recipe From the Selection's Audio (Gemini)",
            r#"{"clip":id? or `selectedClip`:bool or `clips`:[id],"description":str?,"style":str?,"confirmSend":bool,"model":str?}"#,
            motion_recipe,
        ),
        spec(
            "motion.fromRecipe",
            "Build Motion Template From Recipe",
            r#"{"reply":str (Gemini's JSON reply),"name":str? (clip or sequence name),"clip":id? or `selectedClip`:bool (land the scene over that selection at its length)}"#,
            motion_from_recipe,
        ),
    ]
}

fn motion_prompt(s: &mut Session, p: &Value) -> Result<Value> {
    let description = str_p(p, "description").ok_or_else(|| bad("motion.prompt", "need `description`"))?;
    if description.trim().is_empty() {
        return Err(bad("motion.prompt", "`description` is empty"));
    }
    // The description is checked first so an image is never sent for a prompt that cannot be built.
    let described = str_p(p, "referencePath").filter(|x| !x.trim().is_empty()).map(|path| describe_reference(s, path, p)).transpose()?;
    let style = style_line("motion.prompt", p)?;
    let reference = described.as_deref().or_else(|| str_p(p, "reference"));
    let width = crate::commands::f64_p(p, "width").unwrap_or(1080.0) as u32;
    let height = crate::commands::f64_p(p, "height").unwrap_or(1920.0) as u32;
    let fps = crate::commands::f64_p(p, "fps").unwrap_or(30.0);
    let spec = PromptSpec { description, style: style.as_deref(), reference, canvas: (width, height, fps), seconds: None, audio: false };
    let mut out = json!({"prompt": build_prompt(&spec)});
    if let Some(d) = &described {
        out["reference"] = json!(d);
    }
    Ok(out)
}

/// Longest description of a reference image kept (characters).
const MAX_REFERENCE_CHARS: usize = 1200;

const DESCRIBE_PROMPT: &str = "Describe this reference image for a motion designer who will rebuild it as an animated scene. \
Reply in plain prose, at most 120 words, with no markdown: the layout, the main elements from back to front, \
the colours, the style (flat, glass, glow, gradient) and any text visible in it.";

/// The request body: one text part and one inline image part. Nothing else.
pub fn build_describe_body(image: &[u8], mime: &str, note: &str) -> Value {
    let mut text = DESCRIBE_PROMPT.to_string();
    let note = note.trim();
    if !note.is_empty() {
        text.push_str("\nUser note: ");
        text.push_str(&note.chars().take(400).collect::<String>());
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

/// One line of plain text from a model reply: fences and line breaks removed, length capped.
fn clean_description(reply: &str) -> String {
    let flat = strip_code_fences(reply).split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(MAX_REFERENCE_CHARS).collect()
}

/// Send the reference image to the user's own Gemini key and return its description. Only with
/// `confirmSend: true` for this call: nothing is read, keyed or sent without an explicit yes, and
/// only the image, one fixed instruction and the user's optional note leave the machine.
fn describe_reference(s: &Session, path: &str, p: &Value) -> Result<String> {
    const CMD: &str = "motion.describeReference";
    if bool_p(p, "confirmSend") != Some(true) {
        return Err(bad(CMD, "sending the reference image to Google needs `confirmSend: true` for this image"));
    }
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
    let env = call_gemini_with_fallback(transport.as_ref(), &url, &api_key, |_| build_describe_body(&bytes, mime, note))?;
    let description = clean_description(&extract_candidate_text(&env)?);
    if description.is_empty() {
        return Err(EngineError::Other("Gemini returned no description of the image".into()));
    }
    Ok(description)
}

fn motion_describe_reference(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_p(p, "path").filter(|x| !x.trim().is_empty()).ok_or_else(|| bad("motion.describeReference", "`path` is required"))?;
    let description = describe_reference(s, path, p)?;
    Ok(json!({"description": description}))
}

fn motion_from_recipe(s: &mut Session, p: &Value) -> Result<Value> {
    let reply = str_p(p, "reply").ok_or_else(|| bad("motion.fromRecipe", "need `reply`"))?;
    let name = str_p(p, "name");
    // With a selection the scene lands on this timeline, over that clip and exactly as long as it.
    if let Some((_, start, dur)) = selection_window(s, "motion.fromRecipe", p)? {
        return place_scene_on_selection(s, reply, start, dur, name);
    }
    from_recipe(s, reply, name)
}

/// The style presets: plain text that goes into the prompt. No network, no key, nothing leaves the
/// machine for this path. `(id, name, what it means)`.
pub const STYLES: [(&str, &str, &str); 6] = [
    ("glass", "Glass cards", "dark background, translucent cards, orange glow, soft shadows"),
    ("flat", "Flat bold", "solid colours, big type, hard edges, no gradients"),
    ("neon", "Neon glow", "dark background, neon outlines, soft bloom"),
    ("paper", "Paper cut", "layered flat shapes with small drop shadows"),
    ("white", "Minimal white", "white background, thin lines, black type"),
    ("kinetic", "Kinetic type", "big animated words, tight tracking, fast cuts"),
];

/// The prompt line for the style in `p`, or `None` when none was picked. An unknown id is refused
/// instead of quietly building a prompt without the look the user asked for.
fn style_line(cmd: &str, p: &Value) -> Result<Option<String>> {
    let Some(id) = str_p(p, "style").filter(|x| !x.trim().is_empty()) else { return Ok(None) };
    let id = id.trim().to_ascii_lowercase();
    STYLES.iter().find(|(k, _, _)| *k == id).map(|(_, name, note)| Some(format!("Style: {name} - {note}."))).ok_or_else(|| {
        let known = STYLES.iter().map(|(k, _, _)| *k).collect::<Vec<_>>().join(", ");
        bad(cmd, format!("unknown style `{id}`; use one of {known}"))
    })
}

fn motion_styles(_s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(json!({"styles": STYLES.iter().map(|(id, name, note)| json!({"id": id, "name": name, "note": note})).collect::<Vec<_>>()}))
}

/// The clips a call names: `clips`, else `clip`, else the selection when `selectedClip` is true.
/// `None` when the call names nothing, so a plain prompt or a new-sequence build stays possible.
fn selection_window(s: &Session, cmd: &str, p: &Value) -> Result<Option<(Vec<ClipId>, Tick, Tick)>> {
    let mut clips: Vec<ClipId> = p.get("clips").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(ClipId).collect()).unwrap_or_default();
    if clips.is_empty() {
        clips = clip_p(p, "clip").into_iter().collect();
    }
    if clips.is_empty() {
        if bool_p(p, "selectedClip") != Some(true) {
            return Ok(None);
        }
        clips = s.state.selection.clone();
        if clips.is_empty() {
            return Err(bad(cmd, "select a clip on the timeline first"));
        }
    }
    let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let mut window: Option<(Tick, Tick)> = None;
    for c in &clips {
        let (_, it) = q.find_item(*c).ok_or_else(|| bad(cmd, "that clip is not in the open sequence"))?;
        window = Some(match window {
            None => (it.start, it.end()),
            Some((a, b)) => (a.min(it.start), b.max(it.end())),
        });
    }
    let (start, end) = window.ok_or_else(|| bad(cmd, "select a clip on the timeline first"))?;
    if end <= start {
        return Err(bad(cmd, "the selected clip has no length"));
    }
    Ok(Some((clips, start, end - start)))
}

/// The one-call path: the audio of the selected clip goes to the user's own Gemini key together
/// with the prompt, so the model hears what is being said and answers with the recipe. Only the
/// selection's audio leaves the machine, never the video, and only with `confirmSend: true` for
/// this call.
fn motion_recipe(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "motion.recipe";
    if bool_p(p, "confirmSend") != Some(true) {
        return Err(bad(CMD, "sending the selection's audio to Google needs `confirmSend: true` for this call"));
    }
    let (clips, start, dur) = selection_window(s, CMD, p)?.ok_or_else(|| bad(CMD, "select the clip whose audio should be sent"))?;
    let style = style_line(CMD, p)?;
    let (width, height, fps) = {
        let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
        (q.settings.width, q.settings.height, q.settings.frame_rate.as_f64())
    };
    let seconds = dur.0 as f64 / TICKS_PER_SECOND as f64;
    // The audio of exactly that selection, mixed to one mono WAV.
    let spans = extract_timeline_audio(s, Some(&clips), ANALYSIS_SAMPLE_RATE)?;
    let mut mono = Vec::new();
    for span in &spans {
        mono.extend_from_slice(&span.samples);
    }
    if mono.is_empty() {
        return Err(EngineError::Other("the selected clip has no audio to send".into()));
    }
    let wav = encode_wav_pcm16(&mono, ANALYSIS_SAMPLE_RATE);
    let audio_b64 = B64.encode(&wav);
    if audio_b64.len() >= MAX_INLINE_AUDIO_BASE64 {
        return Err(EngineError::Other(format!("the selection's audio ({seconds:.1} s) is too long to send in one request; select a shorter clip")));
    }
    let description = str_p(p, "description").unwrap_or("").trim().to_string();
    let spec = PromptSpec {
        description: &description,
        style: style.as_deref(),
        reference: str_p(p, "reference"),
        canvas: (width, height, fps),
        seconds: Some(seconds),
        audio: true,
    };
    let prompt = build_prompt(&spec);
    let api_key = require_api_key(s)?;
    let model = str_p(p, "model").filter(|m| !m.trim().is_empty()).unwrap_or(&s.prefs.media_analysis.gemini_model).to_string();
    let url = endpoint_url(&model)?;
    let transport = active_transport(s)?;
    let env = call_gemini_with_fallback(transport.as_ref(), &url, &api_key, |_| build_audio_prompt_body(&prompt, &audio_b64))?;
    let reply = extract_candidate_text(&env)?;
    Ok(json!({
        "model": model,
        "prompt": prompt,
        "reply": reply,
        "audio": {"seconds": seconds, "clips": clips.iter().map(|c| c.0).collect::<Vec<_>>(), "start": start.0, "duration": dur.0},
    }))
}

/// Gemini's inline request limit for one upload.
const MAX_INLINE_AUDIO_BASE64: usize = 19 * 1024 * 1024;

/// The request body for the audio path: the prompt and one WAV. Nothing else.
pub fn build_audio_prompt_body(prompt: &str, audio_base64: &str) -> Value {
    json!({
        "contents": [{
            "parts": [
                { "text": prompt },
                { "inline_data": { "mime_type": "audio/wav", "data": audio_base64 } }
            ]
        }],
        "generationConfig": { "temperature": 0.4 },
    })
}

/// Land a recipe on the current timeline over the selection: one graphic clip, every layer inside
/// it, exactly as long as the selection was. The recipe's own timeline is scaled onto that window,
/// so a five second selection is a five second scene whatever the model returned.
fn place_scene_on_selection(s: &mut Session, reply: &str, start: Tick, dur: Tick, name: Option<&str>) -> Result<Value> {
    const CMD: &str = "motion.fromRecipe";
    let mut recipe = parse_recipe(reply).map_err(|e| EngineError::Other(e.to_string()))?;
    let (width, height, rate) = {
        let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
        (q.settings.width, q.settings.height, q.settings.frame_rate)
    };
    let recipe_ticks = rate.snap(Tick::from_seconds_f64(recipe.canvas.duration)).max(rate.frame_duration());
    let factor = dur.0 as f64 / recipe_ticks.0.max(1) as f64;
    // The scene is built in the sequence's own frame, not the model's guess at it.
    recipe.canvas.width = width;
    recipe.canvas.height = height;
    recipe.canvas.fps = rate.as_f64();
    recipe.canvas.duration = dur.0 as f64 / TICKS_PER_SECOND as f64;
    let mut layers = Vec::new();
    for (mut fx, rlayer) in build_layers(&recipe) {
        let at = Tick(((rate.snap(Tick::from_seconds_f64(rlayer.start)).0 as f64) * factor).round() as i64);
        scale_layer_keys(&mut fx, at, factor, rate);
        layers.push(fx);
    }
    let animated = layers.iter().filter(|fx| fx.params.values().any(|pr| pr.keyframes.len() > 1)).count();
    let label = name.map(str::to_string).or_else(|| recipe.name.clone()).unwrap_or_else(|| "Motion Scene".to_string());
    let placement = json!({"time": start.0});
    let count = layers.len();
    let clip = crate::graphics::place_video_clip(s, CMD, &label, &placement, "Motion Scene", layers, move |pr, (w, h, rate)| {
        (crate::graphics::graphic_source(pr, w, h, rate), dur)
    })?;
    Ok(json!({
        "clip": clip.0,
        "name": label,
        "start": start.0,
        "duration": dur.0,
        "layers": count,
        "animated": animated,
    }))
}

/// Move one layer's keyframes onto the selection's timeline: `at` is where the layer starts inside
/// the scene, `factor` maps the recipe's own seconds onto the selection's length.
fn scale_layer_keys(fx: &mut EffectInstance, at: Tick, factor: f64, rate: FrameRate) {
    for param in fx.params.values_mut() {
        for kf in &mut param.keyframes {
            kf.time = rate.snap(Tick(at.0 + (kf.time.0 as f64 * factor).round() as i64));
        }
    }
}

/// What a prompt needs: the scene, the look, the frame and, on the audio path, the exact length
/// and the fact that the selection's speech is attached.
#[derive(Clone, Copy)]
pub struct PromptSpec<'a> {
    pub description: &'a str,
    /// The style preset line, plain text; nothing leaves the machine for it.
    pub style: Option<&'a str>,
    /// A one-line, in-words note about the reference image the user attaches in that conversation;
    /// the image itself never reaches Kadr.
    pub reference: Option<&'a str>,
    pub canvas: (u32, u32, f64),
    /// The exact length the scene must be, when it has to match a selection.
    pub seconds: Option<f64>,
    /// True when the audio of the selection is attached to the request.
    pub audio: bool,
}

/// The prepared prompt for the external Gemini conversation.
pub fn build_prompt(spec: &PromptSpec) -> String {
    let PromptSpec { description, style, reference, canvas, seconds, audio } = *spec;
    let (width, height, fps) = canvas;
    let mut out = String::with_capacity(4096);
    out.push_str(
        "You are a motion-graphics designer for a video editor. The user will describe a scene; \
         answer with ONE ```json code block and nothing else - no prose, no explanation. The JSON \
         must follow this exact motion-recipe format (version 1):\n\n",
    );
    out.push_str(
        "{\n\
         \x20 \"version\": 1,\n\
         \x20 \"name\": \"short scene name\",\n\
         \x20 \"canvas\": { \"width\": W, \"height\": H, \"fps\": F, \"duration\": seconds },\n\
         \x20 \"layers\": [ Layer, ... ]   // 1 to 32, first = furthest back\n\
         }\n\n",
    );
    out.push_str(
        "Layer (common fields):\n\
         \x20 \"kind\": \"text\" | \"shape\" | \"solid\" | \"image\"   (required)\n\
         \x20 \"name\": string (optional), \"start\": seconds (default 0), \"duration\": seconds \
         (default: to the end)\n\
         \x20 \"position\": [x, y] canvas pixels (default: center), \"scale\": 0..10 (default 1), \
         \"rotation\": degrees (default 0), \"opacity\": 0..1 (default 1)\n\
         \x20 \"animate\": [ { \"param\": P, \"keys\": [ { \"time\": seconds-from-layer-start, \
         \"value\": V, \"easing\": E } ] } ]   // optional, up to 8 params, 1-64 keys each, \
         strictly increasing times within the layer's duration\n\n",
    );
    out.push_str(
        "By kind:\n\
         \x20 text: \"text\" (required), \"font\", \"font_size\" 8..500 (default 96), \"color\" \
         [r,g,b,a], \"tracking\" -500..1000. Animatable: position, scale, rotation, opacity, \
         fontSize, tracking, fill.\n\
         \x20 shape: \"shape\" \"rect\"|\"ellipse\" (default rect), \"size\" [w,h] pixels \
         (required), \"fill\" [r,g,b,a]. Animatable: position, scale, rotation, opacity, fill.\n\
         \x20 solid: full-frame background color, \"fill\" [r,g,b,a]. Animatable: opacity, fill. \
         A solid does not move.\n\
         \x20 image: a slot the user fills with his own picture: \"label\" (required, a short \
         name), \"size\" [w,h] (default: whole canvas). Animatable: position, scale, rotation, \
         opacity. NEVER invent URLs or file paths.\n\n",
    );
    out.push_str(
        "Values: position is [x,y]; fill/color is [r,g,b,a] with 0..1 channels; everything else \
         is a single number. Easing E is \"linear\" (default), \"hold\", \"easeIn\", \"easeOut\", \
         \"bezier\", \"autoBezier\" or \"continuousBezier\" - it describes the segment LEAVING \
         that key. Text may be Arabic or English. Keep the scene readable: few large elements, \
         strong contrast, entrances with easeOut, exits with easeIn.\n\n",
    );
    match seconds {
        Some(n) => out.push_str(&format!(
            "Canvas for this scene: {width} x {height} at {fps} fps. The scene is exactly {n:.1} seconds long \
             (\"duration\": {n:.1}) because it lands over a {n:.1} second clip: fill the whole length and do not \
             shorten it.\n\n"
        )),
        None => out.push_str(&format!("Canvas for this scene: {width} x {height} at {fps} fps. Pick a duration of 3 to 8 seconds.\n\n")),
    }
    if let Some(line) = style {
        out.push_str(line);
        out.push_str("\n\n");
    }
    if let Some(note) = reference {
        out.push_str(&format!("The user attached a reference image to this conversation ({note}); match its style, colors and layout.\n\n"));
    }
    if audio {
        out.push_str(
            "The user attached the AUDIO of the clip he selected in his timeline, and the speech in it is what he \
             wants animated. Listen to it, understand what is being said, and build the scene around that speech: the \
             spoken words can appear as text, and the elements move with the voice. Every element must really move - \
             an entrance, an exit, a position, a scale or an opacity that changes over time. A static layout is not \
             acceptable. Write the words of the scene in the language of the speech.\n\n",
        );
    }
    let scene = description.trim();
    if scene.is_empty() {
        out.push_str("The scene to design: animate the speech in the attached audio in that style.\n");
    } else {
        out.push_str("The scene to design: ");
        out.push_str(scene);
        out.push('\n');
    }
    out
}

/// Parse, validate and materialize a Gemini reply as a new sequence. `name` overrides the
/// sequence name (default: the recipe's name, else "Motion Recipe").
pub fn from_recipe(s: &mut Session, reply: &str, name: Option<&str>) -> Result<Value> {
    let recipe = parse_recipe(reply).map_err(|e| EngineError::Other(e.to_string()))?;
    let layers = build_layers(&recipe);
    let seq_name = name.map(str::to_string).or_else(|| recipe.name.clone()).unwrap_or_else(|| "Motion Recipe".to_string());
    let canvas = recipe.canvas;
    let rate = recipe_rate(canvas.fps);
    let base = s.active_sequence().map(|q| q.settings.clone());
    let placed = s.edit("Motion Recipe", |pr, st| {
        let settings = SequenceSettings { width: canvas.width, height: canvas.height, frame_rate: rate, ..base.clone().unwrap_or_default() };
        let seq = pr.new_sequence(&seq_name, settings, layers.len(), 0, None);
        let mut placed = Vec::with_capacity(layers.len());
        for (i, (fx, rlayer)) in layers.into_iter().enumerate() {
            let start = rate.snap(Tick::from_seconds_f64(rlayer.start));
            let dur = rate.snap_nearest(Tick::from_seconds_f64(rlayer.resolved_duration(&canvas))).max(rate.frame_duration());
            let src = crate::graphics::graphic_source(pr, canvas.width, canvas.height, rate);
            let mut ti = pr.make_track_item(src, TrackKind::Video, start, TimeRange::new(Tick::ZERO, dur), rate).ok_or(EngineError::NoSequence)?;
            ti.name = layer_clip_name(rlayer, i);
            ti.effects.extend([fx]);
            graphic::ensure_layer_uids(&mut ti.effects);
            for e in &mut ti.effects {
                filmcraft_project::resolve_auto_points(e, (canvas.width, canvas.height), (canvas.width, canvas.height));
            }
            let id = ti.id;
            let q = pr.sequence_mut(seq).ok_or(EngineError::NoSequence)?;
            let Some(track) = q.video_tracks.get_mut(i) else { return Err(EngineError::Other("motion recipe track missing".to_string())) };
            track.items.push(ti);
            track.sort();
            placed.push(json!({"clip": id.0, "track": i + 1, "kind": rlayer.kind.label(), "name": layer_clip_name(rlayer, i)}));
        }
        st.active_sequence = Some(seq);
        st.selection = Vec::new();
        Ok((seq, placed))
    })?;
    let (seq, placed) = placed;
    Ok(json!({"sequence": seq.0, "name": seq_name, "duration": canvas.duration, "clips": placed}))
}

/// Turn each recipe layer into one graphic layer (back to front, matching the recipe order).
pub fn build_layers(recipe: &MotionRecipe) -> Vec<(EffectInstance, &RecipeLayer)> {
    recipe.layers.iter().map(|layer| (build_layer(recipe, layer), layer)).collect()
}

fn build_layer(recipe: &MotionRecipe, layer: &RecipeLayer) -> EffectInstance {
    let canvas = recipe.canvas;
    let center = Vec2::new(canvas.width as f64 / 2.0, canvas.height as f64 / 2.0);
    let position = layer.position.map(|[x, y]| Vec2::new(x, y)).unwrap_or(center);
    let mut fx = match layer.kind {
        LayerKind::Text => {
            let mut fx = graphic::new_text_layer(layer.text.as_deref().unwrap_or(""), position, layer.font_size.unwrap_or(96.0));
            set(&mut fx, "font", ParamValue::Text(layer.font.clone().unwrap_or_else(|| "Inter".to_string())));
            set(&mut fx, "fill_color", ParamValue::Color(to_f32_color(layer.color.unwrap_or([1.0, 1.0, 1.0, 1.0]))));
            set(&mut fx, "tracking", ParamValue::Float(layer.tracking.unwrap_or(0.0)));
            fx
        }
        LayerKind::Shape => {
            let size = layer.size.map(|[w, h]| Vec2::new(w, h)).unwrap_or(Vec2::new(100.0, 100.0));
            let kind = match layer.shape.unwrap_or_default() {
                crate::motion_recipe::ShapeKind::Rect => 0,
                crate::motion_recipe::ShapeKind::Ellipse => 1,
            };
            let mut fx = graphic::new_shape_layer(kind, position, size, Vec::new());
            set(&mut fx, "fill_color", ParamValue::Color(to_f32_color(layer.fill.unwrap_or([1.0, 1.0, 1.0, 1.0]))));
            fx
        }
        LayerKind::Solid => {
            let mut fx = graphic::new_shape_layer(0, center, Vec2::new(canvas.width as f64, canvas.height as f64), Vec::new());
            set(&mut fx, "fill_color", ParamValue::Color(to_f32_color(layer.fill.unwrap_or([0.0, 0.0, 0.0, 1.0]))));
            fx
        }
        LayerKind::Image => {
            // A placeholder the user replaces with his own picture: a quarter-strength panel
            // named after the slot.
            let size = layer.size.map(|[w, h]| Vec2::new(w, h)).unwrap_or(Vec2::new(canvas.width as f64, canvas.height as f64));
            let mut fx = graphic::new_shape_layer(0, position, size, Vec::new());
            set(&mut fx, "fill_color", ParamValue::Color([1.0, 1.0, 1.0, 0.25]));
            fx
        }
    };
    if let Some(name) = &layer.name {
        set(&mut fx, "name", ParamValue::Text(name.clone()));
    }
    if let Some(scale) = layer.scale {
        set(&mut fx, "scale", ParamValue::Float(scale * 100.0));
    }
    if let Some(rotation) = layer.rotation {
        set(&mut fx, "rotation", ParamValue::Float(rotation));
    }
    if let Some(opacity) = layer.opacity {
        set(&mut fx, "opacity", ParamValue::Float(opacity * 100.0));
    }
    let rate = recipe_rate(canvas.fps);
    if let Some(tracks) = &layer.animate {
        for track in tracks {
            apply_track(&mut fx, track, rate);
        }
    }
    fx
}

/// One animation track becomes a keyframed parameter; the validator already matched value types
/// to the parameter, anything else is skipped defensively.
fn apply_track(fx: &mut EffectInstance, track: &ParamTrack, rate: FrameRate) {
    let convert = |v: KeyValue| -> Option<ParamValue> {
        match (track.param, v) {
            (AnimParam::Position, KeyValue::Vec2([x, y])) => Some(ParamValue::Vec2(Vec2::new(x, y))),
            (AnimParam::Scale, KeyValue::Number(n)) => Some(ParamValue::Float(n * 100.0)),
            (AnimParam::Rotation, KeyValue::Number(n)) => Some(ParamValue::Float(n)),
            (AnimParam::Opacity, KeyValue::Number(n)) => Some(ParamValue::Float(n * 100.0)),
            (AnimParam::FontSize, KeyValue::Number(n)) => Some(ParamValue::Float(n)),
            (AnimParam::Tracking, KeyValue::Number(n)) => Some(ParamValue::Float(n)),
            (AnimParam::Fill, KeyValue::Color(c)) => Some(ParamValue::Color(to_f32_color(c))),
            _ => None,
        }
    };
    let mut values = track.keys.iter().filter_map(|k| convert(k.value).map(|v| (k, v)));
    let Some((first_key, first_value)) = values.next() else { return };
    let mut param = Param::new(first_value.clone());
    let mut first = Keyframe::new(rate.snap_nearest(Tick::from_seconds_f64(first_key.time)), first_value);
    first.interp = first_key.easing.to_interpolation();
    param.keyframes.push(first);
    for (key, value) in values {
        let mut kf = Keyframe::new(rate.snap_nearest(Tick::from_seconds_f64(key.time)), value);
        kf.interp = key.easing.to_interpolation();
        param.keyframes.push(kf);
    }
    fx.params.insert(param_id(track.param).to_string(), param);
}

/// The graphic-layer parameter a recipe animation targets.
fn param_id(param: AnimParam) -> &'static str {
    match param {
        AnimParam::Position => "position",
        AnimParam::Scale => "scale",
        AnimParam::Rotation => "rotation",
        AnimParam::Opacity => "opacity",
        AnimParam::FontSize => "size",
        AnimParam::Tracking => "tracking",
        AnimParam::Fill => "fill_color",
    }
}

fn set(fx: &mut EffectInstance, id: &str, v: ParamValue) {
    fx.params.insert(id.to_string(), Param::new(v));
}

fn to_f32_color(c: [f64; 4]) -> [f32; 4] {
    [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32]
}

/// A recipe's frame rate: a common rate when one is within a fiftieth of a frame, else an exact
/// rational.
fn recipe_rate(fps: f64) -> FrameRate {
    FrameRate::COMMON.iter().copied().find(|r| (r.as_f64() - fps).abs() < 0.02).unwrap_or_else(|| FrameRate::new((fps * 1000.0).round() as i64, 1000))
}

/// Clip name for a built layer: its name, its text, its image-slot label, else `Kind N`.
fn layer_clip_name(layer: &RecipeLayer, index: usize) -> String {
    if let Some(name) = &layer.name
        && !name.trim().is_empty()
    {
        return name.trim().to_string();
    }
    match layer.kind {
        LayerKind::Text => layer
            .text
            .as_deref()
            .and_then(|t| t.lines().next())
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| t.chars().take(40).collect())
            .unwrap_or_else(|| format!("Text {}", index + 1)),
        LayerKind::Image => format!("Image: {}", layer.label.as_deref().unwrap_or("slot")),
        LayerKind::Shape => format!("Shape {}", index + 1),
        LayerKind::Solid => format!("Background {}", index + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion_recipe::RECIPE_VERSION;

    const DEMO: &str = r#"{
        "version": 1,
        "name": "Intro",
        "canvas": { "width": 1080, "height": 1920, "fps": 30, "duration": 4.0 },
        "layers": [
            { "kind": "solid", "fill": [0.05, 0.05, 0.1, 1] },
            { "kind": "shape", "shape": "ellipse", "size": [400, 400], "fill": [1, 0.8, 0, 1], "position": [540, 500],
              "animate": [ { "param": "scale", "keys": [ { "time": 0, "value": 0 }, { "time": 0.5, "value": 1, "easing": "easeOut" } ] } ] },
            { "kind": "text", "text": "ماذا لو؟", "font": "Cairo", "font_size": 120, "color": [1, 1, 1, 1], "position": [540, 900], "opacity": 0.9,
              "animate": [ { "param": "position", "keys": [ { "time": 0, "value": [540, -300] }, { "time": 0.8, "value": [540, 900], "easing": "easeOut" } ] },
                           { "param": "fontSize", "keys": [ { "time": 0, "value": 60 }, { "time": 0.8, "value": 120 } ] } ] },
            { "kind": "image", "label": "hero", "position": [540, 1400], "size": [600, 400] }
        ]
    }"#;

    #[test]
    fn builds_one_layer_per_recipe_layer() {
        let recipe = parse_recipe(DEMO).expect("valid");
        let layers = build_layers(&recipe);
        assert_eq!(layers.len(), 4);
        assert!(layers.iter().all(|(fx, _)| graphic::is_layer(fx)));
    }

    #[test]
    fn text_layer_carries_text_style_and_transform() {
        let recipe = parse_recipe(DEMO).expect("valid");
        let layers = build_layers(&recipe);
        let (fx, _) = &layers[2];
        assert_eq!(fx.effect, graphic::TEXT_LAYER);
        assert_eq!(fx.f64_at("size", Tick::ZERO), 60.0, "fontSize starts at its first key");
        assert_eq!(fx.param("size").expect("size param").keyframes.len(), 2, "fontSize animation becomes keyframes");
        assert_eq!(fx.f64_at("tracking", Tick::ZERO), 0.0, "unset tracking stays default");
        assert_eq!(fx.f64_at("opacity", Tick::ZERO), 90.0, "0.9 becomes 90 percent");
        let text = fx.param("text").and_then(|p| match &p.value {
            ParamValue::Text(t) => Some(t.as_str()),
            _ => None,
        });
        assert_eq!(text, Some("ماذا لو؟"));
        let font = fx.param("font").and_then(|p| match &p.value {
            ParamValue::Text(t) => Some(t.as_str()),
            _ => None,
        });
        assert_eq!(font, Some("Cairo"));
    }

    #[test]
    fn animation_becomes_real_keyframes() {
        let recipe = parse_recipe(DEMO).expect("valid");
        let layers = build_layers(&recipe);
        let (fx, _) = &layers[2];
        let position = fx.param("position").expect("position param");
        assert_eq!(position.keyframes.len(), 2);
        assert_eq!(position.keyframes[0].time, Tick::ZERO);
        assert_eq!(position.keyframes[1].interp, filmcraft_project::Interpolation::EaseOut);
        let expected = FrameRate::FPS_30.snap_nearest(Tick::from_seconds_f64(0.8));
        assert_eq!(position.keyframes[1].time, expected);
        match &position.keyframes[1].value {
            ParamValue::Vec2(v) => {
                assert!((v.x - 540.0).abs() < 1e-9);
                assert!((v.y - 900.0).abs() < 1e-9);
            }
            other => panic!("position key must be a point, got {other:?}"),
        }
        let (shape, _) = &layers[1];
        let scale = shape.param("scale").expect("scale param");
        assert_eq!(scale.keyframes.len(), 2);
        assert_eq!(scale.keyframes[0].value, ParamValue::Float(0.0));
        assert_eq!(scale.keyframes[1].value, ParamValue::Float(100.0), "scale 1 becomes 100 percent");
    }

    #[test]
    fn solid_is_a_full_frame_rect_and_image_is_a_named_placeholder() {
        let recipe = parse_recipe(DEMO).expect("valid");
        let layers = build_layers(&recipe);
        let (solid, _) = &layers[0];
        assert_eq!(solid.effect, graphic::SHAPE_LAYER);
        match solid.param("size").map(|p| &p.value) {
            Some(ParamValue::Vec2(v)) => {
                assert!((v.x - 1080.0).abs() < 1e-9);
                assert!((v.y - 1920.0).abs() < 1e-9);
            }
            other => panic!("solid must be canvas-sized, got {other:?}"),
        }
        assert_eq!(solid.param("fill_color").map(|p| &p.value), Some(&ParamValue::Color([0.05, 0.05, 0.1, 1.0])));
        let (image, _) = &layers[3];
        assert_eq!(image.effect, graphic::SHAPE_LAYER);
    }

    #[test]
    fn recipe_rate_prefers_common_rates() {
        assert_eq!(recipe_rate(30.0), FrameRate::FPS_30);
        assert_eq!(recipe_rate(29.97), FrameRate::FPS_29_97);
        assert_eq!(recipe_rate(24.0), FrameRate::FPS_24);
        let odd = recipe_rate(37.0);
        assert!((odd.as_f64() - 37.0).abs() < 1e-9);
    }

    #[test]
    fn prompt_contains_description_canvas_and_format() {
        let p = build_prompt(&PromptSpec {
            description: "عنوان يدخل من تحت",
            style: None,
            reference: Some("a dark blue poster"),
            canvas: (1080, 1920, 30.0),
            seconds: None,
            audio: false,
        });
        assert!(p.contains("عنوان يدخل من تحت"));
        assert!(p.contains("1080 x 1920"));
        assert!(p.contains("\"version\": 1"));
        assert!(p.contains("reference image"));
        assert!(p.contains("easeOut"));
        let without =
            build_prompt(&PromptSpec { description: "a title", style: None, reference: None, canvas: (1920, 1080, 25.0), seconds: None, audio: false });
        assert!(!without.contains("reference image"));
    }

    #[test]
    fn from_recipe_creates_a_new_sequence_with_clips_per_layer() {
        let mut s = Session::default();
        let before = s.project.sequences().count();
        let out = from_recipe(&mut s, DEMO, None).expect("from_recipe must succeed");
        assert_eq!(s.project.sequences().count(), before + 1);
        let seq_id = filmcraft_project::ItemId(out["sequence"].as_u64().expect("sequence id"));
        assert_eq!(s.state.active_sequence, Some(seq_id));
        let q = s.project.sequence(seq_id).expect("sequence exists");
        assert_eq!(q.settings.width, 1080);
        assert_eq!(q.settings.height, 1920);
        assert_eq!(q.settings.frame_rate, FrameRate::FPS_30);
        assert_eq!(q.video_tracks.len(), 4, "one track per layer");
        for (i, track) in q.video_tracks.iter().enumerate() {
            assert_eq!(track.items.len(), 1, "track {} holds its layer's clip", i + 1);
            let layers = graphic::layer_indices(&track.items[0].effects);
            assert_eq!(layers.len(), 1, "each clip holds exactly its own graphic layer");
        }
        // The text clip (track 3) animates: its position param has keyframes.
        let text_clip = &q.video_tracks[2].items[0];
        let li = graphic::layer_indices(&text_clip.effects)[0];
        let position = text_clip.effects[li].param("position").expect("position");
        assert_eq!(position.keyframes.len(), 2);
        // Undo removes the whole recipe as one step.
        let clips = out["clips"].as_array().expect("clips list").len();
        assert_eq!(clips, 4);
    }

    #[test]
    fn from_recipe_honors_an_explicit_name_and_does_not_touch_other_sequences() {
        let mut s = Session::default();
        let first = from_recipe(&mut s, DEMO, Some("First")).expect("first build");
        let second = from_recipe(&mut s, DEMO, Some("Second")).expect("second build");
        assert_ne!(first["sequence"], second["sequence"]);
        let first_id = filmcraft_project::ItemId(first["sequence"].as_u64().expect("id"));
        let q = s.project.sequence(first_id).expect("first sequence stays");
        assert_eq!(s.project.item(first_id).expect("item").name, "First");
        assert_eq!(q.video_tracks.len(), 4, "the earlier sequence is untouched");
    }

    #[test]
    fn from_recipe_rejects_a_bad_reply_without_creating_anything() {
        let mut s = Session::default();
        let before = s.project.sequences().count();
        let err = from_recipe(&mut s, "{ \"version\": 9 }", None).expect_err("must fail");
        assert!(err.to_string().contains("version"), "{err}");
        assert_eq!(s.project.sequences().count(), before);
        assert!(from_recipe(&mut s, "not json at all", None).is_err());
        assert_eq!(s.project.sequences().count(), before);
    }

    #[test]
    fn schema_version_is_pinned() {
        assert_eq!(RECIPE_VERSION, 1);
    }
}

#[cfg(test)]
mod reference_tests {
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

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];

    fn session(text: &str, with_key: bool) -> (Session, Arc<Mock>, String) {
        let dir = tmp_dir("motion-ref");
        let img = dir.join("ref.png");
        std::fs::write(&img, PNG).unwrap();
        let mut s = Session::default();
        if with_key {
            s.execute("gemini.setApiKey", json!({"key": "AIzaSy-MOCK-ONLY-KEY-0003"})).unwrap();
        }
        let reply = (200, json!({"candidates": [{"content": {"parts": [{"text": text}]}}]}).to_string());
        let m = Arc::new(Mock { calls: Mutex::new(Vec::new()), reply });
        s.gemini_transport = Some(m.clone());
        (s, m, img.to_string_lossy().to_string())
    }

    #[test]
    fn nothing_is_sent_without_confirm_send_for_this_call() {
        let (mut s, m, img) = session("a phone on black", true);
        assert!(s.execute("motion.describeReference", json!({"path": img})).is_err());
        assert!(s.execute("motion.describeReference", json!({"path": img, "confirmSend": false})).is_err());
        assert!(s.execute("motion.prompt", json!({"description": "x", "referencePath": img})).is_err());
        assert!(m.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn nothing_is_sent_without_a_user_key_or_for_a_non_image() {
        let (mut s, m, img) = session("a phone on black", false);
        assert!(s.execute("motion.describeReference", json!({"path": img, "confirmSend": true})).is_err());
        let (mut s2, m2, _) = session("a phone on black", true);
        let txt = tmp_dir("motion-ref-txt").join("a.txt");
        std::fs::write(&txt, b"hello").unwrap();
        assert!(s2.execute("motion.describeReference", json!({"path": txt.to_string_lossy(), "confirmSend": true})).is_err());
        assert!(m.calls.lock().unwrap().is_empty() && m2.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn the_request_carries_only_the_instruction_the_note_and_the_image() {
        let (mut s, m, img) = session("```\nOrange glow on black.\n\nA phone rises.\n```", true);
        let r = s.execute("motion.describeReference", json!({"path": img, "confirmSend": true, "instruction": "SaaS look"})).unwrap();
        assert_eq!(r["description"], "Orange glow on black. A phone rises.");
        let calls = m.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        let parts = calls[0]["contents"][0]["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts[0]["text"].as_str().unwrap().contains("User note: SaaS look"));
        assert_eq!(parts[1]["inline_data"]["mime_type"], "image/png");
        assert_eq!(calls[0].as_object().unwrap().len(), 2, "contents and generationConfig only");
    }

    #[test]
    fn the_description_goes_into_the_prompt_and_the_prompt_stays_buildable_without_an_image() {
        let (mut s, m, img) = session("Glass cards over an orange glow.", true);
        let r = s.execute("motion.prompt", json!({"description": "a phone rises", "referencePath": img, "confirmSend": true})).unwrap();
        assert_eq!(r["reference"], "Glass cards over an orange glow.");
        assert!(r["prompt"].as_str().unwrap().contains("(Glass cards over an orange glow.)"));
        assert_eq!(m.calls.lock().unwrap().len(), 1);
        let plain = s.execute("motion.prompt", json!({"description": "a phone rises", "reference": "dark, minimal"})).unwrap();
        assert!(plain.get("reference").is_none());
        assert!(plain["prompt"].as_str().unwrap().contains("(dark, minimal)"));
        assert_eq!(m.calls.lock().unwrap().len(), 1, "no image, no call");
    }

    #[test]
    fn an_empty_scene_sends_nothing() {
        let (mut s, m, img) = session("x", true);
        assert!(s.execute("motion.prompt", json!({"description": "  ", "referencePath": img, "confirmSend": true})).is_err());
        assert!(m.calls.lock().unwrap().is_empty());
    }
}

#[cfg(test)]
mod audio_tests {
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};

    use filmcraft_project::{ClipId, SequenceSettings, TrackKind};
    use filmcraft_time::{FrameRate, TICKS_PER_SECOND, Tick, TimeRange};

    use super::*;
    use crate::gemini::{GeminiTransport, encode_wav_pcm16};
    use crate::media_test_util::tmp_dir;
    use crate::silence::ANALYSIS_SAMPLE_RATE;

    struct Mock {
        calls: Mutex<Vec<Value>>,
        reply: String,
    }
    impl GeminiTransport for Mock {
        fn post_json(&self, _url: &str, _key: &str, body: &Value) -> std::result::Result<(u16, String), String> {
            self.calls.lock().unwrap().push(body.clone());
            Ok((200, self.reply.clone()))
        }
    }

    /// A four second recipe with two animated parameters, the shape a model returns for a spoken
    /// line. Over a two second selection its keys must land at half their own times.
    const RECIPE: &str = r#"{
        "version": 1,
        "name": "Speech",
        "canvas": { "width": 1080, "height": 1920, "fps": 30, "duration": 4.0 },
        "layers": [
            { "kind": "solid", "fill": [0.02, 0.02, 0.05, 1] },
            { "kind": "text", "text": "السلام عليكم", "font_size": 120, "position": [540, 900],
              "animate": [ { "param": "position", "keys": [ { "time": 0, "value": [540, 1400] }, { "time": 2.0, "value": [540, 900], "easing": "easeOut" } ] },
                           { "param": "opacity", "keys": [ { "time": 0, "value": 0 }, { "time": 1.0, "value": 1 } ] } ] }
        ]
    }"#;

    /// A 440 Hz tone of `seconds`, so the selection really has audio to send.
    fn synth(seconds: f64) -> Vec<f32> {
        let count = (seconds * f64::from(ANALYSIS_SAMPLE_RATE)).round() as usize;
        (0..count).map(|i| 0.5 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / f64::from(ANALYSIS_SAMPLE_RATE)).sin() as f32).collect()
    }

    /// A session with one audio clip on A1 holding `seconds` of tone, the user's key set and a mock
    /// transport answering with `reply_text`.
    fn session_with_audio(name: &str, seconds: f64, reply_text: &str) -> (Session, ClipId, Arc<Mock>) {
        let dir = tmp_dir(name);
        let wav_path = dir.join("fixture.wav");
        std::fs::write(&wav_path, encode_wav_pcm16(&synth(seconds), ANALYSIS_SAMPLE_RATE)).unwrap();
        let mut s = Session::default();
        let r = s.execute("file.import", json!({"paths": [wav_path.to_string_lossy()]})).unwrap();
        let audio_item_id = filmcraft_project::ItemId(r["items"][0].as_u64().unwrap());
        let rate = FrameRate::FPS_25;
        let dur = rate.snap(s.project.item(audio_item_id).unwrap().duration()).max(rate.frame_duration());
        let mut p = (*s.project).clone();
        let seq_id = p.new_sequence("Edit 1", SequenceSettings { width: 640, height: 360, frame_rate: rate, ..Default::default() }, 1, 1, None);
        let ai = p.make_track_item(audio_item_id, TrackKind::Audio, Tick::ZERO, TimeRange::new(Tick::ZERO, dur), rate).unwrap();
        let a_id = ai.id;
        let q = p.sequence_mut(seq_id).unwrap();
        q.audio_tracks[0].items.push(ai);
        q.check().unwrap();
        s.project = Arc::new(p);
        s.state.active_sequence = Some(seq_id);
        s.execute("gemini.setApiKey", json!({"key": "AIzaSy-MOCK-ONLY-KEY-0004"})).unwrap();
        let reply = json!({"candidates": [{"content": {"parts": [{"text": reply_text}]}}]}).to_string();
        let m = Arc::new(Mock { calls: Mutex::new(Vec::new()), reply });
        s.gemini_transport = Some(m.clone());
        (s, a_id, m)
    }

    #[test]
    fn the_style_list_is_plain_text_and_needs_no_key_and_no_network() {
        let mut s = Session::default();
        let r = s.execute("motion.styles", json!({})).unwrap();
        let styles = r["styles"].as_array().unwrap();
        assert_eq!(styles.len(), 6);
        let ids: Vec<&str> = styles.iter().map(|v| v["id"].as_str().unwrap()).collect();
        for id in ["glass", "flat", "neon", "paper", "white", "kinetic"] {
            assert!(ids.contains(&id), "missing style {id}");
        }
        let p = s.execute("motion.prompt", json!({"description": "a title", "style": "glass"})).unwrap();
        let prompt = p["prompt"].as_str().unwrap();
        assert!(prompt.contains("Style: Glass cards"), "the style line must reach the prompt");
        assert!(prompt.contains("a title"));
        assert!(s.execute("motion.prompt", json!({"description": "a title", "style": "vaporwave"})).is_err(), "an unknown style is refused");
    }

    #[test]
    fn nothing_is_sent_without_confirm_send_for_this_call_or_without_a_selection() {
        let (mut s, a_id, m) = session_with_audio("motion-audio-consent", 1.0, RECIPE);
        assert!(s.execute("motion.recipe", json!({"clip": a_id.0})).is_err(), "no confirmSend, no call");
        assert!(s.execute("motion.recipe", json!({"confirmSend": true})).is_err(), "nothing selected, no call");
        assert!(s.execute("motion.recipe", json!({"confirmSend": true, "clip": 999_999})).is_err(), "a clip outside the sequence is refused");
        assert!(m.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn the_request_carries_the_prompt_the_style_and_only_the_selections_audio() {
        let (mut s, a_id, m) = session_with_audio("motion-audio-request", 1.0, RECIPE);
        s.state.selection = vec![a_id];
        let r =
            s.execute("motion.recipe", json!({"selectedClip": true, "confirmSend": true, "style": "glass", "description": "animate the greeting"})).unwrap();
        let calls = m.calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "one call, nothing more");
        let parts = calls[0]["contents"][0]["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2, "the prompt and the audio, nothing else");
        let prompt = parts[0]["text"].as_str().unwrap();
        assert!(prompt.contains("Style: Glass cards"));
        assert!(prompt.contains("exactly 1.0 seconds"), "the scene length is the selection's: {prompt}");
        assert!(prompt.contains("AUDIO"));
        assert!(prompt.contains("animate the greeting"));
        assert_eq!(parts[1]["inline_data"]["mime_type"], "audio/wav");
        let bytes = B64.decode(parts[1]["inline_data"]["data"].as_str().unwrap()).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF", "a real WAV leaves, not the video");
        assert_eq!(calls[0].as_object().unwrap().len(), 2, "contents and generationConfig only");
        assert!((r["audio"]["seconds"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        assert_eq!(r["audio"]["clips"][0].as_u64().unwrap(), a_id.0);
        assert!(r["reply"].as_str().unwrap().contains("Speech"));
    }

    #[test]
    fn the_scene_lands_over_the_selection_at_its_length_with_real_motion() {
        let (mut s, a_id, _m) = session_with_audio("motion-audio-place", 2.0, RECIPE);
        let before: usize = s.active_sequence().unwrap().video_tracks.iter().map(|t| t.items.len()).sum();
        s.state.selection = vec![a_id];
        let r = s.execute("motion.fromRecipe", json!({"reply": RECIPE, "selectedClip": true, "name": "Speech scene"})).unwrap();
        assert_eq!(r["duration"].as_u64().unwrap(), 2 * TICKS_PER_SECOND as u64, "as long as the selection");
        assert!(r["animated"].as_u64().unwrap() >= 1, "the scene must move, not sit still");
        let q = s.active_sequence().unwrap();
        let clip = ClipId(r["clip"].as_u64().unwrap());
        let (_, it) = q.find_item(clip).expect("the scene clip is on this timeline");
        assert_eq!(it.start, Tick::ZERO, "it lands where the selection starts");
        assert_eq!(it.duration, Tick::from_seconds_f64(2.0), "and is exactly as long as it");
        let after: usize = q.video_tracks.iter().map(|t| t.items.len()).sum();
        assert_eq!(after, before + 1, "one graphic clip holding every layer");
        let moved = it.effects.iter().any(|fx| fx.params.values().any(|p| p.keyframes.len() > 1 && p.keyframes[1].time == Tick::from_seconds_f64(1.0)));
        assert!(moved, "the recipe's 2 second key lands at 1 second over a 2 second selection");
    }
}
//! The Gemini-assisted motion tool: prompt building and recipe materialization.
//!
//! The loop, by design manual and free of any paid API: the user describes a scene, the app hands
//! him a prepared prompt ([`build_prompt`]) to paste into an external Gemini conversation, and the
//! reply he pastes back is a declarative [`MotionRecipe`](crate::motion_recipe) - data, never
//! code. [`from_recipe`] turns a validated recipe into a **new sequence** holding one graphic clip
//! per layer on its own video track (back to front), every animation a real keyframe the user can
//! inspect and edit afterwards. The user's current edit is never touched.
//!
//! Every value was already bounded by the recipe validator; this builder still never panics and
//! skips anything inconsistent instead of applying it half-way.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use filmcraft_geom::Vec2;
use filmcraft_project::keyframe::Keyframe;
use filmcraft_project::{EffectInstance, Param, ParamValue, SequenceSettings, TrackKind, graphic};
use filmcraft_time::{FrameRate, Tick, TimeRange};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, bool_p, str_p};
use crate::gemini::{active_transport, call_gemini_with_fallback, endpoint_url, extract_candidate_text, require_api_key, strip_code_fences};
use crate::image_to_svg::{MAX_IMAGE_BYTES, sniff_image_mime};
use crate::motion_recipe::{AnimParam, KeyValue, LayerKind, MotionRecipe, ParamTrack, RecipeLayer, parse_recipe};
use crate::{EngineError, Result, Session};

type Run = fn(&mut Session, &Value) -> Result<Value>;

fn spec(id: &'static str, label: &'static str, params: &'static str, run: Run) -> CommandSpec {
    // No menu path: the command is agent/automation-only until the tool's UI is approved.
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: true, named: crate::commands::NamedKeys::NONE }
}
fn query(id: &'static str, label: &'static str, params: &'static str, run: Run) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false, named: crate::commands::NamedKeys::NONE }
}

/// The motion tool's commands: build the Gemini prompt, and materialize a pasted reply.
pub fn commands() -> Vec<CommandSpec> {
    vec![
        query(
            "motion.prompt",
            "Build Motion Prompt",
            r#"{"description":str (the scene, any language),"reference":str? (one line about the optional reference image),"referencePath":str? (an image Gemini describes for the prompt, needs confirmSend),"confirmSend":bool?,"width":px?,"height":px?,"fps":rate?}"#,
            motion_prompt,
        ),
        query(
            "motion.describeReference",
            "Describe Motion Reference Image (Gemini)",
            r#"{"path":str,"confirmSend":bool,"instruction":str?,"model":str?}"#,
            motion_describe_reference,
        ),
        spec(
            "motion.fromRecipe",
            "Build Motion Template From Recipe",
            r#"{"reply":str (Gemini's pasted JSON reply),"name":str? (sequence name)}"#,
            motion_from_recipe,
        ),
    ]
}

fn motion_prompt(s: &mut Session, p: &Value) -> Result<Value> {
    let description = str_p(p, "description").ok_or_else(|| bad("motion.prompt", "need `description`"))?;
    if description.trim().is_empty() {
        return Err(bad("motion.prompt", "`description` is empty"));
    }
    // The description is checked first so an image is never sent for a prompt that cannot be built.
    let described = str_p(p, "referencePath").filter(|x| !x.trim().is_empty()).map(|path| describe_reference(s, path, p)).transpose()?;
    let reference = described.as_deref().or_else(|| str_p(p, "reference"));
    let width = crate::commands::f64_p(p, "width").unwrap_or(1080.0) as u32;
    let height = crate::commands::f64_p(p, "height").unwrap_or(1920.0) as u32;
    let fps = crate::commands::f64_p(p, "fps").unwrap_or(30.0);
    let mut out = json!({"prompt": build_prompt(description, reference, (width, height, fps))});
    if let Some(d) = &described {
        out["reference"] = json!(d);
    }
    Ok(out)
}

/// Longest description of a reference image kept (characters).
const MAX_REFERENCE_CHARS: usize = 1200;

const DESCRIBE_PROMPT: &str = "Describe this reference image for a motion designer who will rebuild it as an animated scene. \
Reply in plain prose, at most 120 words, with no markdown: the layout, the main elements from back to front, \
the colours, the style (flat, glass, glow, gradient) and any text visible in it.";

/// The request body: one text part and one inline image part. Nothing else.
pub fn build_describe_body(image: &[u8], mime: &str, note: &str) -> Value {
    let mut text = DESCRIBE_PROMPT.to_string();
    let note = note.trim();
    if !note.is_empty() {
        text.push_str("\nUser note: ");
        text.push_str(&note.chars().take(400).collect::<String>());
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

/// One line of plain text from a model reply: fences and line breaks removed, length capped.
fn clean_description(reply: &str) -> String {
    let flat = strip_code_fences(reply).split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(MAX_REFERENCE_CHARS).collect()
}

/// Send the reference image to the user's own Gemini key and return its description. Only with
/// `confirmSend: true` for this call: nothing is read, keyed or sent without an explicit yes, and
/// only the image, one fixed instruction and the user's optional note leave the machine.
fn describe_reference(s: &Session, path: &str, p: &Value) -> Result<String> {
    const CMD: &str = "motion.describeReference";
    if bool_p(p, "confirmSend") != Some(true) {
        return Err(bad(CMD, "sending the reference image to Google needs `confirmSend: true` for this image"));
    }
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
    let env = call_gemini_with_fallback(transport.as_ref(), &url, &api_key, |_| build_describe_body(&bytes, mime, note))?;
    let description = clean_description(&extract_candidate_text(&env)?);
    if description.is_empty() {
        return Err(EngineError::Other("Gemini returned no description of the image".into()));
    }
    Ok(description)
}

fn motion_describe_reference(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_p(p, "path").filter(|x| !x.trim().is_empty()).ok_or_else(|| bad("motion.describeReference", "`path` is required"))?;
    let description = describe_reference(s, path, p)?;
    Ok(json!({"description": description}))
}

fn motion_from_recipe(s: &mut Session, p: &Value) -> Result<Value> {
    let reply = str_p(p, "reply").ok_or_else(|| bad("motion.fromRecipe", "need `reply`"))?;
    let name = str_p(p, "name");
    from_recipe(s, reply, name)
}

/// The prepared prompt for the external Gemini conversation. `reference` is a one-line, in-words
/// note about the reference image the user attaches in that conversation; the image itself never
/// reaches Kadr.
pub fn build_prompt(description: &str, reference: Option<&str>, canvas: (u32, u32, f64)) -> String {
    let (width, height, fps) = canvas;
    let mut out = String::with_capacity(4096);
    out.push_str(
        "You are a motion-graphics designer for a video editor. The user will describe a scene; \
         answer with ONE ```json code block and nothing else - no prose, no explanation. The JSON \
         must follow this exact motion-recipe format (version 1):\n\n",
    );
    out.push_str(
        "{\n\
         \x20 \"version\": 1,\n\
         \x20 \"name\": \"short scene name\",\n\
         \x20 \"canvas\": { \"width\": W, \"height\": H, \"fps\": F, \"duration\": seconds },\n\
         \x20 \"layers\": [ Layer, ... ]   // 1 to 32, first = furthest back\n\
         }\n\n",
    );
    out.push_str(
        "Layer (common fields):\n\
         \x20 \"kind\": \"text\" | \"shape\" | \"solid\" | \"image\"   (required)\n\
         \x20 \"name\": string (optional), \"start\": seconds (default 0), \"duration\": seconds \
         (default: to the end)\n\
         \x20 \"position\": [x, y] canvas pixels (default: center), \"scale\": 0..10 (default 1), \
         \"rotation\": degrees (default 0), \"opacity\": 0..1 (default 1)\n\
         \x20 \"animate\": [ { \"param\": P, \"keys\": [ { \"time\": seconds-from-layer-start, \
         \"value\": V, \"easing\": E } ] } ]   // optional, up to 8 params, 1-64 keys each, \
         strictly increasing times within the layer's duration\n\n",
    );
    out.push_str(
        "By kind:\n\
         \x20 text: \"text\" (required), \"font\", \"font_size\" 8..500 (default 96), \"color\" \
         [r,g,b,a], \"tracking\" -500..1000. Animatable: position, scale, rotation, opacity, \
         fontSize, tracking, fill.\n\
         \x20 shape: \"shape\" \"rect\"|\"ellipse\" (default rect), \"size\" [w,h] pixels \
         (required), \"fill\" [r,g,b,a]. Animatable: position, scale, rotation, opacity, fill.\n\
         \x20 solid: full-frame background color, \"fill\" [r,g,b,a]. Animatable: opacity, fill. \
         A solid does not move.\n\
         \x20 image: a slot the user fills with his own picture: \"label\" (required, a short \
         name), \"size\" [w,h] (default: whole canvas). Animatable: position, scale, rotation, \
         opacity. NEVER invent URLs or file paths.\n\n",
    );
    out.push_str(
        "Values: position is [x,y]; fill/color is [r,g,b,a] with 0..1 channels; everything else \
         is a single number. Easing E is \"linear\" (default), \"hold\", \"easeIn\", \"easeOut\", \
         \"bezier\", \"autoBezier\" or \"continuousBezier\" - it describes the segment LEAVING \
         that key. Text may be Arabic or English. Keep the scene readable: few large elements, \
         strong contrast, entrances with easeOut, exits with easeIn.\n\n",
    );
    out.push_str(&format!("Canvas for this scene: {width} x {height} at {fps} fps. Pick a duration of 3 to 8 seconds.\n\n"));
    if let Some(note) = reference {
        out.push_str(&format!("The user attached a reference image to this conversation ({note}); match its style, colors and layout.\n\n"));
    }
    out.push_str("The scene to design: ");
    out.push_str(description.trim());
    out.push('\n');
    out
}

/// Parse, validate and materialize a Gemini reply as a new sequence. `name` overrides the
/// sequence name (default: the recipe's name, else "Motion Recipe").
pub fn from_recipe(s: &mut Session, reply: &str, name: Option<&str>) -> Result<Value> {
    let recipe = parse_recipe(reply).map_err(|e| EngineError::Other(e.to_string()))?;
    let layers = build_layers(&recipe);
    let seq_name = name.map(str::to_string).or_else(|| recipe.name.clone()).unwrap_or_else(|| "Motion Recipe".to_string());
    let canvas = recipe.canvas;
    let rate = recipe_rate(canvas.fps);
    let base = s.active_sequence().map(|q| q.settings.clone());
    let placed = s.edit("Motion Recipe", |pr, st| {
        let settings = SequenceSettings { width: canvas.width, height: canvas.height, frame_rate: rate, ..base.clone().unwrap_or_default() };
        let seq = pr.new_sequence(&seq_name, settings, layers.len(), 0, None);
        let mut placed = Vec::with_capacity(layers.len());
        for (i, (fx, rlayer)) in layers.into_iter().enumerate() {
            let start = rate.snap(Tick::from_seconds_f64(rlayer.start));
            let dur = rate.snap_nearest(Tick::from_seconds_f64(rlayer.resolved_duration(&canvas))).max(rate.frame_duration());
            let src = crate::graphics::graphic_source(pr, canvas.width, canvas.height, rate);
            let mut ti = pr.make_track_item(src, TrackKind::Video, start, TimeRange::new(Tick::ZERO, dur), rate).ok_or(EngineError::NoSequence)?;
            ti.name = layer_clip_name(rlayer, i);
            ti.effects.extend([fx]);
            graphic::ensure_layer_uids(&mut ti.effects);
            for e in &mut ti.effects {
                filmcraft_project::resolve_auto_points(e, (canvas.width, canvas.height), (canvas.width, canvas.height));
            }
            let id = ti.id;
            let q = pr.sequence_mut(seq).ok_or(EngineError::NoSequence)?;
            let Some(track) = q.video_tracks.get_mut(i) else { return Err(EngineError::Other("motion recipe track missing".to_string())) };
            track.items.push(ti);
            track.sort();
            placed.push(json!({"clip": id.0, "track": i + 1, "kind": rlayer.kind.label(), "name": layer_clip_name(rlayer, i)}));
        }
        st.active_sequence = Some(seq);
        st.selection = Vec::new();
        Ok((seq, placed))
    })?;
    let (seq, placed) = placed;
    Ok(json!({"sequence": seq.0, "name": seq_name, "duration": canvas.duration, "clips": placed}))
}

/// Turn each recipe layer into one graphic layer (back to front, matching the recipe order).
pub fn build_layers(recipe: &MotionRecipe) -> Vec<(EffectInstance, &RecipeLayer)> {
    recipe.layers.iter().map(|layer| (build_layer(recipe, layer), layer)).collect()
}

fn build_layer(recipe: &MotionRecipe, layer: &RecipeLayer) -> EffectInstance {
    let canvas = recipe.canvas;
    let center = Vec2::new(canvas.width as f64 / 2.0, canvas.height as f64 / 2.0);
    let position = layer.position.map(|[x, y]| Vec2::new(x, y)).unwrap_or(center);
    let mut fx = match layer.kind {
        LayerKind::Text => {
            let mut fx = graphic::new_text_layer(layer.text.as_deref().unwrap_or(""), position, layer.font_size.unwrap_or(96.0));
            set(&mut fx, "font", ParamValue::Text(layer.font.clone().unwrap_or_else(|| "Inter".to_string())));
            set(&mut fx, "fill_color", ParamValue::Color(to_f32_color(layer.color.unwrap_or([1.0, 1.0, 1.0, 1.0]))));
            set(&mut fx, "tracking", ParamValue::Float(layer.tracking.unwrap_or(0.0)));
            fx
        }
        LayerKind::Shape => {
            let size = layer.size.map(|[w, h]| Vec2::new(w, h)).unwrap_or(Vec2::new(100.0, 100.0));
            let kind = match layer.shape.unwrap_or_default() {
                crate::motion_recipe::ShapeKind::Rect => 0,
                crate::motion_recipe::ShapeKind::Ellipse => 1,
            };
            let mut fx = graphic::new_shape_layer(kind, position, size, Vec::new());
            set(&mut fx, "fill_color", ParamValue::Color(to_f32_color(layer.fill.unwrap_or([1.0, 1.0, 1.0, 1.0]))));
            fx
        }
        LayerKind::Solid => {
            let mut fx = graphic::new_shape_layer(0, center, Vec2::new(canvas.width as f64, canvas.height as f64), Vec::new());
            set(&mut fx, "fill_color", ParamValue::Color(to_f32_color(layer.fill.unwrap_or([0.0, 0.0, 0.0, 1.0]))));
            fx
        }
        LayerKind::Image => {
            // A placeholder the user replaces with his own picture: a quarter-strength panel
            // named after the slot.
            let size = layer.size.map(|[w, h]| Vec2::new(w, h)).unwrap_or(Vec2::new(canvas.width as f64, canvas.height as f64));
            let mut fx = graphic::new_shape_layer(0, position, size, Vec::new());
            set(&mut fx, "fill_color", ParamValue::Color([1.0, 1.0, 1.0, 0.25]));
            fx
        }
    };
    if let Some(name) = &layer.name {
        set(&mut fx, "name", ParamValue::Text(name.clone()));
    }
    if let Some(scale) = layer.scale {
        set(&mut fx, "scale", ParamValue::Float(scale * 100.0));
    }
    if let Some(rotation) = layer.rotation {
        set(&mut fx, "rotation", ParamValue::Float(rotation));
    }
    if let Some(opacity) = layer.opacity {
        set(&mut fx, "opacity", ParamValue::Float(opacity * 100.0));
    }
    let rate = recipe_rate(canvas.fps);
    if let Some(tracks) = &layer.animate {
        for track in tracks {
            apply_track(&mut fx, track, rate);
        }
    }
    fx
}

/// One animation track becomes a keyframed parameter; the validator already matched value types
/// to the parameter, anything else is skipped defensively.
fn apply_track(fx: &mut EffectInstance, track: &ParamTrack, rate: FrameRate) {
    let convert = |v: KeyValue| -> Option<ParamValue> {
        match (track.param, v) {
            (AnimParam::Position, KeyValue::Vec2([x, y])) => Some(ParamValue::Vec2(Vec2::new(x, y))),
            (AnimParam::Scale, KeyValue::Number(n)) => Some(ParamValue::Float(n * 100.0)),
            (AnimParam::Rotation, KeyValue::Number(n)) => Some(ParamValue::Float(n)),
            (AnimParam::Opacity, KeyValue::Number(n)) => Some(ParamValue::Float(n * 100.0)),
            (AnimParam::FontSize, KeyValue::Number(n)) => Some(ParamValue::Float(n)),
            (AnimParam::Tracking, KeyValue::Number(n)) => Some(ParamValue::Float(n)),
            (AnimParam::Fill, KeyValue::Color(c)) => Some(ParamValue::Color(to_f32_color(c))),
            _ => None,
        }
    };
    let mut values = track.keys.iter().filter_map(|k| convert(k.value).map(|v| (k, v)));
    let Some((first_key, first_value)) = values.next() else { return };
    let mut param = Param::new(first_value.clone());
    let mut first = Keyframe::new(rate.snap_nearest(Tick::from_seconds_f64(first_key.time)), first_value);
    first.interp = first_key.easing.to_interpolation();
    param.keyframes.push(first);
    for (key, value) in values {
        let mut kf = Keyframe::new(rate.snap_nearest(Tick::from_seconds_f64(key.time)), value);
        kf.interp = key.easing.to_interpolation();
        param.keyframes.push(kf);
    }
    fx.params.insert(param_id(track.param).to_string(), param);
}

/// The graphic-layer parameter a recipe animation targets.
fn param_id(param: AnimParam) -> &'static str {
    match param {
        AnimParam::Position => "position",
        AnimParam::Scale => "scale",
        AnimParam::Rotation => "rotation",
        AnimParam::Opacity => "opacity",
        AnimParam::FontSize => "size",
        AnimParam::Tracking => "tracking",
        AnimParam::Fill => "fill_color",
    }
}

fn set(fx: &mut EffectInstance, id: &str, v: ParamValue) {
    fx.params.insert(id.to_string(), Param::new(v));
}

fn to_f32_color(c: [f64; 4]) -> [f32; 4] {
    [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32]
}

/// A recipe's frame rate: a common rate when one is within a fiftieth of a frame, else an exact
/// rational.
fn recipe_rate(fps: f64) -> FrameRate {
    FrameRate::COMMON.iter().copied().find(|r| (r.as_f64() - fps).abs() < 0.02).unwrap_or_else(|| FrameRate::new((fps * 1000.0).round() as i64, 1000))
}

/// Clip name for a built layer: its name, its text, its image-slot label, else `Kind N`.
fn layer_clip_name(layer: &RecipeLayer, index: usize) -> String {
    if let Some(name) = &layer.name
        && !name.trim().is_empty()
    {
        return name.trim().to_string();
    }
    match layer.kind {
        LayerKind::Text => layer
            .text
            .as_deref()
            .and_then(|t| t.lines().next())
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| t.chars().take(40).collect())
            .unwrap_or_else(|| format!("Text {}", index + 1)),
        LayerKind::Image => format!("Image: {}", layer.label.as_deref().unwrap_or("slot")),
        LayerKind::Shape => format!("Shape {}", index + 1),
        LayerKind::Solid => format!("Background {}", index + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion_recipe::RECIPE_VERSION;

    const DEMO: &str = r#"{
        "version": 1,
        "name": "Intro",
        "canvas": { "width": 1080, "height": 1920, "fps": 30, "duration": 4.0 },
        "layers": [
            { "kind": "solid", "fill": [0.05, 0.05, 0.1, 1] },
            { "kind": "shape", "shape": "ellipse", "size": [400, 400], "fill": [1, 0.8, 0, 1], "position": [540, 500],
              "animate": [ { "param": "scale", "keys": [ { "time": 0, "value": 0 }, { "time": 0.5, "value": 1, "easing": "easeOut" } ] } ] },
            { "kind": "text", "text": "ماذا لو؟", "font": "Cairo", "font_size": 120, "color": [1, 1, 1, 1], "position": [540, 900], "opacity": 0.9,
              "animate": [ { "param": "position", "keys": [ { "time": 0, "value": [540, -300] }, { "time": 0.8, "value": [540, 900], "easing": "easeOut" } ] },
                           { "param": "fontSize", "keys": [ { "time": 0, "value": 60 }, { "time": 0.8, "value": 120 } ] } ] },
            { "kind": "image", "label": "hero", "position": [540, 1400], "size": [600, 400] }
        ]
    }"#;

    #[test]
    fn builds_one_layer_per_recipe_layer() {
        let recipe = parse_recipe(DEMO).expect("valid");
        let layers = build_layers(&recipe);
        assert_eq!(layers.len(), 4);
        assert!(layers.iter().all(|(fx, _)| graphic::is_layer(fx)));
    }

    #[test]
    fn text_layer_carries_text_style_and_transform() {
        let recipe = parse_recipe(DEMO).expect("valid");
        let layers = build_layers(&recipe);
        let (fx, _) = &layers[2];
        assert_eq!(fx.effect, graphic::TEXT_LAYER);
        assert_eq!(fx.f64_at("size", Tick::ZERO), 60.0, "fontSize starts at its first key");
        assert_eq!(fx.param("size").expect("size param").keyframes.len(), 2, "fontSize animation becomes keyframes");
        assert_eq!(fx.f64_at("tracking", Tick::ZERO), 0.0, "unset tracking stays default");
        assert_eq!(fx.f64_at("opacity", Tick::ZERO), 90.0, "0.9 becomes 90 percent");
        let text = fx.param("text").and_then(|p| match &p.value {
            ParamValue::Text(t) => Some(t.as_str()),
            _ => None,
        });
        assert_eq!(text, Some("ماذا لو؟"));
        let font = fx.param("font").and_then(|p| match &p.value {
            ParamValue::Text(t) => Some(t.as_str()),
            _ => None,
        });
        assert_eq!(font, Some("Cairo"));
    }

    #[test]
    fn animation_becomes_real_keyframes() {
        let recipe = parse_recipe(DEMO).expect("valid");
        let layers = build_layers(&recipe);
        let (fx, _) = &layers[2];
        let position = fx.param("position").expect("position param");
        assert_eq!(position.keyframes.len(), 2);
        assert_eq!(position.keyframes[0].time, Tick::ZERO);
        assert_eq!(position.keyframes[1].interp, filmcraft_project::Interpolation::EaseOut);
        let expected = FrameRate::FPS_30.snap_nearest(Tick::from_seconds_f64(0.8));
        assert_eq!(position.keyframes[1].time, expected);
        match &position.keyframes[1].value {
            ParamValue::Vec2(v) => {
                assert!((v.x - 540.0).abs() < 1e-9);
                assert!((v.y - 900.0).abs() < 1e-9);
            }
            other => panic!("position key must be a point, got {other:?}"),
        }
        let (shape, _) = &layers[1];
        let scale = shape.param("scale").expect("scale param");
        assert_eq!(scale.keyframes.len(), 2);
        assert_eq!(scale.keyframes[0].value, ParamValue::Float(0.0));
        assert_eq!(scale.keyframes[1].value, ParamValue::Float(100.0), "scale 1 becomes 100 percent");
    }

    #[test]
    fn solid_is_a_full_frame_rect_and_image_is_a_named_placeholder() {
        let recipe = parse_recipe(DEMO).expect("valid");
        let layers = build_layers(&recipe);
        let (solid, _) = &layers[0];
        assert_eq!(solid.effect, graphic::SHAPE_LAYER);
        match solid.param("size").map(|p| &p.value) {
            Some(ParamValue::Vec2(v)) => {
                assert!((v.x - 1080.0).abs() < 1e-9);
                assert!((v.y - 1920.0).abs() < 1e-9);
            }
            other => panic!("solid must be canvas-sized, got {other:?}"),
        }
        assert_eq!(solid.param("fill_color").map(|p| &p.value), Some(&ParamValue::Color([0.05, 0.05, 0.1, 1.0])));
        let (image, _) = &layers[3];
        assert_eq!(image.effect, graphic::SHAPE_LAYER);
    }

    #[test]
    fn recipe_rate_prefers_common_rates() {
        assert_eq!(recipe_rate(30.0), FrameRate::FPS_30);
        assert_eq!(recipe_rate(29.97), FrameRate::FPS_29_97);
        assert_eq!(recipe_rate(24.0), FrameRate::FPS_24);
        let odd = recipe_rate(37.0);
        assert!((odd.as_f64() - 37.0).abs() < 1e-9);
    }

    #[test]
    fn prompt_contains_description_canvas_and_format() {
        let p = build_prompt("عنوان يدخل من تحت", Some("a dark blue poster"), (1080, 1920, 30.0));
        assert!(p.contains("عنوان يدخل من تحت"));
        assert!(p.contains("1080 x 1920"));
        assert!(p.contains("\"version\": 1"));
        assert!(p.contains("reference image"));
        assert!(p.contains("easeOut"));
        let without = build_prompt("a title", None, (1920, 1080, 25.0));
        assert!(!without.contains("reference image"));
    }

    #[test]
    fn from_recipe_creates_a_new_sequence_with_clips_per_layer() {
        let mut s = Session::default();
        let before = s.project.sequences().count();
        let out = from_recipe(&mut s, DEMO, None).expect("from_recipe must succeed");
        assert_eq!(s.project.sequences().count(), before + 1);
        let seq_id = filmcraft_project::ItemId(out["sequence"].as_u64().expect("sequence id"));
        assert_eq!(s.state.active_sequence, Some(seq_id));
        let q = s.project.sequence(seq_id).expect("sequence exists");
        assert_eq!(q.settings.width, 1080);
        assert_eq!(q.settings.height, 1920);
        assert_eq!(q.settings.frame_rate, FrameRate::FPS_30);
        assert_eq!(q.video_tracks.len(), 4, "one track per layer");
        for (i, track) in q.video_tracks.iter().enumerate() {
            assert_eq!(track.items.len(), 1, "track {} holds its layer's clip", i + 1);
            let layers = graphic::layer_indices(&track.items[0].effects);
            assert_eq!(layers.len(), 1, "each clip holds exactly its own graphic layer");
        }
        // The text clip (track 3) animates: its position param has keyframes.
        let text_clip = &q.video_tracks[2].items[0];
        let li = graphic::layer_indices(&text_clip.effects)[0];
        let position = text_clip.effects[li].param("position").expect("position");
        assert_eq!(position.keyframes.len(), 2);
        // Undo removes the whole recipe as one step.
        let clips = out["clips"].as_array().expect("clips list").len();
        assert_eq!(clips, 4);
    }

    #[test]
    fn from_recipe_honors_an_explicit_name_and_does_not_touch_other_sequences() {
        let mut s = Session::default();
        let first = from_recipe(&mut s, DEMO, Some("First")).expect("first build");
        let second = from_recipe(&mut s, DEMO, Some("Second")).expect("second build");
        assert_ne!(first["sequence"], second["sequence"]);
        let first_id = filmcraft_project::ItemId(first["sequence"].as_u64().expect("id"));
        let q = s.project.sequence(first_id).expect("first sequence stays");
        assert_eq!(s.project.item(first_id).expect("item").name, "First");
        assert_eq!(q.video_tracks.len(), 4, "the earlier sequence is untouched");
    }

    #[test]
    fn from_recipe_rejects_a_bad_reply_without_creating_anything() {
        let mut s = Session::default();
        let before = s.project.sequences().count();
        let err = from_recipe(&mut s, "{ \"version\": 9 }", None).expect_err("must fail");
        assert!(err.to_string().contains("version"), "{err}");
        assert_eq!(s.project.sequences().count(), before);
        assert!(from_recipe(&mut s, "not json at all", None).is_err());
        assert_eq!(s.project.sequences().count(), before);
    }

    #[test]
    fn schema_version_is_pinned() {
        assert_eq!(RECIPE_VERSION, 1);
    }
}

#[cfg(test)]
mod reference_tests {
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

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];

    fn session(text: &str, with_key: bool) -> (Session, Arc<Mock>, String) {
        let dir = tmp_dir("motion-ref");
        let img = dir.join("ref.png");
        std::fs::write(&img, PNG).unwrap();
        let mut s = Session::default();
        if with_key {
            s.execute("gemini.setApiKey", json!({"key": "AIzaSy-MOCK-ONLY-KEY-0003"})).unwrap();
        }
        let reply = (200, json!({"candidates": [{"content": {"parts": [{"text": text}]}}]}).to_string());
        let m = Arc::new(Mock { calls: Mutex::new(Vec::new()), reply });
        s.gemini_transport = Some(m.clone());
        (s, m, img.to_string_lossy().to_string())
    }

    #[test]
    fn nothing_is_sent_without_confirm_send_for_this_call() {
        let (mut s, m, img) = session("a phone on black", true);
        assert!(s.execute("motion.describeReference", json!({"path": img})).is_err());
        assert!(s.execute("motion.describeReference", json!({"path": img, "confirmSend": false})).is_err());
        assert!(s.execute("motion.prompt", json!({"description": "x", "referencePath": img})).is_err());
        assert!(m.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn nothing_is_sent_without_a_user_key_or_for_a_non_image() {
        let (mut s, m, img) = session("a phone on black", false);
        assert!(s.execute("motion.describeReference", json!({"path": img, "confirmSend": true})).is_err());
        let (mut s2, m2, _) = session("a phone on black", true);
        let txt = tmp_dir("motion-ref-txt").join("a.txt");
        std::fs::write(&txt, b"hello").unwrap();
        assert!(s2.execute("motion.describeReference", json!({"path": txt.to_string_lossy(), "confirmSend": true})).is_err());
        assert!(m.calls.lock().unwrap().is_empty() && m2.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn the_request_carries_only_the_instruction_the_note_and_the_image() {
        let (mut s, m, img) = session("```\nOrange glow on black.\n\nA phone rises.\n```", true);
        let r = s.execute("motion.describeReference", json!({"path": img, "confirmSend": true, "instruction": "SaaS look"})).unwrap();
        assert_eq!(r["description"], "Orange glow on black. A phone rises.");
        let calls = m.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        let parts = calls[0]["contents"][0]["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts[0]["text"].as_str().unwrap().contains("User note: SaaS look"));
        assert_eq!(parts[1]["inline_data"]["mime_type"], "image/png");
        assert_eq!(calls[0].as_object().unwrap().len(), 2, "contents and generationConfig only");
    }

    #[test]
    fn the_description_goes_into_the_prompt_and_the_prompt_stays_buildable_without_an_image() {
        let (mut s, m, img) = session("Glass cards over an orange glow.", true);
        let r = s.execute("motion.prompt", json!({"description": "a phone rises", "referencePath": img, "confirmSend": true})).unwrap();
        assert_eq!(r["reference"], "Glass cards over an orange glow.");
        assert!(r["prompt"].as_str().unwrap().contains("(Glass cards over an orange glow.)"));
        assert_eq!(m.calls.lock().unwrap().len(), 1);
        let plain = s.execute("motion.prompt", json!({"description": "a phone rises", "reference": "dark, minimal"})).unwrap();
        assert!(plain.get("reference").is_none());
        assert!(plain["prompt"].as_str().unwrap().contains("(dark, minimal)"));
        assert_eq!(m.calls.lock().unwrap().len(), 1, "no image, no call");
    }

    #[test]
    fn an_empty_scene_sends_nothing() {
        let (mut s, m, img) = session("x", true);
        assert!(s.execute("motion.prompt", json!({"description": "  ", "referencePath": img, "confirmSend": true})).is_err());
        assert!(m.calls.lock().unwrap().is_empty());
    }
}
