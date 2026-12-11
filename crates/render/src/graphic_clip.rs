//! Graphic clips: text and shape layers drawn as vectors straight into the output (no resampling),
//! with fill, up to two strokes (outer / centre / inner), a background box and a drop shadow.
//! Each layer is rasterised into a tight premultiplied linear-light image that is cached while
//! the layer and its transform stay the same.
//!
//! [`item_layer_specs`] evaluates a graphic clip's layers the way they are shown: keyframes read
//! through Responsive Design – Time, per-character style runs, responsive pins resolved (pinned
//! layers move, pinned shapes resize), and the roll / crawl offset applied to every layer.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use filmcraft_geom::{Affine, Vec2};
use filmcraft_project::graphic::{LayerContent, LayerSpec, LinearGradient, ShapeProps, Stroke, StrokeStyle, TextProps, eval_layer};
use filmcraft_project::graphic_design::{GraphicMeta, PinNode, remap_time, resolve_pins, roll_offset};
use filmcraft_project::{EffectInstance, TrackItem};
use filmcraft_text::raster::{Xform, apply, fill_into, xform_scale};
use filmcraft_text::{Align, Caps, GlyphAnim, Layout, Mask, ParagraphStyle, StrokeKind, StyleRun, TextStyle, layout_rich, mask, render};
use filmcraft_time::{TICKS_PER_SECOND, Tick};
use rayon::prelude::*;

use crate::graphics::{premul_linear, premul_linear_lerp};
use crate::image::Image;

/// f64 affine → the text crate's f32 transform.
pub fn xform(a: &Affine) -> Xform {
    [a.a as f32, a.b as f32, a.c as f32, a.d as f32, a.e as f32, a.f as f32]
}

/// Layer pixels → graphic canvas pixels (position / anchor / scale / rotation).
pub fn layer_matrix(spec: &LayerSpec) -> Affine {
    let t = &spec.transform;
    Affine::motion(t.position, t.scale, t.rotation, t.anchor)
}

/// A layer's matrix in the clip: its own transform, then the transform of each group above it,
/// outermost last (After Effects nests shape groups and a group moves everything inside it).
pub fn layer_world_matrix(spec: &LayerSpec, all: &[LayerSpec]) -> Affine {
    let mut world = layer_matrix(spec);
    let mut parent = spec.parent;
    for _ in 0..32 {
        let Some(uid) = parent else { break };
        let Some(p) = all.iter().find(|s| s.uid == uid) else { break };
        world = layer_matrix(p).then_apply(&world);
        parent = p.parent;
    }
    world
}

/// Text style + paragraph style of a text layer.
pub fn text_styles(t: &TextProps) -> (TextStyle, ParagraphStyle) {
    (
        TextStyle {
            family: if t.font.is_empty() { filmcraft_text::fonts::DEFAULT_FAMILY.into() } else { t.font.clone() },
            style: if t.style.is_empty() { "Regular".into() } else { t.style.clone() },
            size: t.size,
            tracking: t.tracking,
            kerning: t.kerning,
            ligatures: t.ligatures,
            baseline_shift: t.baseline_shift,
            faux_bold: t.faux_bold,
            faux_italic: t.faux_italic,
            caps: caps_of(t.caps),
            underline: t.underline,
            strikethrough: t.strikethrough,
        },
        ParagraphStyle {
            align: match t.align {
                1 => Align::Center,
                2 => Align::Right,
                3 => Align::Justify,
                _ => Align::Left,
            },
            leading: t.leading,
            width: (t.box_width > 0.0 && !t.vertical).then_some(t.box_width),
            height: (t.box_width > 0.0 && t.box_height > 0.0 && !t.vertical).then_some(t.box_height),
            rtl: None,
            vertical: t.vertical,
        },
    )
}

fn caps_of(c: u32) -> Caps {
    match c {
        1 => Caps::All,
        2 => Caps::Small,
        _ => Caps::Normal,
    }
}

/// The per-character style runs of a text layer as text-engine runs (overrides applied to the
/// layer's style).
pub fn text_runs(t: &TextProps, base: &TextStyle) -> Vec<StyleRun> {
    t.runs
        .iter()
        .map(|(r, c)| StyleRun {
            range: r.clone(),
            style: TextStyle {
                family: c.font.clone().filter(|f| !f.is_empty()).unwrap_or_else(|| base.family.clone()),
                style: c.font_style.clone().filter(|f| !f.is_empty()).unwrap_or_else(|| base.style.clone()),
                size: c.size.map_or(base.size, |s| s.max(0.1)),
                tracking: c.tracking.unwrap_or(base.tracking),
                baseline_shift: c.baseline_shift.unwrap_or(base.baseline_shift),
                faux_bold: c.faux_bold.unwrap_or(base.faux_bold),
                faux_italic: c.faux_italic.unwrap_or(base.faux_italic),
                caps: c.caps.map_or(base.caps, caps_of),
                underline: c.underline.unwrap_or(base.underline),
                strikethrough: c.strikethrough.unwrap_or(base.strikethrough),
                ..base.clone()
            },
        })
        .collect()
}

/// The laid-out text of a text layer (cached by the text engine).
pub fn text_layout(t: &TextProps) -> Arc<Layout> {
    let (st, ps) = text_styles(t);
    let runs = text_runs(t, &st);
    layout_rich(&t.text, &st, &runs, &ps)
}

/// A shape layer's outline in layer pixels (centred on the layer origin), before Trim Paths.
pub fn shape_path(s: &ShapeProps) -> filmcraft_text::Path {
    let pts: Vec<(f32, f32)> = crate::shape_path::outline(s).iter().map(|p| (p[0], p[1])).collect();
    filmcraft_text::Path::polygon(&pts)
}

/// Content bounds `[x0, y0, x1, y1]` of a layer in layer pixels (text box or shape box).
pub fn layer_local_bounds(spec: &LayerSpec) -> [f32; 4] {
    match &spec.content {
        LayerContent::Text(t) => text_layout(t).bounds,
        LayerContent::Shape(s) => {
            let own = shape_path(s).bounds().map_or([0.0; 4], |b| [b.0, b.1, b.2, b.3]);
            // a merged layer draws loops that reach past its own outline
            match &spec.merged {
                Some(loops) if !loops.is_empty() => {
                    let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
                    for p in loops.iter().flatten() {
                        b[0] = b[0].min(p[0]);
                        b[1] = b[1].min(p[1]);
                        b[2] = b[2].max(p[0]);
                        b[3] = b[3].max(p[1]);
                    }
                    if b[0].is_finite() && b[2] > b[0] { [own[0].min(b[0]), own[1].min(b[1]), own[2].max(b[2]), own[3].max(b[3])] } else { own }
                }
                _ => own,
            }
        }
    }
}

/// The four corners of a layer's content box in graphic canvas pixels (selection boxes, hit
/// testing, alignment), clockwise from the top-left.
pub fn layer_quad(spec: &LayerSpec) -> [Vec2; 4] {
    let b = layer_local_bounds(spec);
    let m = layer_matrix(spec);
    [Vec2::new(b[0] as f64, b[1] as f64), Vec2::new(b[2] as f64, b[1] as f64), Vec2::new(b[2] as f64, b[3] as f64), Vec2::new(b[0] as f64, b[3] as f64)]
        .map(|p| m.apply(p))
}

/// The merged loops as coverage, read even-odd: the loops XOR together, so a hole punched by a loop
/// that runs the other way comes out empty however many loops there are.
fn fill_merged(loops: &[Vec<[f32; 2]>], m: &Xform, cover: &mut Mask, (x0, y0): (i32, i32), (w, h): (usize, usize)) {
    let mut acc: Option<Mask> = None;
    for lp in loops.iter().filter(|l| l.len() >= 3) {
        let poly: Vec<(f32, f32)> = lp.iter().map(|p| (p[0], p[1])).collect();
        let path = filmcraft_text::Path::polygon(&poly).transformed(m);
        let mut one = Mask::new(w, h);
        fill_into(&path, &mut one, -x0 as f32, -y0 as f32);
        acc = Some(match acc {
            None => one,
            Some(mut a) => {
                for (v, o) in a.a.iter_mut().zip(&one.a) {
                    *v = (*v + *o - 2.0 * *v * *o).clamp(0.0, 1.0);
                }
                a
            }
        });
    }
    if let Some(a) = acc {
        cover.max_with(&a);
    }
}

/// A merged layer's stroke: every loop stroked, so the line follows the merged edge and not the
/// outline the layer had before the merge.
fn merged_stroke_mask(
    loops: &[Vec<[f32; 2]>],
    sh: &ShapeProps,
    style: &StrokeStyle,
    m: &Xform,
    (origin, (w, h)): ((i32, i32), (usize, usize)),
    cover: &Mask,
    filled: bool,
) -> Mask {
    let (x0, y0) = origin;
    let mut all = Mask::new(w, h);
    for lp in loops.iter().filter(|l| l.len() >= 3) {
        let one = shape_stroke_mask(sh, style, lp, true, m, (w, h), (x0, y0), cover, filled);
        all.max_with(&one);
    }
    all
}

/// A rendered layer: premultiplied linear RGBA at device position (`x`, `y`).
#[derive(Clone, Debug)]
pub struct LayerRaster {
    pub x: i32,
    pub y: i32,
    pub img: Image,
}

fn stroke_kind(k: u32) -> StrokeKind {
    match k {
        1 => StrokeKind::Center,
        2 => StrokeKind::Inner,
        _ => StrokeKind::Outer,
    }
}

fn bbox_of(m: &Xform, b: [f32; 4], pad: f32) -> [f32; 4] {
    let pts = [(b[0] - pad, b[1] - pad), (b[2] + pad, b[1] - pad), (b[0] - pad, b[3] + pad), (b[2] + pad, b[3] + pad)];
    let mut o = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (x, y) in pts {
        let (a, c) = apply(m, x, y);
        o = [o[0].min(a), o[1].min(c), o[2].max(a), o[3].max(c)];
    }
    o
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// Over-composite `c` (premultiplied) through `m` into `px` (premultiplied RGBA, same size).
fn over_mask(px: &mut [f32], m: &Mask, c: [f32; 4]) {
    if c[3] <= 0.0 || m.w == 0 {
        return;
    }
    px.par_chunks_mut(4 * m.w).zip(m.a.par_chunks(m.w)).for_each(|(row, mrow)| {
        for (p, &a) in row.as_chunks_mut::<4>().0.iter_mut().zip(mrow) {
            if a > 0.0 {
                let k = 1.0 - c[3] * a;
                for i in 0..4 {
                    p[i] = c[i] * a + p[i] * k;
                }
            }
        }
    });
}

fn invert_xform(m: &Xform) -> Option<Xform> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-8 {
        return None;
    }
    let inv = 1.0 / det;
    let a = m[3] * inv;
    let b = -m[1] * inv;
    let c = -m[2] * inv;
    let d = m[0] * inv;
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

/// Paint `grad` through `msk`. 0° runs left to right across `lb` in layer space; the angle is
/// clockwise on screen and turns with `inv` (the device→layer transform).
fn over_linear_gradient(px: &mut [f32], msk: &Mask, grad: &LinearGradient, lb: [f32; 4], inv: &Xform, origin: (i32, i32)) {
    if msk.w == 0 {
        return;
    }
    let (cx, cy) = ((lb[0] + lb[2]) * 0.5, (lb[1] + lb[3]) * 0.5);
    let (sin, cos) = grad.angle.to_radians().sin_cos();
    let (ax, ay) = (cos, sin);
    let corners = [(lb[0], lb[1]), (lb[2], lb[1]), (lb[0], lb[3]), (lb[2], lb[3])];
    let half = corners.iter().map(|(x, y)| ((x - cx) * ax + (y - cy) * ay).abs()).fold(1e-3_f32, f32::max);
    let w = msk.w;
    let (start, end) = (grad.start, grad.end);
    px.par_chunks_mut(4 * w).enumerate().for_each(|(row, dest)| {
        let py = origin.1 as f32 + row as f32 + 0.5;
        let mrow = &msk.a[row * w..(row + 1) * w];
        for (col, (p, &cov)) in dest.as_chunks_mut::<4>().0.iter_mut().zip(mrow).enumerate() {
            if cov <= 0.0 {
                continue;
            }
            let (lx, ly) = apply(inv, origin.0 as f32 + col as f32 + 0.5, py);
            let t = (((((lx - cx) * ax + (ly - cy) * ay) / half) + 1.0) * 0.5).clamp(0.0, 1.0);
            let c = premul_linear_lerp(start, end, t);
            let k = 1.0 - c[3] * cov;
            for i in 0..4 {
                p[i] = c[i] * cov + p[i] * k;
            }
        }
    });
}

/// The style runs that own at least one glyph or decoration (run 0, the base style, always counts).
/// Runs without any cannot paint, so they must not cost a colour group and its full-size mask.
fn used_runs(layout: &Layout) -> Vec<bool> {
    let mut used = vec![false; layout.glyphs.iter().map(|g| g.run).chain(layout.underline_runs.iter().copied()).max().map_or(1, |m| m as usize + 1)];
    used[0] = true;
    for r in layout.glyphs.iter().map(|g| g.run).chain(layout.underline_runs.iter().copied()) {
        used[r as usize] = true;
    }
    used
}

/// Most colour groups (each a full-size mask and a pass over it) painted for one layer: about a
/// billion pixel visits. Groups past it are not painted.
fn max_groups(cover: &Mask) -> usize {
    ((1usize << 30) / cover.w.saturating_mul(cover.h).max(1)).max(1)
}

/// Group text runs by their effective colour, including unstyled text (run 0). Only `used` runs
/// are grouped, at most `max` groups.
fn color_groups(color: [f32; 4], overrides: &[Option<[f32; 4]>], used: &[bool], max: usize) -> Vec<([f32; 4], Vec<u16>)> {
    let mut groups: Vec<([f32; 4], Vec<u16>)> = Vec::new();
    let mut index: HashMap<[u32; 4], usize> = HashMap::new();
    for (r, col) in std::iter::once(color).chain(overrides.iter().map(|c| c.unwrap_or(color))).enumerate() {
        let Ok(run) = u16::try_from(r) else { break };
        if !used.get(r).copied().unwrap_or(false) {
            continue;
        }
        match index.get(&col.map(f32::to_bits)) {
            Some(&g) => groups[g].1.push(run),
            None if groups.len() < max => {
                index.insert(col.map(f32::to_bits), groups.len());
                groups.push((col, vec![run]));
            }
            None => {}
        }
    }
    groups
}

/// Solid fill, one mask per distinct colour when text runs carry their own.
#[allow(clippy::too_many_arguments)]
fn paint_solid(
    px: &mut [f32],
    cover: &Mask,
    color: [f32; 4],
    text: Option<&Layout>,
    m: &Xform,
    run_fills: &[Option<[f32; 4]>],
    origin: (i32, i32),
    anim: &[GlyphAnim],
) {
    let Some(layout) = text.filter(|_| run_fills.iter().any(Option::is_some)) else {
        over_mask(px, cover, premul_linear(color));
        return;
    };
    for (col, runs) in color_groups(color, run_fills, &used_runs(layout), max_groups(cover)) {
        let mut m_run = Mask::new(cover.w, cover.h);
        for r in runs {
            render::draw_anim(layout, m, &mut m_run, origin, Some(r), anim);
        }
        over_mask(px, &m_run, premul_linear(col));
    }
}

/// Shared coverage and coordinates for both strokes. Colour groups are rasterised one at a time,
/// keeping memory bounded even when every character has a distinct stroke colour.
/// A shape's stroke as a coverage mask: the outline dashed, then stroked with its cap and join and
/// filled into the mask. Each polygon of the stroke is filled on its own and the results are
/// united, so overlapping corners never double up.
#[allow(clippy::too_many_arguments)]
fn shape_stroke_mask(
    sh: &ShapeProps,
    style: &StrokeStyle,
    pts: &[[f32; 2]],
    closed: bool,
    m: &Xform,
    (w, h): (usize, usize),
    (x0, y0): (i32, i32),
    cover: &Mask,
    filled: bool,
) -> Mask {
    let mut mask = Mask::new(w, h);
    if !style.active() || style.width <= 0.0 {
        return mask;
    }
    // an outer or inner stroke is the half of a doubled stroke that falls on its side of the outline
    let width = if style.kind == 1 { style.width } else { style.width * 2.0 };
    let dashing = sh.dash.0 > 0.01;
    let pieces = if dashing { crate::shape_path::dashes(pts, closed, sh.dash) } else { vec![pts.to_vec()] };
    for piece in pieces {
        if piece.len() < 2 {
            continue;
        }
        let each_closed = closed && !dashing;
        for poly in crate::shape_path::stroke(&piece, each_closed, width, sh.cap, sh.join) {
            let p: Vec<(f32, f32)> = poly.iter().map(|q| (q[0], q[1])).collect();
            let path = filmcraft_text::Path::polygon(&p).transformed(m);
            let mut one = Mask::new(w, h);
            fill_into(&path, &mut one, -x0 as f32, -y0 as f32);
            mask.max_with(&one);
        }
    }
    match style.kind {
        0 if !filled => mask.a.iter_mut().zip(&cover.a).for_each(|(v, c)| *v = v.min(1.0 - c)),
        2 => mask.a.iter_mut().zip(&cover.a).for_each(|(v, c)| *v = v.min(*c)),
        _ => {}
    }
    mask
}

struct StrokeCoverage<'a> {
    cover: &'a Mask,
    text: Option<&'a Layout>,
    transform: &'a Xform,
    origin: (i32, i32),
    scale: f32,
    filled: bool,
    /// The text animator's per-glyph state, so a stroke follows its glyph.
    anim: &'a [GlyphAnim],
}

struct StrokeGroup {
    style: StrokeStyle,
    runs: Vec<u16>,
}

struct StrokePlan {
    groups: Vec<StrokeGroup>,
    /// A uniform layer keeps the existing one-mask fast path.
    whole: Option<Mask>,
}

impl StrokeCoverage<'_> {
    fn mask(&self, source: &Mask, stroke: &StrokeStyle) -> Mask {
        let mut sm = mask::stroke(source, stroke.width * self.scale, stroke_kind(stroke.kind));
        // Outer coverage includes the glyph for a seamless fill. With Fill off, retain only
        // the ring outside all glyphs, including neighbours with another stroke colour.
        if !self.filled && stroke.kind != 1 && stroke.kind != 2 {
            sm.a.iter_mut().zip(&self.cover.a).for_each(|(v, c)| *v = v.min(1.0 - c));
        }
        sm
    }

    fn prepare(&self, stroke: &Stroke) -> StrokePlan {
        if self.text.is_none() || stroke.runs.iter().all(|s| *s == stroke.style) {
            return StrokePlan { groups: vec![StrokeGroup { style: stroke.style, runs: Vec::new() }], whole: Some(self.mask(self.cover, &stroke.style)) };
        }
        let mut groups: Vec<StrokeGroup> = Vec::new();
        let used = self.text.map(used_runs).unwrap_or_default();
        let max = max_groups(self.cover);
        for (r, style) in std::iter::once(stroke.style).chain(stroke.runs.iter().copied()).enumerate() {
            let Ok(run) = u16::try_from(r) else { break };
            if !style.active() || !used.get(r).copied().unwrap_or(false) {
                continue;
            }
            match groups.iter().position(|g| g.style == style) {
                Some(g) => groups[g].runs.push(run),
                None if groups.len() < max => groups.push(StrokeGroup { style, runs: vec![run] }),
                None => {}
            }
        }
        StrokePlan { groups, whole: None }
    }

    /// Visit one coverage mask at a time, grouping independently of unrelated fill/font runs.
    fn visit(&self, plan: &StrokePlan, keep: impl Fn(u32) -> bool, mut paint: impl FnMut(&Mask, StrokeStyle)) {
        for group in &plan.groups {
            if !group.style.active() || !keep(group.style.kind) {
                continue;
            }
            if let Some(whole) = &plan.whole {
                paint(whole, group.style);
                continue;
            }
            let Some(layout) = self.text else { continue };
            let mut coverage = Mask::new(self.cover.w, self.cover.h);
            for &run in &group.runs {
                render::draw_anim(layout, self.transform, &mut coverage, self.origin, Some(run), self.anim);
            }
            paint(&self.mask(&coverage, &group.style), group.style);
        }
    }
}

/// Gradient for runs that have no fill of their own; runs with a fill stay that solid colour.
struct MixedGradient<'a> {
    px: &'a mut [f32],
    cover: &'a Mask,
    grad: &'a LinearGradient,
    bounds: [f32; 4],
    inverse: &'a Xform,
    origin: (i32, i32),
    layout: &'a Layout,
    anim: &'a [GlyphAnim],
    transform: &'a Xform,
    run_fills: &'a [Option<[f32; 4]>],
}

fn paint_mixed_gradient(input: MixedGradient<'_>) {
    let MixedGradient { px, cover, grad, bounds, inverse, origin, layout, transform, run_fills, anim } = input;
    let mut grad_mask = Mask::new(cover.w, cover.h);
    render::draw_anim(layout, transform, &mut grad_mask, origin, Some(0), anim);
    let mut solids: Vec<([f32; 4], Vec<u16>)> = Vec::new();
    let used = used_runs(layout);
    let max = max_groups(cover);
    for (i, fill) in run_fills.iter().enumerate() {
        let Ok(run) = u16::try_from(i + 1) else { break };
        if !used.get(i + 1).copied().unwrap_or(false) {
            continue; // owns no glyph: nothing to paint
        }
        if let Some(col) = fill {
            match solids.iter().position(|g| g.0 == *col) {
                Some(g) => solids[g].1.push(run),
                None if solids.len() < max => solids.push((*col, vec![run])),
                None => {}
            }
        } else {
            render::draw_anim(layout, transform, &mut grad_mask, origin, Some(run), anim);
        }
    }
    over_linear_gradient(px, &grad_mask, grad, bounds, inverse, origin);
    for (col, runs) in solids {
        let mut m_run = Mask::new(cover.w, cover.h);
        for r in runs {
            render::draw_anim(layout, transform, &mut m_run, origin, Some(r), anim);
        }
        over_mask(px, &m_run, premul_linear(col));
    }
}

/// A layer's text animator as per-glyph state for the laid-out `l` (empty when it is neutral).
fn text_anim(l: &Layout, t: &TextProps) -> Vec<GlyphAnim> {
    let a = &t.anim;
    let based = match a.based {
        1 => filmcraft_text::Based::Words,
        2 => filmcraft_text::Based::Lines,
        _ => filmcraft_text::Based::Characters,
    };
    let anim = filmcraft_text::Animator {
        based,
        start: a.start,
        end: a.end,
        offset: a.offset,
        position: a.position,
        scale: a.scale,
        rotation: a.rotation,
        opacity: a.opacity,
    };
    filmcraft_text::anim::glyph_anims(l, &t.text, &anim)
}

/// Rasterise one layer with layer→device transform `m`, clipped to a `cw`×`ch` canvas.
pub fn raster_layer(spec: &LayerSpec, m: &Xform, cw: usize, ch: usize) -> Option<LayerRaster> {
    if !spec.enabled || spec.transform.opacity <= 0.0 || spec.is_group() {
        return None;
    }
    let s = xform_scale(m).max(1e-6);
    let ap = &spec.appearance;
    let text = match &spec.content {
        LayerContent::Text(t) => {
            let l = text_layout(t);
            if l.glyphs.is_empty() && l.underlines.is_empty() && ap.background.is_none() {
                return None;
            }
            Some(l)
        }
        LayerContent::Shape(_) => None,
    };
    // the animator's per-glyph state, and the bounds the glyphs actually cover with it applied
    let anim = match (&text, &spec.content) {
        (Some(l), LayerContent::Text(t)) => text_anim(l, t),
        _ => Vec::new(),
    };
    let lb = match &text {
        Some(l) => l.bounds,
        None => layer_local_bounds(spec),
    };
    let mut glyph_bounds = lb;
    if let Some(l) = &text {
        for (g, a) in l.glyphs.iter().zip(&anim) {
            // a unit the animator moves, grows or turns stays inside its size either side of its origin
            let r = g.size * a.scale * 1.25;
            let (x, y) = (g.x + a.dx, g.y + a.dy);
            glyph_bounds = [glyph_bounds[0].min(x - r), glyph_bounds[1].min(y - r), glyph_bounds[2].max(x + r), glyph_bounds[3].max(y + r)];
        }
    }
    // Trim Paths cuts the outline by length before anything is painted, so the fill closes over the
    // trimmed part and the stroke follows it, with its caps at the two ends.
    // Merge Paths: the loops this layer draws instead of its own outline, already combined with
    // the shape above it. A loop inside another is a hole, which the fill reads even-odd.
    let merged: Option<Vec<Vec<[f32; 2]>>> = spec.merged.clone();
    let shape_trim = match (&spec.content, &merged) {
        (_, Some(_)) => None,
        (LayerContent::Shape(sh), None) => Some(crate::shape_path::trim(&crate::shape_path::outline(sh), sh.trim)),
        _ => None,
    };
    let shape = shape_trim.as_ref().map(|(pts, _)| {
        let poly: Vec<(f32, f32)> = pts.iter().map(|p| (p[0], p[1])).collect();
        filmcraft_text::Path::polygon(&poly).transformed(m)
    });
    let fill_colour = ap.fill.map(|mut c| {
        if let LayerContent::Shape(sh) = &spec.content {
            c[3] *= sh.fill_opacity;
        }
        c
    });
    let stroke_out = ap
        .strokes
        .iter()
        .flat_map(|stroke| std::iter::once(stroke.style).chain(stroke.runs.iter().copied()))
        .filter(StrokeStyle::active)
        .map(|stroke| {
            if stroke.kind == 2 {
                0.0
            } else if stroke.kind == 1 {
                stroke.width / 2.0
            } else {
                stroke.width
            }
        })
        .fold(0.0f32, f32::max);
    let overhang = text.as_ref().map_or(0.0, |l| l.glyphs.iter().map(|g| g.size).fold(0.0f32, f32::max) * 0.35);
    let mut bb = bbox_of(m, glyph_bounds, overhang + stroke_out + 2.0 / s);
    if let Some((_, pad, _)) = ap.background {
        bb = union(bb, bbox_of(m, lb, pad + 1.0 / s));
    }
    let mut shadow_dev = (0.0f32, 0.0f32);
    if let Some(sh) = &ap.shadow {
        // the offset is in layer space, so it turns and scales with the layer
        shadow_dev = (m[0] * sh.offset.0 + m[2] * sh.offset.1, m[1] * sh.offset.0 + m[3] * sh.offset.1);
        let grow = (sh.size + sh.blur) * s + 2.0;
        bb = union(bb, [bb[0] + shadow_dev.0 - grow, bb[1] + shadow_dev.1 - grow, bb[2] + shadow_dev.0 + grow, bb[3] + shadow_dev.1 + grow]);
    }
    // clip to the canvas, keeping enough margin for blur to read content just outside it
    let margin = ap.shadow.as_ref().map_or(2.0, |sh| (sh.blur + sh.size) * s + shadow_dev.0.abs().max(shadow_dev.1.abs()) + 2.0);
    let x0 = bb[0].floor().max(-margin) as i32;
    let y0 = bb[1].floor().max(-margin) as i32;
    let x1 = bb[2].ceil().min(cw as f32 + margin) as i32;
    let y1 = bb[3].ceil().min(ch as f32 + margin) as i32;
    if x1 <= x0 || y1 <= y0 || x1 <= 0 || y1 <= 0 || x0 >= cw as i32 || y0 >= ch as i32 {
        return None;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    if w * h > 64 << 20 {
        return None;
    }
    let mut cover = Mask::new(w, h);
    if let Some(l) = &text {
        render::draw_anim(l, m, &mut cover, (x0, y0), None, &anim);
    }
    if let Some(p) = &shape {
        fill_into(p, &mut cover, -x0 as f32, -y0 as f32);
    }
    if let Some(loops) = &merged {
        fill_merged(loops, m, &mut cover, (x0, y0), (w, h));
    }
    let stroke_cover =
        StrokeCoverage { cover: &cover, text: text.as_deref(), transform: m, origin: (x0, y0), scale: s, filled: ap.fill.is_some(), anim: &anim };
    // A shape's stroke is built from its outline, not grown out of the fill: only that can leave a
    // gap for a dash or stop at a trim, and only that knows about caps and joins.
    let strokes: Vec<StrokePlan> = match (&spec.content, &merged, &shape_trim) {
        // merged: the stroke follows the merged edge, every loop of it
        (LayerContent::Shape(sh), Some(loops), _) => ap
            .strokes
            .iter()
            .map(|stroke| {
                let all = merged_stroke_mask(loops, sh, &stroke.style, m, ((x0, y0), (w, h)), &cover, fill_colour.is_some());
                StrokePlan { groups: vec![StrokeGroup { style: stroke.style, runs: Vec::new() }], whole: Some(all) }
            })
            .collect(),
        (LayerContent::Shape(sh), None, Some((pts, closed))) => ap
            .strokes
            .iter()
            .map(|stroke| StrokePlan {
                groups: vec![StrokeGroup { style: stroke.style, runs: Vec::new() }],
                whole: Some(shape_stroke_mask(sh, &stroke.style, pts, *closed, m, (w, h), (x0, y0), &cover, fill_colour.is_some())),
            })
            .collect(),
        _ => ap.strokes.iter().map(|stroke| stroke_cover.prepare(stroke)).collect(),
    };
    let outer = |k: u32| k != 1 && k != 2;
    let bg = ap.background.map(|(c, pad, r)| {
        let p = filmcraft_text::Path::round_rect(lb[0] - pad, lb[1] - pad, lb[2] + pad, lb[3] + pad, r).transformed(m);
        let mut bm = Mask::new(w, h);
        fill_into(&p, &mut bm, -x0 as f32, -y0 as f32);
        (bm, c)
    });
    let mut px = vec![0.0f32; w * h * 4];
    if let Some(sh) = &ap.shadow {
        let mut u = if fill_colour.is_some() { cover.clone() } else { Mask::new(w, h) };
        for stroke in &strokes {
            stroke_cover.visit(stroke, |_| true, |sm, _| u.max_with(sm));
        }
        if let Some((bm, _)) = &bg {
            u.max_with(bm);
        }
        if sh.size > 0.0 {
            u = mask::stroke(&u, sh.size * s, StrokeKind::Outer);
        }
        let u = mask::offset(&u, shadow_dev.0.round() as i32, shadow_dev.1.round() as i32);
        let u = mask::blur(&u, sh.blur * s / 3.0);
        over_mask(&mut px, &u, premul_linear(sh.color));
    }
    if let Some((bm, c)) = &bg {
        over_mask(&mut px, bm, premul_linear(*c));
    }
    // outer strokes sit under the fill; centre and inner strokes are drawn over it
    for stroke in strokes.iter().rev() {
        stroke_cover.visit(stroke, outer, |sm, style| over_mask(&mut px, sm, premul_linear(style.color)));
    }
    let run_fills: Vec<Option<[f32; 4]>> = match &spec.content {
        LayerContent::Text(t) => t.runs.iter().map(|(_, s)| s.fill).collect(),
        _ => Vec::new(),
    };
    if let Some(grad) = &ap.gradient
        && let Some(inv) = invert_xform(m)
    {
        if run_fills.iter().any(Option::is_some)
            && let Some(layout) = &text
        {
            paint_mixed_gradient(MixedGradient {
                px: &mut px,
                cover: &cover,
                grad,
                bounds: lb,
                inverse: &inv,
                origin: (x0, y0),
                layout,
                transform: m,
                run_fills: &run_fills,
                anim: &anim,
            });
        } else {
            over_linear_gradient(&mut px, &cover, grad, lb, &inv, (x0, y0));
        }
    } else if let Some(c) = fill_colour {
        paint_solid(&mut px, &cover, c, text.as_deref(), m, &run_fills, (x0, y0), &anim);
    }
    for stroke in strokes.iter().rev() {
        stroke_cover.visit(stroke, |k| !outer(k), |sm, style| over_mask(&mut px, sm, premul_linear(style.color)));
    }
    let op = spec.transform.opacity;
    if op < 1.0 {
        px.iter_mut().for_each(|v| *v *= op);
    }
    Some(LayerRaster { x: x0, y: y0, img: Image { w, h, px } })
}

type Cache = Mutex<HashMap<u64, (u64, Option<Arc<LayerRaster>>)>>;

fn raster_cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// [`raster_layer`] through a small cache (static titles re-composite without re-rasterising).
pub fn raster_layer_cached(spec: &LayerSpec, m: &Xform, cw: usize, ch: usize) -> Option<Arc<LayerRaster>> {
    let mut hs = std::collections::hash_map::DefaultHasher::new();
    format!("{spec:?}").hash(&mut hs);
    m.iter().for_each(|v| v.to_bits().hash(&mut hs));
    (cw, ch).hash(&mut hs);
    let key = hs.finish();
    static CLOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = CLOCK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if let Some(e) = raster_cache().lock().unwrap_or_else(|e| e.into_inner()).get_mut(&key) {
        e.0 = now;
        return e.1.clone();
    }
    let r = raster_layer(spec, m, cw, ch).map(Arc::new);
    let mut c = raster_cache().lock().unwrap_or_else(|e| e.into_inner());
    if c.len() >= 96
        && let Some(k) = c.iter().min_by_key(|(_, v)| v.0).map(|(k, _)| *k)
    {
        c.remove(&k);
    }
    c.insert(key, (now, r.clone()));
    r
}

/// Over-composite a raster at (`r.x` + `dx`, `r.y` + `dy`) onto `img`.
pub fn composite_raster(img: &mut Image, r: &LayerRaster, dx: i32, dy: i32) {
    let (rx, ry) = (r.x + dx, r.y + dy);
    let (w, h) = (img.w as i32, img.h as i32);
    let ys = ry.max(0)..(ry + r.img.h as i32).min(h);
    let xs = rx.max(0)..(rx + r.img.w as i32).min(w);
    if ys.is_empty() || xs.is_empty() {
        return;
    }
    let iw = img.w;
    img.px[ys.start as usize * iw * 4..ys.end as usize * iw * 4].par_chunks_mut(iw * 4).enumerate().for_each(|(row_i, row)| {
        let sy = (ys.start + row_i as i32 - ry) as usize;
        for x in xs.clone() {
            let si = (sy * r.img.w + (x - rx) as usize) * 4;
            let s = &r.img.px[si..si + 4];
            if s[3] <= 0.0 {
                continue;
            }
            let d = &mut row[x as usize * 4..x as usize * 4 + 4];
            let k = 1.0 - s[3];
            for c in 0..4 {
                d[c] = s[c] + d[c] * k;
            }
        }
    });
}

/// Axis-aligned bounds `[x0, y0, x1, y1]` of a layer's content box in canvas pixels.
pub fn layer_bounds(spec: &LayerSpec) -> [f64; 4] {
    let q = layer_quad(spec);
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in q {
        b = [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)];
    }
    b
}

/// Resolve responsive pins of evaluated layers in place: pinned layers move, shapes pinned on
/// opposite edges resize.
pub fn apply_pins(specs: &mut [LayerSpec], canvas: (u32, u32)) {
    if !specs.iter().any(|s| s.pin.is_some()) {
        return;
    }
    let nodes: Vec<PinNode> = specs
        .iter()
        .map(|s| PinNode { uid: s.uid, pin: s.pin.clone(), bounds: layer_bounds(s), resizable: matches!(s.content, LayerContent::Shape(_)) })
        .collect();
    let out = resolve_pins(&nodes, [0.0, 0.0, canvas.0 as f64, canvas.1 as f64]);
    for ((s, n), b) in specs.iter_mut().zip(&nodes).zip(out) {
        if b == n.bounds {
            continue;
        }
        let (ow, oh) = (n.bounds[2] - n.bounds[0], n.bounds[3] - n.bounds[1]);
        let (nw, nh) = (b[2] - b[0], b[3] - b[1]);
        if let LayerContent::Shape(sh) = &mut s.content {
            let kx = if ow > 1e-9 { nw / ow } else { 1.0 };
            let ky = if oh > 1e-9 { nh / oh } else { 1.0 };
            if (kx - 1.0).abs() > 1e-12 || (ky - 1.0).abs() > 1e-12 {
                sh.size = ((sh.size.0 as f64 * kx) as f32, (sh.size.1 as f64 * ky) as f32);
                sh.points.iter_mut().for_each(|p| *p = [(p[0] as f64 * kx) as f32, (p[1] as f64 * ky) as f32]);
            }
        }
        let now = layer_bounds(s);
        s.transform.position = Vec2::new(s.transform.position.x + b[0] - now[0], s.transform.position.y + b[1] - now[1]);
    }
}

/// Evaluated layers of a graphic clip's effect list at clip time `t`, in paint order, with pins
/// resolved.
pub fn graphic_specs(effects: &[EffectInstance], t: Tick, canvas: (u32, u32)) -> Vec<LayerSpec> {
    let v: Vec<LayerSpec> = effects.iter().filter(|e| filmcraft_project::graphic::is_layer(e)).filter_map(|e| eval_layer(e, t, canvas)).collect();
    let mut v = expand_repeaters(v);
    apply_pins(&mut v, canvas);
    apply_merges(&mut v);
    v
}

/// Merge Paths, before anything is rasterised: a shape with a merge combines its own outline with
/// the shape above it (the next one in paint order) and draws the result instead of its own.
fn apply_merges(specs: &mut [LayerSpec]) {
    let ops: Vec<Option<crate::shape_boolean::BoolOp>> = specs
        .iter()
        .map(|s| match &s.content {
            LayerContent::Shape(sh) => crate::shape_boolean::BoolOp::from_choice(sh.merge),
            _ => None,
        })
        .collect();
    // each outline is drawn through its own layer matrix, so the merge happens in one space: the
    // merging layer's, with the shape above carried in by the matrix between the two
    let world: Vec<filmcraft_geom::Affine> = specs.iter().map(|s| layer_world_matrix(s, specs)).collect();
    let mut out: Vec<Option<Vec<Vec<[f32; 2]>>>> = vec![None; specs.len()];
    let mut absorbed = vec![false; specs.len()];
    for i in 0..specs.len() {
        let Some(op) = ops[i] else { continue };
        let Some(j) = (i + 1 < specs.len()).then_some(i + 1) else { continue };
        let (LayerContent::Shape(a), LayerContent::Shape(b)) = (&specs[i].content, &specs[j].content) else { continue };
        let Some(rel) = world[i].inverse().map(|inv| inv.then_apply(&world[j])) else { continue };
        let own = crate::shape_path::outline(a);
        let other: Vec<[f32; 2]> = crate::shape_path::outline(b)
            .iter()
            .map(|p| {
                let q = rel.apply(Vec2::new(f64::from(p[0]), f64::from(p[1])));
                [q.x as f32, q.y as f32]
            })
            .collect();
        out[i] = Some(crate::shape_boolean::merge(&own, &other, op));
        // the path above the merge is consumed by it, the way After Effects stops drawing the
        // paths a Merge Paths item absorbs. A path that merges on its own stays drawn.
        if ops[j].is_none() {
            absorbed[j] = true;
        }
    }
    for (i, spec) in specs.iter_mut().enumerate() {
        if absorbed[i] {
            // an empty loop list draws nothing: no fill and no stroke
            spec.merged = Some(Vec::new());
        } else if out[i].is_some() {
            spec.merged = out[i].take();
        }
    }
}

/// A layer with the repeater on becomes its copies: each copy is stepped further than the one
/// before, in the layer's own space, so a row or a ring of shapes comes from a single layer. The
/// first copy is the layer exactly as it is.
fn expand_repeaters(specs: Vec<LayerSpec>) -> Vec<LayerSpec> {
    let mut out = Vec::with_capacity(specs.len());
    for s in specs {
        let n = s.repeater.copies.clamp(1, 200);
        if n == 1 {
            out.push(s);
            continue;
        }
        for i in 0..n {
            let k = f64::from(i);
            let mut c = s.clone();
            c.transform.position = s.transform.position + s.repeater.offset * k;
            c.transform.rotation = s.transform.rotation + s.repeater.rotation * k;
            let f = s.repeater.scale.powf(k);
            c.transform.scale = Vec2::new(s.transform.scale.x * f, s.transform.scale.y * f);
            c.transform.opacity = (f64::from(s.transform.opacity) * s.repeater.opacity.powi(i as i32)) as f32;
            out.push(c);
        }
    }
    out
}

/// The media time at which a graphic clip's layers are read at media time `mt` (Responsive Design
/// – Time), and the clip-relative time and clip length (media time) for rolls.
pub fn graphic_time(item: &TrackItem, mt: Tick) -> (Tick, Tick, Tick) {
    let u = mt - item.source_in;
    let d = Tick((item.duration.0 as f64 * item.speed.abs().max(1e-9)).round() as i64);
    let t = match item.graphic.as_deref() {
        Some(m) if m.has_responsive_time() => remap_time(m, u, d),
        _ => mt,
    };
    (t, u, d)
}

/// Union of the layers' bounds (with background padding) for rolls and crawls.
fn content_bounds(specs: &[LayerSpec]) -> Option<[f64; 4]> {
    let mut b: Option<[f64; 4]> = None;
    for s in specs.iter().filter(|s| s.enabled) {
        let mut lb = layer_bounds(s);
        if let Some((_, pad, _)) = s.appearance.background {
            let k = s.transform.scale.x.abs().max(s.transform.scale.y.abs());
            let p = pad as f64 * k;
            lb = [lb[0] - p, lb[1] - p, lb[2] + p, lb[3] + p];
        }
        b = Some(match b {
            Some(a) => [a[0].min(lb[0]), a[1].min(lb[1]), a[2].max(lb[2]), a[3].max(lb[3])],
            None => lb,
        });
    }
    b
}

/// A graphic clip's layers at media time `mt` as shown: `(effect index, layer)` in paint order,
/// with Responsive Design – Time, pins and the roll / crawl offset applied. Includes hidden
/// layers (their `enabled` is false).
pub fn item_layer_specs(item: &TrackItem, mt: Tick, canvas: (u32, u32)) -> Vec<(usize, LayerSpec)> {
    let (t, u, d) = graphic_time(item, mt);
    let mut idx = Vec::new();
    let mut specs = Vec::new();
    for (i, e) in item.effects.iter().enumerate() {
        if filmcraft_project::graphic::is_layer(e)
            && let Some(s) = eval_layer(e, t, canvas)
        {
            // one layer can be several copies: they all belong to the same effect
            for copy in expand_repeaters(vec![s]) {
                idx.push(i);
                specs.push(copy);
            }
        }
    }
    let mut plain: Vec<LayerSpec> = specs;
    apply_merges(&mut plain);
    apply_pins(&mut plain, canvas);
    if let Some(meta) = item.graphic.as_deref() {
        apply_roll(meta, &mut plain, u, d, canvas);
    }
    idx.into_iter().zip(plain).collect()
}

/// Move every layer by the roll / crawl offset at clip time `u` of a clip `d` long.
pub fn apply_roll(meta: &GraphicMeta, specs: &mut [LayerSpec], u: Tick, d: Tick, canvas: (u32, u32)) {
    if meta.roll.mode == filmcraft_project::RollMode::Off {
        return;
    }
    let Some(cb) = content_bounds(specs) else { return };
    let (dx, dy) = roll_offset(&meta.roll, u, d, canvas, cb);
    for s in specs.iter_mut() {
        s.transform.position = Vec2::new(s.transform.position.x + dx, s.transform.position.y + dy);
    }
}

/// Draw all layers of a graphic clip at media time `mt` onto `out`; `m` maps graphic canvas
/// pixels to `out` pixels.
/// One frame's duration at a sequence's frame rate, which is what a shutter angle is measured in.
pub fn frame_ticks(seq: &filmcraft_project::Sequence) -> Tick {
    let fps = seq.settings.frame_rate.as_f64();
    Tick(if fps > 0.0 { (TICKS_PER_SECOND as f64 / fps).round() as i64 } else { TICKS_PER_SECOND / 25 })
}

/// `frame` is one frame's duration: motion blur opens its shutter for a fraction of it.
pub fn render_graphic(item: &TrackItem, mt: Tick, frame: Tick, canvas: (u32, u32), m: &Affine, out: &mut Image) {
    let specs: Vec<LayerSpec> = item_layer_specs(item, mt, canvas).into_iter().map(|(_, s)| s).collect();
    if !has_blur(&specs) {
        draw_specs(&specs, m, out);
        return;
    }
    let mut sample = |tk: Tick| -> Vec<LayerSpec> { item_layer_specs(item, tk, canvas).into_iter().map(|(_, s)| s).collect() };
    draw_specs_blurred(&specs, mt, frame, &mut sample, m, out);
}

/// Draw a graphic's layers (an effect list, without clip settings) at time `t` onto `out`.
pub fn render_graphic_layers(effects: &[EffectInstance], t: Tick, frame: Tick, canvas: (u32, u32), m: &Affine, out: &mut Image) {
    let specs = graphic_specs(effects, t, canvas);
    if !has_blur(&specs) {
        draw_specs(&specs, m, out);
        return;
    }
    let mut sample = |tk: Tick| -> Vec<LayerSpec> { graphic_specs(effects, tk, canvas) };
    draw_specs_blurred(&specs, t, frame, &mut sample, m, out);
}

fn has_blur(specs: &[LayerSpec]) -> bool {
    specs.iter().any(|s| s.blur.is_some())
}

/// Motion blur, before compositing: a layer with it on is drawn at several sub-times across the
/// shutter and averaged, premultiplied, so a moving edge smears along its path instead of stepping.
/// A layer without it keeps the single image it would have had anyway, and a frame with no blur
/// anywhere never comes through here.
fn draw_specs_blurred(base: &[LayerSpec], t: Tick, frame: Tick, sample: &mut dyn FnMut(Tick) -> Vec<LayerSpec>, m: &Affine, out: &mut Image) {
    let mut rasters: Vec<Option<Arc<LayerRaster>>> =
        base.iter().map(|spec| raster_layer_cached(spec, &xform(&m.then_apply(&layer_world_matrix(spec, base))), out.w, out.h)).collect();
    for i in 0..base.len() {
        let Some(blur) = base[i].blur else { continue };
        let n = blur.samples.clamp(2, 16);
        let span = Tick((frame.0 as f64 * (blur.shutter_angle / 360.0)).round() as i64);
        if span.0 <= 0 {
            continue;
        }
        let mut acc = vec![0.0f32; out.w * out.h * 4];
        let mut any = false;
        for k in 0..n {
            // the shutter is centred on the frame time, and the samples sit inside it
            let dt = span.0 as f64 * ((f64::from(k) + 0.5) / f64::from(n) - 0.5);
            let tk = t + Tick(dt.round() as i64);
            let specs = sample(tk);
            let Some(spec) = specs.iter().find(|s| s.uid == base[i].uid).or_else(|| specs.get(i)) else { continue };
            let Some(r) = raster_layer_cached(spec, &xform(&m.then_apply(&layer_world_matrix(spec, &specs))), out.w, out.h) else { continue };
            any = true;
            let wgt = 1.0 / n as f32;
            for y in 0..r.img.h {
                let oy = r.y + y as i32;
                if oy < 0 || oy >= out.h as i32 {
                    continue;
                }
                for x in 0..r.img.w {
                    let ox = r.x + x as i32;
                    if ox < 0 || ox >= out.w as i32 {
                        continue;
                    }
                    let px = r.img.get(x, y);
                    let o = (oy as usize * out.w + ox as usize) * 4;
                    for c in 0..4 {
                        acc[o + c] += px[c] * wgt;
                    }
                }
            }
        }
        if any {
            let mut img = Image::new(out.w, out.h);
            img.px.copy_from_slice(&acc);
            rasters[i] = Some(Arc::new(LayerRaster { x: 0, y: 0, img }));
        }
    }
    apply_mattes(base, &mut rasters);
    for r in rasters.iter().flatten() {
        composite_raster(out, r, 0, 0);
    }
}

fn draw_specs(specs: &[LayerSpec], m: &Affine, out: &mut Image) {
    let mut rasters: Vec<Option<Arc<LayerRaster>>> =
        specs.iter().map(|spec| raster_layer_cached(spec, &xform(&m.then_apply(&layer_world_matrix(spec, specs))), out.w, out.h)).collect();
    apply_mattes(specs, &mut rasters);
    for r in rasters.iter().flatten() {
        composite_raster(out, r, 0, 0);
    }
}

/// Track mattes, before anything is composited: a layer with a matte keeps its pixels only where
/// the layer above it (the next one in paint order) lets them through.
fn apply_mattes(specs: &[LayerSpec], rasters: &mut [Option<Arc<LayerRaster>>]) {
    for i in 0..specs.len() {
        let mode = specs[i].matte;
        if mode == 0 {
            continue;
        }
        let Some(matte) = rasters.get(i + 1).and_then(|r| r.clone()) else { continue };
        if let Some(own) = rasters[i].as_mut() {
            apply_matte(Arc::make_mut(own), &matte, mode);
        }
    }
}

/// `own *= coverage(matte)`: the matte's alpha or luma, inverted or not (`MATTE_OPTS`). A matte
/// pixel outside the matte layer's raster is empty, so an alpha matte cuts there and an inverted
/// one keeps there, exactly as if the matte layer had no pixels.
fn apply_matte(own: &mut LayerRaster, matte: &LayerRaster, mode: u32) {
    let (w, h) = (own.img.w, own.img.h);
    for y in 0..h {
        for x in 0..w {
            let mx = own.x + x as i32 - matte.x;
            let my = own.y + y as i32 - matte.y;
            let inside = mx >= 0 && my >= 0 && mx < matte.img.w as i32 && my < matte.img.h as i32;
            let cov = if !inside {
                if matches!(mode, 1 | 3) { 0.0 } else { 1.0 }
            } else {
                let m = matte.img.get(mx as usize, my as usize);
                let a = m[3].clamp(0.0, 1.0);
                let luma = (0.2126 * m[0] + 0.7152 * m[1] + 0.0722 * m[2]).clamp(0.0, 1.0);
                match mode {
                    1 => a,
                    2 => 1.0 - a,
                    3 => luma,
                    4 => 1.0 - luma,
                    _ => 1.0,
                }
            };
            let i = (y * w + x) * 4;
            for k in 0..4 {
                own.img.px[i + k] *= cov;
            }
        }
    }
}

/// All layers composed into one tight image (for the GPU plan): `(image, x, y)` in output pixels.
pub fn render_graphic_tight(item: &TrackItem, mt: Tick, frame: Tick, canvas: (u32, u32), m: &Affine, w: usize, h: usize) -> Option<(Image, i32, i32)> {
    let specs = item_layer_specs(item, mt, canvas);
    let all_specs: Vec<LayerSpec> = specs.iter().map(|(_, s)| s.clone()).collect();
    if has_blur(&all_specs) {
        // a blurred layer reaches past its own bounds, so the frame is drawn whole instead of tight
        let mut full = Image::new(w, h);
        render_graphic(item, mt, frame, canvas, m, &mut full);
        return Some((full, 0, 0));
    }
    let mut slots: Vec<Option<Arc<LayerRaster>>> =
        specs.iter().map(|(_, spec)| raster_layer_cached(spec, &xform(&m.then_apply(&layer_world_matrix(spec, &all_specs))), w, h)).collect();
    apply_mattes(&all_specs, &mut slots);
    let rasters: Vec<Arc<LayerRaster>> = slots.into_iter().flatten().collect();
    let x0 = rasters.iter().map(|r| r.x).min()?.max(0);
    let y0 = rasters.iter().map(|r| r.y).min()?.max(0);
    let x1 = rasters.iter().map(|r| r.x + r.img.w as i32).max()?.min(w as i32);
    let y1 = rasters.iter().map(|r| r.y + r.img.h as i32).max()?.min(h as i32);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let mut img = Image::new((x1 - x0) as usize, (y1 - y0) as usize);
    for r in &rasters {
        composite_raster(&mut img, r, -x0, -y0);
    }
    Some((img, x0, y0))
}

#[cfg(test)]
mod tests;
