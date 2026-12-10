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
        let ramp = self.speed_ramp();
        let span = |to: Tick| -> Tick {
            match &ramp {
                Some(keys) => Tick(Self::ramp_span(keys, Tick::ZERO, to).round() as i64),
                None => Tick((to.0 as f64 * self.speed.abs()).round() as i64),
            }
        };
        let scaled = span(rel);
        if self.reverse { self.source_in + span(self.duration) - scaled - Tick(1) } else { self.source_in + scaled }
    }
    /// The Time Remapping Speed keys as (clip-relative time, media ticks per timeline tick),
    /// sorted, or `None` when the Speed has no keyframes. A clip without a ramp keeps the plain
    /// constant-speed path, so a project that has no ramps opens and renders exactly as before.
    fn speed_ramp(&self) -> Option<Vec<(Tick, f64)>> {
        let p = self.effect("time_remap")?.param("speed")?;
        if !p.is_animated() {
            return None;
        }
        let mut keys: Vec<(Tick, f64)> = p.keyframes.iter().map(|k| (k.time, (k.value.as_f64().unwrap_or(100.0) / 100.0).abs())).collect();
        keys.sort_by_key(|k| k.0);
        Some(keys)
    }
    /// Speed (media ticks per timeline tick) at clip-relative time `rel` along a sorted ramp. The
    /// curve is read as straight lines between keys, so the media time is smooth: quadratic on a
    /// ramp, linear on a hold, and the curve the panel draws is the curve that plays.
    fn ramp_speed(keys: &[(Tick, f64)], rel: Tick) -> f64 {
        let (t_first, s_first) = keys[0];
        if rel <= t_first {
            return s_first;
        }
        let (t_last, s_last) = keys[keys.len() - 1];
        if rel >= t_last {
            return s_last;
        }
        let i = match keys.binary_search_by_key(&rel, |k| k.0) {
            Ok(i) => return keys[i].1,
            Err(i) => i - 1,
        };
        let (t0, s0) = keys[i];
        let (t1, s1) = keys[i + 1];
        let span = (t1.0 - t0.0) as f64;
        if span <= 0.0 {
            return s1;
        }
        s0 + (s1 - s0) * ((rel.0 - t0.0) as f64 / span)
    }
    /// Media ticks travelled between clip-relative times `a` and `b` (`b >= a`): the trapezoid
    /// area under the speed curve, which is exactly the media time the clip shows.
    fn ramp_span(keys: &[(Tick, f64)], a: Tick, b: Tick) -> f64 {
        if b <= a {
            return 0.0;
        }
        let mut edges: Vec<Tick> = vec![a];
        edges.extend(keys.iter().map(|k| k.0).filter(|t| *t > a && *t < b));
        edges.push(b);
        let mut area = 0.0;
        for w in edges.windows(2) {
            let (x0, x1) = (w[0], w[1]);
            let len = (x1.0 - x0.0) as f64;
            if len > 0.0 {
                area += len * 0.5 * (Self::ramp_speed(keys, x0) + Self::ramp_speed(keys, x1));
            }
        }
        area
    }
    /// The clip-relative time at which a sorted ramp has travelled `target` media ticks: the
    /// inverse of [`Self::ramp_span`], segment by segment (a quadratic inside a segment).
    fn ramp_time_at(keys: &[(Tick, f64)], target: f64) -> i64 {
        if target <= 0.0 {
            return keys[0].0.0;
        }
        let last = keys[keys.len() - 1].0;
        let mut edges: Vec<Tick> = vec![keys[0].0];
        edges.extend(keys.iter().map(|k| k.0).filter(|t| *t > keys[0].0));
        if edges.len() == 1 {
            edges.push(last);
        }
        let mut travelled = 0.0;
        let mut prev = edges[0];
        for &next in &edges[1..] {
            let len = (next.0 - prev.0) as f64;
            if len > 0.0 {
                let s0 = Self::ramp_speed(keys, prev);
                let s1 = Self::ramp_speed(keys, next);
                let area = len * 0.5 * (s0 + s1);
                if travelled + area >= target {
                    let want = target - travelled;
                    let x = if (s1 - s0).abs() < 1e-12 {
                        if s0 > 1e-12 { want / s0 } else { 0.0 }
                    } else {
                        let a = (s1 - s0) / (2.0 * len);
                        let b = s0;
                        let disc = (b * b + 4.0 * a * want).max(0.0);
                        (-b + disc.sqrt()) / (2.0 * a)
                    };
                    return prev.0 + x.clamp(0.0, len).round() as i64;
                }
                travelled += area;
            }
            prev = next;
        }
        last.0
    }
    /// The timeline time whose media time is `media`: the inverse of [`Self::moving_source_time_at`].
    /// `None` when the clip has no speed (nothing maps back) or the media time lies outside it.
    pub fn timeline_time_at(&self, media: Tick) -> Option<Tick> {
        let ramp = self.speed_ramp();
        if ramp.is_none() && self.speed.abs() <= f64::EPSILON {
            return None;
        }
        let consumed = match &ramp {
            Some(keys) => Self::ramp_span(keys, Tick::ZERO, self.duration),
            None => (self.duration.0 as f64 * self.speed.abs()).round(),
        };
        let target = if self.reverse { consumed - (media - self.source_in).0 as f64 - 1.0 } else { (media - self.source_in).0 as f64 };
        let rel = match &ramp {
            Some(keys) => Tick(Self::ramp_time_at(keys, target)),
            None => Tick((target / self.speed.abs()).round() as i64),
        };
        let t = self.start + rel;
        (t >= self.start && t < self.end()).then_some(t)
    }
    /// Media time consumed by the item (the source out point).
    pub fn source_out(&self) -> Tick {
        let consumed = match self.speed_ramp() {
            Some(keys) => Tick(Self::ramp_span(&keys, Tick::ZERO, self.duration).round() as i64),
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

    /// A flat ramp at `percent` is the constant-speed path: the same product, tick for tick.
    #[test]
    fn a_flat_ramp_is_the_constant_speed() {
        let keys = [(Tick::ZERO, 2.0), (Tick(1000), 2.0)];
        for rel in [Tick(0), Tick(1), Tick(37), Tick(500), Tick(1000), Tick(1400)] {
            let ramped = TrackItem::ramp_span(&keys, Tick::ZERO, rel);
            let constant = (rel.0 as f64 * 2.0).round();
            assert!((ramped - constant).abs() <= 1.0, "at {rel:?}: {ramped} vs {constant}");
        }
    }

    /// 100% for the first half, then a straight ramp to 400% at the end: the media travelled is the
    /// trapezoid area, and it is smooth rather than stepping at the keys.
    #[test]
    fn a_ramp_travels_the_area_under_the_curve() {
        let keys = [(Tick::ZERO, 1.0), (Tick(500), 1.0), (Tick(1000), 4.0)];
        assert!((TrackItem::ramp_span(&keys, Tick::ZERO, Tick(500)) - 500.0).abs() < 1e-6);
        // the ramp half: 500 ticks of 1.0 -> 4.0 averages 2.5, so 1250 media ticks
        assert!((TrackItem::ramp_span(&keys, Tick(500), Tick(1000)) - 1250.0).abs() < 1e-6);
        assert!((TrackItem::ramp_span(&keys, Tick::ZERO, Tick(1000)) - 1750.0).abs() < 1e-6);
        // halfway up the ramp the speed is 2.5, and the area so far is 500 + 437.5
        assert!((TrackItem::ramp_speed(&keys, Tick(750)) - 2.5).abs() < 1e-9);
        assert!((TrackItem::ramp_span(&keys, Tick::ZERO, Tick(750)) - 937.5).abs() < 1e-6);
    }

    /// Speed maps back to time: the inverse lands on the frame it came from.
    #[test]
    fn time_maps_back_through_a_ramp() {
        let keys = [(Tick::ZERO, 1.0), (Tick(240), 1.0), (Tick(720), 0.25)];
        for rel in [Tick(0), Tick(60), Tick(240), Tick(300), Tick(480), Tick(719)] {
            let media = TrackItem::ramp_span(&keys, Tick::ZERO, rel);
            let back = TrackItem::ramp_time_at(&keys, media);
            assert!((back - rel.0).abs() <= 1, "at {rel:?} media {media} came back as {back}");
        }
    }
}
