//! Making a project playable on this machine: which media needs a proxy, and the frame budget the
//! decision is made against.
//!
//! The rule is the preview bar's own (`filmcraft_render::preview`): a segment plays in real time
//! only while its per-frame cost stays under `REALTIME_BUDGET` times the frame duration. That cost
//! is an estimate timed on one machine, so a caller may pass the frame time actually measured
//! during playback instead: on a slower machine every cost is multiplied by however much slower it
//! is than the machine the table was timed on, and only a measurement knows that.

use filmcraft_project::{ItemId, MediaRef, Project};
use filmcraft_render::preview::{REALTIME_BUDGET, Segment, video_segments};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, bool_p, str_p};
use crate::{EngineError, Result, Session};

/// The frame budget a sequence is judged against, and this machine's own measurement when there is
/// one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    /// The sequence's frame duration times `REALTIME_BUDGET`, in milliseconds.
    pub budget_ms: f64,
    /// Median frame time measured during playback here, in ms. None: judge by the estimate.
    pub measured_ms: Option<f64>,
}

impl Budget {
    /// The budget of `project`'s sequence `seq`.
    pub fn of(project: &Project, seq: ItemId) -> Option<Self> {
        let q = project.sequence(seq)?;
        let ms = q.settings.frame_rate.frame_duration().seconds() * 1000.0;
        Some(Self { budget_ms: ms * REALTIME_BUDGET, measured_ms: None })
    }

    /// The same budget, judged against what playback measured on this machine.
    pub fn measured(self, ms: f64) -> Self {
        Self { measured_ms: Some(ms), ..self }
    }

    /// Whether one frame of this segment misses the budget.
    pub fn misses(&self, seg: &Segment) -> bool {
        self.measured_ms.unwrap_or(seg.cost_ms) > self.budget_ms
    }
}

/// A media item worth proxying, and the evidence for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub item: ItemId,
    /// Frames of the sequence where it sits in a segment that misses the budget.
    pub frames: i64,
    /// The dearest per-frame estimate among those segments, in ms.
    pub cost_ms: f64,
}

/// File media in `seq` that misses `budget`, the biggest contributor first.
///
/// An item is skipped when it already has a proxy, when it is a generator rather than a file, and
/// when its source is no larger than the sequence: a smaller copy of a source that already fits the
/// sequence buys nothing and only costs disk.
pub fn candidates(project: &Project, seq: ItemId, budget: Budget) -> Vec<Candidate> {
    let Some(q) = project.sequence(seq) else { return Vec::new() };
    let (sw, sh) = (q.settings.width, q.settings.height);
    let mut out: Vec<Candidate> = Vec::new();
    for seg in video_segments(project, seq) {
        if !budget.misses(&seg) {
            continue;
        }
        for clip in &seg.clips {
            let Some(ti) = q.video_tracks.iter().flat_map(|t| t.items.iter()).find(|i| i.id == *clip) else { continue };
            let Some(m) = project.item(ti.item).and_then(|i| i.as_media()) else { continue };
            if !matches!(m.media, MediaRef::File { .. }) || m.proxy.is_some() {
                continue;
            }
            if !m.info.video.as_ref().is_some_and(|v| v.width > sw || v.height > sh) {
                continue;
            }
            match out.iter_mut().find(|c| c.item == ti.item) {
                Some(c) => {
                    c.frames += seg.frames;
                    c.cost_ms = c.cost_ms.max(seg.cost_ms);
                }
                None => out.push(Candidate { item: ti.item, frames: seg.frames, cost_ms: seg.cost_ms }),
            }
        }
    }
    out.sort_by(|a, b| b.frames.cmp(&a.frames).then(b.cost_ms.total_cmp(&a.cost_ms)));
    out
}

/// `media.makePlayableHere {preset?, destination?, measuredMs?, wait?}`: proxy the media that
/// misses this machine's frame budget, then turn proxies on so playback uses them. Export keeps
/// reading the originals.
pub fn make_playable_here(s: &mut Session, p: &Value) -> Result<Value> {
    let Some(seq) = s.state.active_sequence else { return Err(bad("media.makePlayableHere", "no sequence is open")) };
    let Some(mut budget) = Budget::of(&s.project, seq) else { return Err(bad("media.makePlayableHere", "no sequence is open")) };
    if let Some(ms) = p.get("measuredMs").and_then(Value::as_f64) {
        budget = budget.measured(ms);
    }
    let cands = candidates(&s.project, seq, budget);
    if cands.is_empty() {
        return Ok(json!({
            "proxied": 0,
            "candidates": [],
            "enabled": s.prefs.media.enable_proxies,
            "note": "this sequence keeps up on this machine, so nothing needs a proxy",
        }));
    }
    let mut args = json!({
        "items": cands.iter().map(|c| json!(c.item.0)).collect::<Vec<_>>(),
        "wait": bool_p(p, "wait").unwrap_or(false),
    });
    if let Some(pr) = str_p(p, "preset") {
        args["preset"] = json!(pr);
    }
    if let Some(d) = str_p(p, "destination") {
        args["destination"] = json!(d);
    }
    let job = crate::proxies::create(s, &args)?;
    if !s.prefs.media.enable_proxies {
        let mut next = s.prefs.clone();
        next.media.enable_proxies = true;
        s.set_prefs(next).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
    }
    Ok(json!({
        "proxied": cands.len(),
        "candidates": cands.iter().map(|c| json!({"item": c.item.0, "frames": c.frames, "costMs": c.cost_ms})).collect::<Vec<_>>(),
        "job": job,
        "enabled": true,
        "playbackRes": "half",
    }))
}

pub fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "media.makePlayableHere",
        label: "Make This Project Playable Here",
        menu: &[],
        shortcut: None,
        params: r#"{"preset":"prores_proxy_quarter|prores_proxy_half|prores_lt_half|h264_quarter|h264_half"?,"destination":str?,"measuredMs":f64?,"wait":bool=false}"#,
        enabled: always,
        run: make_playable_here,
        journal: true,
        named: crate::commands::NamedKeys::NONE,
    }]
}

/// What an import does about playback, per Settings ▸ Media ▸ Create proxies automatically.
///
/// `off` does nothing, `ask` reports what would be proxied so the frontend can offer the action,
/// and `auto` runs it. None means there is nothing to say: nothing imported, no sequence open, or
/// nothing that misses the budget.
pub fn after_import(s: &mut Session, imported: &[ItemId]) -> Option<Value> {
    let mode = s.prefs.media.auto_proxies.clone();
    if mode == "off" || imported.is_empty() {
        return None;
    }
    let seq = s.state.active_sequence?;
    let budget = Budget::of(&s.project, seq)?;
    let cands = candidates(&s.project, seq, budget);
    if cands.is_empty() {
        return None;
    }
    let list: Vec<Value> = cands.iter().map(|c| json!({"item": c.item.0, "frames": c.frames, "costMs": c.cost_ms})).collect();
    if mode != "auto" {
        return Some(json!({"ask": true, "candidates": list}));
    }
    match make_playable_here(s, &json!({})) {
        Ok(v) => Some(json!({"auto": true, "result": v, "candidates": list})),
        Err(e) => Some(json!({"auto": true, "error": e.to_string(), "candidates": list})),
    }
}
