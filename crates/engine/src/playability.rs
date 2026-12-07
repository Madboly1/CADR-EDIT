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
