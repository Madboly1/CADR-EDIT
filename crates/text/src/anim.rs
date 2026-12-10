//! Text animators: a range over the characters, words or lines of a laid-out title, and the look
//! the units inside it take on.
//!
//! An animator never re-shapes text. Units are the clusters the shaper produced
//! ([`Glyph::cluster`](crate::Glyph::cluster)), so a base letter and its marks move together and
//! every glyph of a lam-alef ligature stays whole. Arabic keeps its joined forms at any range,
//! because shaping happens once, in layout, and this module only says where the shaped glyphs go.

use std::ops::Range;

use crate::layout::Layout;

/// Which units a range counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Based {
    /// One unit per shaped cluster: a letter together with its marks.
    #[default]
    Characters,
    /// One unit per word.
    Words,
    /// One unit per line.
    Lines,
}

/// Where an animator's range sits in the text and the look the units inside it take on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animator {
    pub based: Based,
    /// Range start and end as percentages of the text, and an offset added to both (Premiere's
    /// Range Start / Range End / Range Offset).
    pub start: f32,
    pub end: f32,
    pub offset: f32,
    /// Movement in layer pixels.
    pub position: (f32, f32),
    /// Size as a percentage of the laid-out size (100 = unchanged).
    pub scale: f32,
    /// Rotation in degrees about each unit's own origin.
    pub rotation: f32,
    /// Opacity as a percentage (100 = unchanged).
    pub opacity: f32,
}

impl Default for Animator {
    fn default() -> Self {
        Self { based: Based::Characters, start: 0.0, end: 100.0, offset: 0.0, position: (0.0, 0.0), scale: 100.0, rotation: 0.0, opacity: 100.0 }
    }
}

impl Animator {
    /// True when the animator leaves every unit exactly as laid out, whatever its range.
    pub fn neutral(&self) -> bool {
        self.position == (0.0, 0.0) && self.scale == 100.0 && self.rotation == 0.0 && self.opacity == 100.0
    }

    /// True when every value that reaches the glyphs is a real number.
    fn finite(&self) -> bool {
        let (x, y) = self.position;
        [x, y, self.scale, self.rotation, self.opacity, self.start, self.end, self.offset].iter().all(|v| v.is_finite())
    }
}

/// What an animator does to one glyph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphAnim {
    /// Movement in layer pixels.
    pub dx: f32,
    pub dy: f32,
    /// Size multiplier (1 = as laid out).
    pub scale: f32,
    /// Rotation in radians about the glyph's own origin.
    pub rotation: f32,
    /// Alpha multiplier (0 = invisible).
    pub alpha: f32,
}

impl GlyphAnim {
    /// A glyph the animator leaves exactly as laid out.
    pub const IDENTITY: Self = Self { dx: 0.0, dy: 0.0, scale: 1.0, rotation: 0.0, alpha: 1.0 };

    /// True when this glyph is drawn exactly as laid out.
    pub fn identity(&self) -> bool {
        *self == Self::IDENTITY
    }
}

/// How far unit `unit` of `units` has entered the animator's range: 0 before it, 1 past it, a
/// smooth ramp inside it. Units count in reading order, so an Arabic line fills from its right end.
pub fn amount(unit: usize, units: usize, a: &Animator) -> f32 {
    if units == 0 {
        return 0.0;
    }
    // Where the unit sits along the text: 0 at the first unit, 1 at the last.
    let f = if units > 1 { unit as f32 / (units - 1) as f32 } else { 1.0 };
    let (lo, hi) = ((a.start + a.offset) / 100.0, (a.end + a.offset) / 100.0);
    let (lo, hi) = if hi < lo { (hi, lo) } else { (lo, hi) };
    if hi <= lo {
        // An empty range selects every unit past it.
        return if f >= hi { 1.0 } else { 0.0 };
    }
    let t = ((f - lo) / (hi - lo)).clamp(0.0, 1.0);
    if !t.is_finite() {
        return 0.0;
    }
    t * t * (3.0 - 2.0 * t)
}

/// The distinct clusters of `l` in reading order.
fn clusters(l: &Layout) -> Vec<usize> {
    let mut c: Vec<usize> = l.glyphs.iter().map(|g| g.cluster).collect();
    c.sort_unstable();
    c.dedup();
    c
}

/// Byte ranges of the words of `text`, in reading order.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut start: Option<usize> = None;
    for (b, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if let Some(s) = start.take() {
                out.push(s..b);
            }
        } else if start.is_none() {
            start = Some(b);
        }
    }
    if let Some(s) = start {
        out.push(s..text.len());
    }
    out
}

/// The animator's state for every glyph of `l`, parallel to `l.glyphs`; empty when the animator
/// leaves the layout alone.
pub fn glyph_anims(l: &Layout, text: &str, a: &Animator) -> Vec<GlyphAnim> {
    if a.neutral() || !a.finite() || l.glyphs.is_empty() {
        return Vec::new();
    }
    let cl = clusters(l);
    let w = if a.based == Based::Words { words(text) } else { Vec::new() };
    let units = match a.based {
        Based::Characters => cl.len(),
        Based::Words => w.len(),
        Based::Lines => l.lines.len(),
    };
    if units == 0 {
        return Vec::new();
    }
    let last_word = w.len().saturating_sub(1);
    let last_line = l.lines.len().saturating_sub(1);
    l.glyphs
        .iter()
        .map(|g| {
            let unit = match a.based {
                // the count of clusters before this one is its index
                Based::Characters => cl.partition_point(|&c| c < g.cluster),
                Based::Words => w.partition_point(|r| r.end <= g.cluster).min(last_word),
                Based::Lines => l.lines.partition_point(|ln| ln.range.end <= g.cluster).min(last_line),
            };
            let t = amount(unit, units, a);
            GlyphAnim {
                dx: a.position.0 * t,
                dy: a.position.1 * t,
                scale: (1.0 + (a.scale / 100.0 - 1.0) * t).max(0.0),
                rotation: a.rotation.to_radians() * t,
                alpha: (1.0 + (a.opacity / 100.0 - 1.0) * t).clamp(0.0, 1.0),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
