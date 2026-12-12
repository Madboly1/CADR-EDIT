//! Making a project playable on this machine: which media needs a proxy, and the frame budget the
//! decision is made against.
//!
//! The rule is the preview bar's own (`filmcraft_render::preview`): a segment plays in real time
//! only while its per-frame cost stays under `REALTIME_BUDGET` times the frame duration. That cost
//! is an estimate timed on one machine, so a caller may pass the frame time actually measured
//! during playback instead: on a slower machine every cost is multiplied by however much slower it
//! is than the machine the table was timed on, and only a measurement knows that.

use std::sync::atomic::Ordering;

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
/// when its source is smaller than the sequence: there is nothing to cut it down from. A source the
/// sequence's own size is a candidate when the budget is missed, because a proxy saves more than
/// the downscale: it saves decoding the full frame, which on a machine with no usable GPU is the
/// larger half of the cost.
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
            if !m.info.video.as_ref().is_some_and(|v| v.width >= sw || v.height >= sh) {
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
    } else if let Some(ms) = s.measured_frame_ms {
        // No caller measurement: use what playback actually managed on this machine.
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

/// What "Create proxies automatically" would do on this sequence, for the one prompt the `ask`
/// setting shows: how many items, how many frames, and a rough time for the build.
pub fn offer(s: &Session) -> Value {
    let nothing = json!({"needed": false, "items": 0, "frames": 0, "seconds": 0});
    let Some(seq) = s.state.active_sequence else { return nothing };
    let Some(mut budget) = Budget::of(&s.project, seq) else { return nothing };
    if let Some(ms) = s.measured_frame_ms {
        budget = budget.measured(ms);
    }
    let cands = candidates(&s.project, seq, budget);
    if cands.is_empty() {
        return nothing;
    }
    let rate = s.project.sequence(seq).map(|q| q.settings.frame_rate).unwrap_or_default();
    let frames: i64 = cands.iter().filter_map(|c| s.project.item(c.item).and_then(|i| i.as_media())).map(|m| rate.frame_at(m.info.duration)).sum();
    // A quarter-size proxy encodes at least 20 frames a second on the machines this was measured
    // on, so this is an upper bound the prompt rounds up into "about a minute or two". The job
    // reports its own progress, and that is what the user watches once it runs.
    json!({
        "needed": true,
        "items": cands.len(),
        // Which items the offer covers: the prompt remembers this, so it asks again only when an
        // item that needs a proxy appears that it has not offered before.
        "itemIds": cands.iter().map(|c| c.item.0).collect::<Vec<u64>>(),
        "frames": frames,
        "seconds": (frames as f64 / 20.0).round(),
        "costMs": cands.iter().map(|c| c.cost_ms).fold(0.0f64, f64::max),
    })
}

/// One pass of the automatic proxy build (`prefs.media.auto_proxies` = `auto`), run once per UI
/// frame like the automatic preview render: it starts on a quiet app only, stops the moment the app
/// needs the machine, and stops for good if a write fails.
impl Session {
    pub fn auto_proxies(&mut self, busy: bool) -> Option<u64> {
        let now = web_time::Instant::now();
        let enabled = self.prefs.media.auto_proxies == "auto";
        let (mine, quiet, failed) = {
            let a = self.auto_proxy.lock().unwrap_or_else(|e| e.into_inner());
            (a.job, a.quiet, a.failed)
        };
        let ours = mine.and_then(|id| self.jobs.iter().find(|j| j.id == id)).map(|j| (j.progress.clone(), j.progress.finished.load(Ordering::Relaxed)));
        let other_job = self.export_queue.is_active() || self.jobs.iter().any(|j| Some(j.id) != mine && !j.progress.finished.load(Ordering::Relaxed));
        let quiet_for = quiet.map(|t| now.saturating_duration_since(t).as_secs_f64());
        let ready = enabled && !busy && !other_job && !failed && quiet_for.is_some_and(|q| q >= crate::previews::AUTO_DELAY_SECS);
        if !ready {
            // Playing, scrubbing, an export or another job: our build gives the machine back.
            if let Some((prog, done)) = &ours
                && !*done
            {
                prog.cancel.store(true, Ordering::Relaxed);
            }
            let mut a = self.auto_proxy.lock().unwrap_or_else(|e| e.into_inner());
            if !enabled || busy {
                a.quiet = None;
            }
            return None;
        }
        if let Some((_, done)) = &ours
            && !done
        {
            return None;
        }
        if let Some((prog, _)) = &ours {
            let bad = prog.error.lock().unwrap_or_else(|e| e.into_inner()).is_some();
            {
                let mut a = self.auto_proxy.lock().unwrap_or_else(|e| e.into_inner());
                a.job = None;
                if bad {
                    a.failed = true;
                }
            }
            if bad {
                return None;
            }
            // The build finished: read the proxies from now on, the way the manual command does.
            if !self.prefs.media.enable_proxies {
                let mut next = self.prefs.clone();
                next.media.enable_proxies = true;
                let _ = self.set_prefs(next);
            }
        }
        if quiet_for.is_none() {
            let mut a = self.auto_proxy.lock().unwrap_or_else(|e| e.into_inner());
            a.quiet = Some(now);
            return None;
        }
        let seq = self.state.active_sequence?;
        let mut budget = Budget::of(&self.project, seq)?;
        if let Some(ms) = self.measured_frame_ms {
            budget = budget.measured(ms);
        }
        let cands = candidates(&self.project, seq, budget);
        if cands.is_empty() {
            return None;
        }
        let items: Vec<u64> = cands.iter().map(|c| c.item.0).collect();
        let id = match crate::proxies::create(self, &json!({ "items": items, "wait": false })) {
            Ok(r) => r.get("job").and_then(Value::as_u64),
            Err(e) => {
                // A build that could not even start is a write that failed as far as this setting
                // goes: stay quiet and stop trying, rather than nagging on every frame.
                log::debug!("automatic proxies stopped: {e}");
                let mut a = self.auto_proxy.lock().unwrap_or_else(|e| e.into_inner());
                a.failed = true;
                return None;
            }
        };
        {
            let mut a = self.auto_proxy.lock().unwrap_or_else(|e| e.into_inner());
            a.job = id;
            a.quiet = None;
        }
        id
    }
}

/// The state one automatic proxy build keeps between passes.
#[derive(Debug, Default)]
pub struct AutoProxy {
    /// The job this started, while it is ours to watch and stop.
    pub(crate) job: Option<u64>,
    /// When the app was last busy: the build waits [`crate::previews::AUTO_DELAY_SECS`] after it.
    pub(crate) quiet: Option<web_time::Instant>,
    /// A write failed (or the build could not start): the automatic build stays off until restart.
    pub(crate) failed: bool,
}

fn proxy_offer(s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(offer(s))
}

pub fn commands() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "media.makePlayableHere",
            label: "Make This Project Playable Here",
            menu: &[],
            shortcut: None,
            params: r#"{"preset":"prores_proxy_quarter|prores_proxy_half|prores_lt_half|h264_quarter|h264_half"?,"destination":str?,"measuredMs":f64?,"wait":bool=false}"#,
            enabled: always,
            run: make_playable_here,
            journal: true,
            named: crate::commands::NamedKeys::NONE,
        },
        CommandSpec {
            id: "media.proxyOffer",
            label: "Proxy Offer",
            menu: &[],
            shortcut: None,
            params: "{}",
            enabled: always,
            run: proxy_offer,
            journal: false,
            named: crate::commands::NamedKeys::NONE,
        },
    ]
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
