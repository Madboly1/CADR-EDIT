//! Frames warmed around the playhead while the transport is stopped.
//!
//! On a weak machine the first frames of every play come from a cold decoder, because the cache
//! holds little more than the frame under the playhead. Once the playhead has been still for a
//! moment, the monitor asks the frame pool for the frames just ahead of it at the preview scale,
//! at the lowest priority, so pressing play starts from a cache instead of a decode.
//!
//! Warming is bounded and gives way to everything else: it never runs while playing or scrubbing,
//! never when the pool already has work queued, and it asks for one span per playhead and project
//! revision, so an edit or a move does not repeat it. [`Warm::targets`] is the whole decision,
//! which keeps it testable without a frame pool.

/// Frames after the playhead to warm (one second at 24 fps).
pub const WARM_FRAMES: i64 = 24;
/// How long the playhead has to stay still before warming starts (seconds).
pub const IDLE_S: f64 = 0.35;

/// Where the warmer stands: the playhead it last saw, when it came to rest, and the span it
/// already asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Warm {
    last_playhead: Option<i64>,
    still_since: Option<f64>,
    warmed: Option<(i64, u64)>,
}

impl Warm {
    /// How many frames after the playhead to ask for now: `0` means warm nothing.
    ///
    /// `queue_busy` is the frame pool already having work; a busy pool would only make the frames
    /// the user is waiting for slower.
    pub fn targets(&mut self, now: f64, playhead: i64, revision: u64, playing: bool, scrubbing: bool, queue_busy: bool) -> i64 {
        if playing || scrubbing || queue_busy {
            self.still_since = None;
            return 0;
        }
        if self.last_playhead != Some(playhead) {
            self.last_playhead = Some(playhead);
            self.still_since = Some(now);
            self.warmed = None;
            return 0;
        }
        if now - self.still_since.unwrap_or(now) < IDLE_S {
            return 0;
        }
        if self.warmed == Some((playhead, revision)) {
            return 0;
        }
        self.warmed = Some((playhead, revision));
        WARM_FRAMES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_still_playhead_warms_once_after_the_idle_delay() {
        let mut w = Warm::default();
        assert_eq!(w.targets(0.0, 100, 1, false, false, false), 0, "the first sight of a playhead only starts the clock");
        assert_eq!(w.targets(0.1, 100, 1, false, false, false), 0, "still inside the idle delay");
        assert_eq!(w.targets(IDLE_S, 100, 1, false, false, false), WARM_FRAMES, "once it has been still long enough");
        assert_eq!(w.targets(9.0, 100, 1, false, false, false), 0, "the same playhead and revision are warmed once");
    }

    #[test]
    fn moving_the_playhead_starts_the_clock_again() {
        let mut w = Warm::default();
        assert_eq!(w.targets(0.0, 100, 1, false, false, false), 0);
        assert_eq!(w.targets(1.0, 100, 1, false, false, false), WARM_FRAMES);
        assert_eq!(w.targets(1.1, 140, 1, false, false, false), 0, "a move restarts the idle delay");
        assert_eq!(w.targets(1.2, 140, 1, false, false, false), 0);
        assert_eq!(w.targets(2.0, 140, 1, false, false, false), WARM_FRAMES, "and warms the new place");
    }

    #[test]
    fn an_edit_warms_the_same_playhead_again() {
        let mut w = Warm::default();
        assert_eq!(w.targets(0.0, 100, 1, false, false, false), 0);
        assert_eq!(w.targets(1.0, 100, 1, false, false, false), WARM_FRAMES);
        assert_eq!(w.targets(1.1, 100, 2, false, false, false), 0, "a new revision waits for the idle delay");
        assert_eq!(w.targets(2.0, 100, 2, false, false, false), WARM_FRAMES, "the frames under the new revision are warm too");
    }

    #[test]
    fn playing_scrubbing_or_a_busy_pool_warms_nothing() {
        let mut w = Warm::default();
        assert_eq!(w.targets(0.0, 100, 1, true, false, false), 0);
        assert_eq!(w.targets(1.0, 100, 1, false, true, false), 0, "a scrub owns the pool");
        assert_eq!(w.targets(2.0, 100, 1, false, false, true), 0, "a busy pool is left alone");
        assert_eq!(w.targets(2.1, 100, 1, false, false, false), 0, "and the clock starts again after it clears");
        assert_eq!(w.targets(3.0, 100, 1, false, false, false), WARM_FRAMES);
    }
}
