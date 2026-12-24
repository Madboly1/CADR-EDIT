//! Frames warmed around the playhead while the transport is stopped.
//!
//! On a weak machine the first frames of every play come from a cold decoder, because the cache
//! holds little more than the frame under the playhead. Once the playhead has been still for a
//! moment, the monitor asks the frame pool for the frames just ahead of it at the preview scale,
//! at the lowest priority, so pressing play starts from a cache instead of a decode.
//!
//! Warming is bounded and gives way to everything else: it never runs while playing or scrubbing,
//! never when the pool already has work queued, never while the window is in the background, and
//! it asks for one span per playhead and project revision, so an edit or a move does not repeat
//! it. [`Warm::targets`] is the whole decision, which keeps it testable without a frame pool.

/// Frames after the playhead to warm (one second at 24 fps).
pub const WARM_FRAMES: i64 = 24;
/// How long the playhead has to stay still before warming starts (seconds).
pub const IDLE_S: f64 = 0.35;

/// What the app is doing, as the warmer sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transport {
    pub playing: bool,
    pub scrubbing: bool,
    /// The frame pool already has work: it would only make what the user waits for slower.
    pub queue_busy: bool,
    /// The window is in front: decoding for a window he is not looking at spends a slow machine's
    /// CPU for nothing.
    pub focused: bool,
}

impl Transport {
    /// Nothing to warm: the transport owns the pool, or nobody is looking.
    fn busy(&self) -> bool {
        self.playing || self.scrubbing || self.queue_busy || !self.focused
    }
}

/// Where the warmer stands: the playhead it last saw, when it came to rest, and the span it
/// already asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Warm {
    last_playhead: Option<i64>,
    still_since: Option<f64>,
    warmed: Option<(i64, u64)>,
    /// Frames asked for since the app started (`perf.stats` reports it, and the UI test reads it).
    pub asked: u64,
}

impl Warm {
    /// How many frames after the playhead to ask for now: `0` means warm nothing.
    pub fn targets(&mut self, now: f64, playhead: i64, revision: u64, t: Transport) -> i64 {
        if t.busy() {
            // the transport churns the cache: whatever was warm may be gone when it stops
            self.still_since = None;
            self.warmed = None;
            return 0;
        }
        if self.last_playhead != Some(playhead) {
            self.last_playhead = Some(playhead);
            self.still_since = Some(now);
            self.warmed = None;
            return 0;
        }
        // a stopped transport clears the clock: start it again from this frame
        let Some(since) = self.still_since else {
            self.still_since = Some(now);
            return 0;
        };
        if now - since < IDLE_S {
            return 0;
        }
        if self.warmed == Some((playhead, revision)) {
            return 0;
        }
        self.warmed = Some((playhead, revision));
        self.asked += WARM_FRAMES as u64;
        WARM_FRAMES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A still, focused window with an idle pool.
    fn idle() -> Transport {
        Transport { focused: true, ..Transport::default() }
    }

    #[test]
    fn a_still_playhead_warms_once_after_the_idle_delay() {
        let mut w = Warm::default();
        assert_eq!(w.targets(0.0, 100, 1, idle()), 0, "the first sight of a playhead only starts the clock");
        assert_eq!(w.targets(0.1, 100, 1, idle()), 0, "still inside the idle delay");
        assert_eq!(w.targets(IDLE_S, 100, 1, idle()), WARM_FRAMES, "once it has been still long enough");
        assert_eq!(w.targets(9.0, 100, 1, idle()), 0, "the same playhead and revision are warmed once");
    }

    #[test]
    fn moving_the_playhead_starts_the_clock_again() {
        let mut w = Warm::default();
        assert_eq!(w.targets(0.0, 100, 1, idle()), 0);
        assert_eq!(w.targets(1.0, 100, 1, idle()), WARM_FRAMES);
        assert_eq!(w.targets(1.1, 140, 1, idle()), 0, "a move restarts the idle delay");
        assert_eq!(w.targets(1.2, 140, 1, idle()), 0);
        assert_eq!(w.targets(2.0, 140, 1, idle()), WARM_FRAMES, "and warms the new place");
    }

    #[test]
    fn an_edit_warms_the_same_playhead_again() {
        let mut w = Warm::default();
        assert_eq!(w.targets(0.0, 100, 1, idle()), 0);
        assert_eq!(w.targets(1.0, 100, 1, idle()), WARM_FRAMES);
        assert_eq!(w.targets(1.1, 100, 2, idle()), WARM_FRAMES, "an edit changes the frames ahead, so they are asked for again");
        assert_eq!(w.targets(1.2, 100, 2, idle()), 0, "and only once per revision");
    }

    #[test]
    fn a_window_in_the_background_warms_nothing() {
        let mut w = Warm::default();
        let behind = Transport::default();
        assert_eq!(w.targets(0.0, 100, 1, behind), 0);
        assert_eq!(w.targets(1.0, 100, 1, behind), 0, "he is in another app");
        assert_eq!(w.targets(1.1, 100, 1, idle()), 0, "coming back starts the idle delay again");
        assert_eq!(w.targets(2.0, 100, 1, idle()), WARM_FRAMES);
    }

    #[test]
    fn warming_resumes_after_the_transport_stops() {
        let mut w = Warm::default();
        assert_eq!(w.targets(0.0, 100, 1, idle()), 0);
        assert_eq!(w.targets(1.0, 100, 1, idle()), WARM_FRAMES, "warm while he is parked");
        // he plays from here: the clock is cleared, and the playhead ends up back on this frame
        assert_eq!(w.targets(2.0, 100, 1, Transport { playing: true, ..idle() }), 0);
        assert_eq!(w.targets(3.0, 100, 1, idle()), 0, "the clock starts again from here");
        assert_eq!(w.targets(3.0 + IDLE_S, 100, 1, idle()), WARM_FRAMES, "and the frames are warm again after a play, which churned the cache");
    }

    #[test]
    fn playing_scrubbing_or_a_busy_pool_warms_nothing() {
        let mut w = Warm::default();
        assert_eq!(w.targets(0.0, 100, 1, Transport { playing: true, ..idle() }), 0);
        assert_eq!(w.targets(1.0, 100, 1, Transport { scrubbing: true, ..idle() }), 0, "a scrub owns the pool");
        assert_eq!(w.targets(2.0, 100, 1, Transport { queue_busy: true, ..idle() }), 0, "a busy pool is left alone");
        assert_eq!(w.targets(2.1, 100, 1, idle()), 0, "and the clock starts again after it clears");
        assert_eq!(w.targets(3.0, 100, 1, idle()), WARM_FRAMES);
    }
}
