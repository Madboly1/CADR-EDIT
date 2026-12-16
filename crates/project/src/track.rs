use super::HexColor;
use super::label::Label;
use super::sequence::bounded_time_range;
use super::{
    ClipId, Deserialize, EffectInstance, EssentialSound, GraphicMeta, ItemId, MarkerId, MixerStrip, MogrtClipState, MulticamSel, ParamValue, Serialize, Tick,
    TimeRange, TrackId, TransitionId, graphic, mask,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkerKind {
    #[default]
    Comment,
    Chapter,
    Segmentation,
    WebLink,
    /// Markers ▸ Add Flash Cue Marker… (a cue point for interactive / Flash-style playback; kept
    /// for interchange). Schema v11.
    FlashCue,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    /// Optional web address, separate from notes and retained when changing marker kind.
    /// Opening is explicit and must pass `marker_web_url`, including for imported projects.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// Optional user attribution. Empty in older projects; never inferred from the OS account.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// Exact sRGB marker color. None retains the existing preset and its display mapping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_color: Option<HexColor>,
    pub id: MarkerId,
    pub start: Tick,
    pub duration: Tick,
    pub name: String,
    pub comment: String,
    pub kind: MarkerKind,
    pub color: Label,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    #[default]
    Video,
    Audio,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioChannels {
    Mono,
    #[default]
    Stereo,
    Surround51,
    Adaptive,
}

/// A clip instance on a track.
fn is_zero_stream(stream: &usize) -> bool {
    *stream == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackItem {
    pub id: ClipId,
    pub item: ItemId,
    pub name: String,
    pub label: Label,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_label_color: Option<HexColor>,
    /// Timeline position (sequence ticks).
    pub start: Tick,
    /// Duration on the timeline.
    pub duration: Tick,
    /// Media time of the first frame shown.
    pub source_in: Tick,
    /// Playback speed (1.0 = 100%). Negative = reverse.
    pub speed: f64,
    #[serde(default)]
    pub reverse: bool,
    pub enabled: bool,
    /// Linked partner items (video ↔ audio of the same source).
    #[serde(default)]
    pub link: Option<u64>,
    #[serde(default)]
    pub group: Option<u64>,
    /// The clip this one follows (parenting): its Motion transform is applied to this clip too.
    /// A clip id, or None. Defaults to None so projects written before parenting open unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
    pub effects: Vec<EffectInstance>,
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// Clip gain in dB (Audio Gain dialog), separate from the Volume effect.
    #[serde(default)]
    pub gain_db: f64,
    /// Frame hold: media time frozen (Frame Hold Options).
    #[serde(default)]
    pub frame_hold: Option<Tick>,
    /// Scale to frame size (Set to Frame Size / Scale to Frame Size).
    #[serde(default)]
    pub scale_to_frame: bool,
    /// Essential Sound audio type and settings (audio clips).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub essential: Option<EssentialSound>,
    /// Multi-camera clip (a nested multi-camera source sequence): enabled flag and angle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicam: Option<MulticamSel>,
    /// Video Options ▸ Time Interpolation: how frames are made when the clip's speed is changed.
    #[serde(default, skip_serializing_if = "TimeInterpolation::is_default")]
    pub time_interpolation: TimeInterpolation,
    /// Speed/Duration ▸ Maintain Audio Pitch: at another speed the clip's audio is time-stretched
    /// and keeps its pitch, instead of being resampled (varispeed) and sounding higher or lower.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maintain_pitch: bool,
    /// Frame Hold Options ▸ Hold Filters: effects are evaluated at the held frame's time instead
    /// of animating through the hold.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold_filters: bool,
    /// Video Options ▸ Field Options… (stored; FilmCraft renders progressive frames).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_options: Option<FieldOptions>,
    /// Audio clips: the source channels this clip plays (0-based; one = mono on both sides, two =
    /// left/right). Empty = the first two channels (mono sources on both sides).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_channels: Vec<u16>,
    /// Audio stream within the media container (0 = the primary stream).
    #[serde(default, skip_serializing_if = "is_zero_stream")]
    pub audio_stream: usize,
    /// Graphic clips: roll / crawl, responsive time and the template the graphic came from
    /// ([`GraphicMeta`]). Schema v12.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphic: Option<Box<GraphicMeta>>,
    /// Motion Graphics Template (`.mogrt`) definition snapshot and per-clip user overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mogrt: Option<Box<MogrtClipState>>,
}

/// Time interpolation for speed-changed clips (Clip ▸ Video Options ▸ Time Interpolation).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TimeInterpolation {
    /// Show the nearest earlier source frame (repeats or drops frames).
    #[default]
    FrameSampling,
    /// Cross-fade the two source frames around the exact media time.
    FrameBlending,
    /// Motion-compensated in-between frames. Rendered as frame blending for now.
    OpticalFlow,
}

impl TimeInterpolation {
    pub const ALL: [TimeInterpolation; 3] = [TimeInterpolation::FrameSampling, TimeInterpolation::FrameBlending, TimeInterpolation::OpticalFlow];
    pub fn is_default(&self) -> bool {
        *self == TimeInterpolation::FrameSampling
    }
    pub fn name(self) -> &'static str {
        match self {
            TimeInterpolation::FrameSampling => "frameSampling",
            TimeInterpolation::FrameBlending => "frameBlending",
            TimeInterpolation::OpticalFlow => "opticalFlow",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            TimeInterpolation::FrameSampling => "Frame Sampling",
            TimeInterpolation::FrameBlending => "Frame Blending",
            TimeInterpolation::OpticalFlow => "Optical Flow",
        }
    }
    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(s) || t.label().eq_ignore_ascii_case(s))
    }
}

/// Field Options… (stored with the clip).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldOptions {
    pub reverse_field_dominance: bool,
    pub processing: FieldProcessing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldProcessing {
    #[default]
    None,
    AlwaysDeinterlace,
    FlickerRemoval,
}

impl TrackItem {
    pub fn end(&self) -> Tick {
        self.start + self.duration
    }
    pub fn range(&self) -> TimeRange {
        TimeRange::new(self.start, self.duration)
    }
    /// Media time displayed at timeline time `t` (ignores time remapping keyframes).
    pub fn source_time_at(&self, t: Tick) -> Tick {
        if let Some(h) = self.frame_hold {
            return h;
        }
        self.moving_source_time_at(t)
    }
    /// Media time at which effects and intrinsic attributes are evaluated at timeline time `t`: a
    /// frame hold freezes them only with Hold Filters on; otherwise they animate through the hold.
    pub fn effect_time_at(&self, t: Tick) -> Tick {
        match self.frame_hold {
            Some(h) if self.hold_filters => h,
            Some(_) => self.moving_source_time_at(t),
            None => self.source_time_at(t),
        }
    }
    /// Media time at timeline time `t` ignoring any frame hold.
    pub fn moving_source_time_at(&self, t: Tick) -> Tick {
        let rel = t - self.start;
        let ramp = self.speed_ramp_media();
        let span = |to: Tick| -> Tick {
            match &ramp {
                Some(keys) => Tick((Self::ramp_media_at(keys, self.source_in, to.0 as f64) - self.source_in.0 as f64).round() as i64),
                None => Tick((to.0 as f64 * self.speed.abs()).round() as i64),
            }
        };
        let scaled = span(rel);
        if self.reverse { self.source_in + span(self.duration) - scaled - Tick(1) } else { self.source_in + scaled }
    }
    /// The slowest speed a ramp integrates at: a 0% key would take forever to cross, so the curve
    /// is clamped a hair above a standstill and a hold is written as a repeat key instead.
    const MIN_RAMP_SPEED: f64 = 1e-3;
    /// The Time Remapping Speed keys as (clip-relative timeline time, media ticks per timeline
    /// tick), sorted, or `None` when the Speed has no keyframes. The keys are stored at media times
    /// (that is where the panel puts them), so each one is mapped back to the timeline time at which
    /// the clip shows it. A clip without a ramp keeps the plain constant-speed path, so a project
    /// that has no ramps opens and renders exactly as before.
    pub fn speed_ramp(&self) -> Option<Vec<(Tick, f64)>> {
        let keys = self.speed_ramp_media()?;
        let mut out = Vec::with_capacity(keys.len());
        for (m, s) in &keys {
            let rel = Self::ramp_time_at(&keys, self.source_in, m.0 as f64).clamp(0.0, self.duration.0 as f64);
            out.push((Tick(rel.round() as i64), *s));
        }
        Some(out)
    }
    /// The Speed keys as stored: (media time, media ticks per timeline tick), sorted. `None` when
    /// the Speed is static.
    fn speed_ramp_media(&self) -> Option<Vec<(Tick, f64)>> {
        let p = self.effect("time_remap")?.param("speed")?;
        if !p.is_animated() {
            return None;
        }
        let mut keys: Vec<(Tick, f64)> = p.keyframes.iter().map(|k| (k.time, (k.value.as_f64().unwrap_or(100.0) / 100.0).abs())).collect();
        keys.sort_by_key(|k| k.0);
        Some(keys)
    }
    /// Speed at clip-relative timeline time `rel`, for anything that draws the ramp (the Effect
    /// Controls curve) with the shape that plays.
    pub fn ramp_speed_at(&self, rel: Tick) -> Option<f64> {
        let keys = self.speed_ramp_media()?;
        let media = Self::ramp_media_at(&keys, self.source_in, rel.0 as f64);
        Some(Self::ramp_speed(&keys, media))
    }
    /// The slowest and fastest speed of a ramp, in percent, for the clip label. `None` when the
    /// clip has no Speed keyframes.
    pub fn speed_ramp_range(&self) -> Option<(f64, f64)> {
        let keys = self.speed_ramp_media()?;
        let lo = keys.iter().map(|k| k.1).fold(f64::INFINITY, f64::min);
        let hi = keys.iter().map(|k| k.1).fold(0.0, f64::max);
        Some((lo * 100.0, hi * 100.0))
    }
    /// Speed at media time `m` along a sorted ramp: straight lines between the keys, held before
    /// the first and after the last, so a ramp is smooth and the drawn curve is the played curve.
    fn ramp_speed(keys: &[(Tick, f64)], m: f64) -> f64 {
        let (m_first, s_first) = keys[0];
        if m <= m_first.0 as f64 {
            return s_first;
        }
        let (m_last, s_last) = keys[keys.len() - 1];
        if m >= m_last.0 as f64 {
            return s_last;
        }
        let i = match keys.binary_search_by(|k| (k.0.0 as f64).partial_cmp(&m).unwrap_or(std::cmp::Ordering::Equal)) {
            Ok(i) => return keys[i].1,
            Err(i) => i - 1,
        };
        let (m0, s0) = keys[i];
        let (m1, s1) = keys[i + 1];
        let span = (m1.0 - m0.0) as f64;
        if span <= 0.0 {
            return s1;
        }
        s0 + (s1 - s0) * ((m - m0.0 as f64) / span)
    }
    /// Media time the clip shows after `rel` timeline ticks, from `from` (its source in). The speed
    /// is linear in media time, so inside a segment the media time grows exponentially with time
    /// (`dm/dt = a + b*m` solved): exactly a speed ramp, at one `exp` per frame.
    fn ramp_media_at(keys: &[(Tick, f64)], from: Tick, rel: f64) -> f64 {
        let mut m = from.0 as f64;
        let mut left = rel;
        if left <= 0.0 {
            return m;
        }
        let (m_first, s_first) = keys[0];
        if m < m_first.0 as f64 {
            let s = s_first.max(Self::MIN_RAMP_SPEED);
            let need = (m_first.0 as f64 - m) / s;
            if left <= need {
                return m + left * s;
            }
            left -= need;
            m = m_first.0 as f64;
        }
        for w in keys.windows(2) {
            let (m0, s0) = (w[0].0.0 as f64, w[0].1.max(Self::MIN_RAMP_SPEED));
            let (m1, s1) = (w[1].0.0 as f64, w[1].1.max(Self::MIN_RAMP_SPEED));
            if m1 <= m0 {
                continue;
            }
            if m < m0 {
                m = m0;
            }
            let b = (s1 - s0) / (m1 - m0);
            let a = s0 - b * m0;
            let span = if b.abs() < 1e-12 { (m1 - m0) / s0 } else { (s1 / s0).ln() / b };
            if left <= span {
                return if b.abs() < 1e-12 { m + left * s0 } else { (s0 / b) * (b * left).exp() - a / b };
            }
            left -= span;
            m = m1;
        }
        m + left * keys[keys.len() - 1].1.max(Self::MIN_RAMP_SPEED)
    }
    /// The timeline ticks it takes to reach media time `m` from `from`: the inverse of
    /// [`Self::ramp_media_at`].
    fn ramp_time_at(keys: &[(Tick, f64)], from: Tick, m: f64) -> f64 {
        let at = from.0 as f64;
        if m <= at {
            return 0.0;
        }
        let mut t = 0.0;
        let (m_first, s_first) = keys[0];
        if at < m_first.0 as f64 {
            let s = s_first.max(Self::MIN_RAMP_SPEED);
            if m <= m_first.0 as f64 {
                return (m - at) / s;
            }
            t += (m_first.0 as f64 - at) / s;
        }
        for w in keys.windows(2) {
            let (m0, s0) = (w[0].0.0 as f64, w[0].1.max(Self::MIN_RAMP_SPEED));
            let (m1, s1) = (w[1].0.0 as f64, w[1].1.max(Self::MIN_RAMP_SPEED));
            if m1 <= m0 {
                continue;
            }
            let b = (s1 - s0) / (m1 - m0);
            if m <= m1 {
                let speed = Self::ramp_speed(keys, m).max(Self::MIN_RAMP_SPEED);
                return t + if b.abs() < 1e-12 { (m - m0) / s0 } else { (speed / s0).ln() / b };
            }
            t += if b.abs() < 1e-12 { (m1 - m0) / s0 } else { (s1 / s0).ln() / b };
        }
        t + (m - keys[keys.len() - 1].0.0 as f64) / keys[keys.len() - 1].1.max(Self::MIN_RAMP_SPEED)
    }
    /// The timeline time whose media time is `media`: the inverse of [`Self::moving_source_time_at`].
    /// `None` when the clip has no speed (nothing maps back) or the media time lies outside it.
    pub fn timeline_time_at(&self, media: Tick) -> Option<Tick> {
        let ramp = self.speed_ramp_media();
        let speed = self.speed.abs();
        if ramp.is_none() && speed <= f64::EPSILON {
            return None;
        }
        let consumed = match &ramp {
            Some(keys) => Self::ramp_media_at(keys, self.source_in, self.duration.0 as f64) - self.source_in.0 as f64,
            None => (self.duration.0 as f64 * speed).round(),
        };
        let target = if self.reverse { consumed - (media - self.source_in).0 as f64 - 1.0 } else { (media - self.source_in).0 as f64 };
        let rel = match &ramp {
            Some(keys) => Tick(Self::ramp_time_at(keys, self.source_in, self.source_in.0 as f64 + target).round() as i64),
            None => Tick((target / speed).round() as i64),
        };
        let t = self.start + rel;
        (t >= self.start && t < self.end()).then_some(t)
    }
    /// Media time consumed by the item (the source out point).
    pub fn source_out(&self) -> Tick {
        let consumed = match self.speed_ramp_media() {
            Some(keys) => Tick((Self::ramp_media_at(&keys, self.source_in, self.duration.0 as f64) - self.source_in.0 as f64).round() as i64),
            None => Tick((self.duration.0 as f64 * self.speed.abs()).round() as i64),
        };
        self.source_in + consumed
    }
    pub fn effect(&self, id: &str) -> Option<&EffectInstance> {
        self.effects.iter().find(|e| e.effect == id)
    }
    pub fn effect_mut(&mut self, id: &str) -> Option<&mut EffectInstance> {
        self.effects.iter_mut().find(|e| e.effect == id)
    }
    /// Standard (non-intrinsic) effects applied, for the fx badge.
    /// The Opacity effect has masks (the layer is cut out before Motion).
    pub fn has_opacity_masks(&self) -> bool {
        self.effect("opacity").is_some_and(|e| e.enabled && e.masks.iter().any(|m| m.mode != mask::MaskMode::None))
    }
    /// Whether a graphic layer of this clip carries masks: After Effects puts masks on the layer
    /// itself, so a shape or text layer masks its own pixels, not one effect's output.
    pub fn has_graphic_masks(&self) -> bool {
        self.effects.iter().any(|e| graphic::is_layer(e) && e.enabled && e.masks.iter().any(|m| m.mode != mask::MaskMode::None))
    }
    pub fn has_standard_effects(&self) -> bool {
        self.effects.iter().any(|e| e.def().is_some_and(|d| !d.intrinsic) && !graphic::is_layer(e))
    }
    /// The graphic layers (text / shape) of a graphic clip, in paint order (first = back).
    pub fn graphic_layers(&self) -> impl Iterator<Item = &EffectInstance> {
        self.effects.iter().filter(|e| graphic::is_layer(e))
    }
    pub fn has_modified_intrinsics(&self) -> bool {
        self.effects.iter().any(|e| {
            e.def().is_some_and(|d| d.intrinsic)
                && (e.is_animated()
                    || !e.masks.is_empty()
                    || e.def().is_some_and(|d| d.params.iter().any(|p| e.params.get(p.id).is_some_and(|v| !param_eq_default(&v.value, &p.default)))))
        })
    }
}

fn param_eq_default(v: &ParamValue, d: &ParamValue) -> bool {
    match (v, d) {
        (ParamValue::Vec2(_), ParamValue::Vec2(dd)) if dd.x.is_nan() => true,
        _ => v == d,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionAlign {
    #[default]
    CenterAtCut,
    StartAtCut,
    EndAtCut,
}

/// A transition on a track. `at` is the cut point (or clip edge for single-sided transitions).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub id: TransitionId,
    pub effect: EffectInstance,
    /// Timeline range covered by the transition.
    pub start: Tick,
    pub duration: Tick,
    /// Outgoing clip (left) and incoming clip (right); one may be None (fade from/to nothing).
    pub from: Option<ClipId>,
    pub to: Option<ClipId>,
    pub align: TransitionAlign,
    #[serde(default)]
    pub reverse: bool,
}

impl Transition {
    pub fn end(&self) -> Tick {
        self.start + self.duration
    }
    pub fn range(&self) -> TimeRange {
        TimeRange::new(self.start, self.duration)
    }
    /// Progress 0..1 at timeline `t`.
    pub fn progress(&self, t: Tick) -> f64 {
        if self.duration.0 <= 0 {
            return 1.0;
        }
        (((t - self.start).0 as f64) / self.duration.0 as f64).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub kind: TrackKind,
    pub name: String,
    pub items: Vec<TrackItem>,
    pub transitions: Vec<Transition>,
    pub locked: bool,
    pub sync_lock: bool,
    /// Video: eye (output) toggle. Audio: not muted.
    pub enabled: bool,
    pub muted: bool,
    pub solo: bool,
    /// Audio track channel format.
    pub channels: AudioChannels,
    /// Audio track volume (dB) and pan (-100..100) for the Track Mixer.
    pub volume_db: f64,
    pub pan: f64,
    /// Track-level audio effects (mixer inserts, slots 1–5; `EffectInstance::post_fader` picks the side).
    #[serde(default)]
    pub effects: Vec<EffectInstance>,
    /// Audio Track Mixer state: automation mode and lanes, sends, output, record arm.
    #[serde(default)]
    pub mixer: MixerStrip,
    /// Colour label tinting the track's header and lane background (`None` = no colour).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
}

impl Track {
    pub fn new(id: TrackId, kind: TrackKind, name: String) -> Self {
        Self {
            id,
            kind,
            name,
            items: Vec::new(),
            transitions: Vec::new(),
            locked: false,
            sync_lock: true,
            enabled: true,
            muted: false,
            solo: false,
            channels: AudioChannels::Stereo,
            volume_db: 0.0,
            pan: 0.0,
            effects: Vec::new(),
            mixer: MixerStrip::default(),
            label: None,
        }
    }
    pub fn end(&self) -> Tick {
        self.items.iter().map(|i| i.end()).max().unwrap_or(Tick::ZERO)
    }
    /// Item covering time `t`.
    pub fn item_at(&self, t: Tick) -> Option<&TrackItem> {
        // items are sorted by start
        let idx = self.items.partition_point(|i| i.start <= t);
        idx.checked_sub(1).map(|i| &self.items[i]).filter(|i| t < i.end())
    }
    pub fn item(&self, id: ClipId) -> Option<&TrackItem> {
        self.items.iter().find(|i| i.id == id)
    }
    pub fn item_mut(&mut self, id: ClipId) -> Option<&mut TrackItem> {
        self.items.iter_mut().find(|i| i.id == id)
    }
    pub fn sort(&mut self) {
        self.items.sort_by_key(|i| i.start);
        self.transitions.sort_by_key(|t| t.start);
    }
    /// Invariant check: items do not overlap.
    pub fn check(&self) -> Result<(), String> {
        // Validate before calling end(), including on a single-item track.
        self.check_bounds()?;
        for w in self.items.windows(2) {
            if w[0].end() > w[1].start {
                return Err(format!("{}: items {:?} and {:?} overlap", self.name, w[0].id, w[1].id));
            }
        }
        for i in &self.items {
            if i.duration.0 <= 0 {
                return Err(format!("{}: item {:?} has non-positive duration", self.name, i.id));
            }
        }
        Ok(())
    }
    /// Only the value bounds that keep timeline arithmetic from overflowing (no structural rules
    /// such as overlap or positive duration); what a loaded project must satisfy.
    pub fn check_bounds(&self) -> Result<(), String> {
        for item in &self.items {
            if !bounded_time_range(item.start, item.duration) {
                return Err(format!("{}: item {:?} is outside supported time bounds", self.name, item.id));
            }
        }
        for transition in &self.transitions {
            if !bounded_time_range(transition.start, transition.duration) {
                return Err(format!("{}: transition {:?} is outside supported time bounds", self.name, transition.id));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod ramp_tests {
    use super::*;

    /// A flat ramp is the constant-speed path: the media time advances at that speed, tick for tick.
    #[test]
    fn a_flat_ramp_is_the_constant_speed() {
        let keys = [(Tick(1000), 2.0), (Tick(2000), 2.0)];
        for rel in [0.0, 1.0, 37.0, 500.0, 1400.0] {
            let ramped = TrackItem::ramp_media_at(&keys, Tick(1000), rel);
            let constant = 1000.0 + rel * 2.0;
            assert!((ramped - constant).abs() <= 1.0, "at {rel}: {ramped} vs {constant}");
        }
    }

    /// 100% then a straight climb to 400%: the media time is smooth, and it covers more ground than
    /// a flat 100% clip in the same time.
    #[test]
    fn a_ramp_covers_more_media_as_it_climbs() {
        let keys = [(Tick(0), 1.0), (Tick(500), 1.0), (Tick(1500), 4.0)];
        let flat = TrackItem::ramp_media_at(&[(Tick(0), 1.0), (Tick(2000), 1.0)], Tick(0), 700.0);
        let ramped = TrackItem::ramp_media_at(&keys, Tick(0), 700.0);
        assert!((flat - 700.0).abs() < 1e-6, "a flat ramp is the constant speed: {flat}");
        assert!(ramped > flat, "the climb covers more: {ramped} vs {flat}");
        let speed = TrackItem::ramp_speed(&keys, ramped);
        assert!(speed > 1.0 && speed < 4.0, "halfway up the ramp: {speed}");
    }

    /// Media time maps back to the time it came from: the inverse of the ramp.
    #[test]
    fn time_maps_back_through_a_ramp() {
        let keys = [(Tick(0), 1.0), (Tick(240), 1.0), (Tick(720), 0.25)];
        for rel in [0.0, 60.0, 240.0, 300.0, 480.0, 719.0] {
            let media = TrackItem::ramp_media_at(&keys, Tick(0), rel);
            let back = TrackItem::ramp_time_at(&keys, Tick(0), media);
            assert!((back - rel).abs() <= 1.0, "at {rel} media {media} came back as {back}");
        }
    }
}
