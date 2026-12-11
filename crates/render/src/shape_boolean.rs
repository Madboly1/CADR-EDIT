//! Merge Paths: the boolean combination of two shape outlines (After Effects' Merge Paths).
//!
//! Both inputs are closed polylines in layer pixels, already sampled by
//! [`crate::shape_path::outline`], so the work here is on straight segments only. The method is
//! split, classify, keep, stitch:
//!
//! 1. every segment of A is split where it crosses a segment of B (and the other way round), so
//!    the two outlines share a vertex at every crossing;
//! 2. each piece is classified by whether its midpoint is inside the other outline;
//! 3. the pieces the operation keeps are collected, with the pieces of B reversed where the
//!    result runs the other way round (a subtracted hole);
//! 4. the pieces are stitched back into closed loops by joining their endpoints.
//!
//! That is exact for outlines that cross cleanly, which is what a shape's sampled outline gives
//! (an ellipse is 64 straight pieces, a polygon has no curves at all). Outlines that merely touch,
//! or that share a whole edge, are where a segment-based method like this is weakest: a piece that
//! lies exactly along the other outline is classified by one midpoint and may be kept or dropped
//! as a whole. Those cases are rare in hand-made graphics and the result stays a valid outline
//! either way; a sweep-line clipper would settle them and is the upgrade path if it ever shows.

use std::collections::HashMap;

/// What a merge does with the two outlines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolOp {
    /// A + B: everything either covers.
    Add,
    /// A − B: A with B cut out of it.
    Subtract,
    /// A ∩ B: only what both cover.
    Intersect,
    /// A ⊕ B: everything, except what both cover.
    Exclude,
}

impl BoolOp {
    /// The choice index of a merge operator (`MERGE_OPTS`), or `None` for "no merge".
    pub fn from_choice(c: u32) -> Option<Self> {
        match c {
            1 => Some(Self::Add),
            2 => Some(Self::Subtract),
            3 => Some(Self::Intersect),
            4 => Some(Self::Exclude),
            _ => None,
        }
    }
}

/// The merged outline of `a` and `b`, as closed loops in the same space. More than one loop comes
/// back when the result falls apart (two separate islands) or has a hole: a loop inside another
/// loop is a hole when the fill is read with the even-odd rule, which is how a shape is filled.
pub fn merge(a: &[[f32; 2]], b: &[[f32; 2]], op: BoolOp) -> Vec<Vec<[f32; 2]>> {
    if a.len() < 3 || b.len() < 3 {
        return match op {
            BoolOp::Add => vec![a.to_vec()],
            BoolOp::Subtract | BoolOp::Intersect => vec![a.to_vec()],
            BoolOp::Exclude => vec![a.to_vec()],
        };
    }
    let a_pieces = split_against(a, b);
    let b_pieces = split_against(b, a);
    let mut kept: Vec<([f32; 2], [f32; 2])> = Vec::new();
    for (p, q) in a_pieces {
        let inside = inside_outline(b, midpoint(p, q));
        match op {
            BoolOp::Add | BoolOp::Exclude if !inside => kept.push((p, q)),
            BoolOp::Subtract if !inside => kept.push((p, q)),
            BoolOp::Intersect if inside => kept.push((p, q)),
            _ => {}
        }
    }
    for (p, q) in b_pieces {
        let inside = inside_outline(a, midpoint(p, q));
        match op {
            // a union keeps B where it is not already covered by A
            BoolOp::Add if !inside => kept.push((p, q)),
            // a subtraction cuts B out of A: B's inside edge runs the other way round
            BoolOp::Subtract if inside => kept.push((q, p)),
            BoolOp::Intersect if inside => kept.push((p, q)),
            // an exclusion keeps B where A does not cover it, and B's inside edge reversed
            BoolOp::Exclude if !inside => kept.push((p, q)),
            BoolOp::Exclude if inside => kept.push((q, p)),
            _ => {}
        }
    }
    stitch(kept)
}

/// Split every segment of `s` at its crossings with `other`, keeping the pieces in order.
fn split_against(s: &[[f32; 2]], other: &[[f32; 2]]) -> Vec<([f32; 2], [f32; 2])> {
    let n = s.len();
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let p = s[i];
        let q = s[(i + 1) % n];
        let mut cuts: Vec<f32> = Vec::new();
        let m = other.len();
        for j in 0..m {
            let c = other[j];
            let d = other[(j + 1) % m];
            if let Some(t) = segment_cross(p, q, c, d) {
                cuts.push(t);
            }
        }
        cuts.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        cuts.dedup_by(|x, y| (*x - *y).abs() < 1e-6);
        let mut prev = 0.0f32;
        for t in cuts {
            if t > 1e-6 && t < 1.0 - 1e-6 && t > prev + 1e-6 {
                out.push((lerp(p, q, prev), lerp(p, q, t)));
                prev = t;
            }
        }
        out.push((lerp(p, q, prev), q));
    }
    out
}

/// Where segment `p→q` crosses `c→d`, as a fraction along `p→q`. Parallel segments and crossings
/// at an endpoint of either segment do not count: the endpoints are already vertices.
fn segment_cross(p: [f32; 2], q: [f32; 2], c: [f32; 2], d: [f32; 2]) -> Option<f32> {
    let r = (q[0] - p[0], q[1] - p[1]);
    let s = (d[0] - c[0], d[1] - c[1]);
    let den = r.0 * s.1 - r.1 * s.0;
    if den.abs() < 1e-9 {
        return None;
    }
    let (cx, cy) = (c[0] - p[0], c[1] - p[1]);
    let t = (cx * s.1 - cy * s.0) / den;
    let u = (cx * r.1 - cy * r.0) / den;
    let eps = 1e-6;
    if t > eps && t < 1.0 - eps && u > eps && u < 1.0 - eps { Some(t) } else { None }
}

fn lerp(p: [f32; 2], q: [f32; 2], t: f32) -> [f32; 2] {
    [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]
}

fn midpoint(p: [f32; 2], q: [f32; 2]) -> [f32; 2] {
    [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0]
}

/// Whether a point is inside a closed outline, by the even-odd rule (the rule the fill uses).
pub fn inside_outline(poly: &[[f32; 2]], p: [f32; 2]) -> bool {
    let n = poly.len();
    let mut inside = false;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if p[0] < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// Join the kept pieces into closed loops. Pieces are matched end to start, with a tolerance in
/// layer pixels so a split that landed a hair apart still joins.
fn stitch(pieces: Vec<([f32; 2], [f32; 2])>) -> Vec<Vec<[f32; 2]>> {
    const EPS: f32 = 0.05;
    let mut used = vec![false; pieces.len()];
    let mut key: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let snap = |p: [f32; 2]| ((p[0] / EPS).round() as i64, (p[1] / EPS).round() as i64);
    for (i, (p, _)) in pieces.iter().enumerate() {
        key.entry(snap(*p)).or_default().push(i);
    }
    let mut loops: Vec<Vec<[f32; 2]>> = Vec::new();
    for start in 0..pieces.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let (first, mut cur) = pieces[start];
        let mut loop_pts = vec![first];
        for _ in 0..pieces.len() {
            loop_pts.push(cur);
            if (cur[0] - first[0]).abs() < EPS && (cur[1] - first[1]).abs() < EPS {
                break;
            }
            let Some(cands) = key.get(&snap(cur)) else { break };
            let Some(&next) = cands.iter().find(|&&i| !used[i]) else { break };
            used[next] = true;
            cur = pieces[next].1;
        }
        if loop_pts.len() >= 4 {
            // the closing vertex repeats the first one; the fill closes the loop itself
            loop_pts.pop();
            loops.push(loop_pts);
        }
    }
    loops
}

#[cfg(test)]
mod tests;
