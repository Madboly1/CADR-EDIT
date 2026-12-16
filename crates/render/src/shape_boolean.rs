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
        if let Some(reverse) = keep(op, true, b, p, q) {
            kept.push(if reverse { (q, p) } else { (p, q) });
        }
    }
    for (p, q) in b_pieces {
        if let Some(reverse) = keep(op, false, a, p, q) {
            kept.push(if reverse { (q, p) } else { (p, q) });
        }
    }
    stitch(dedup(kept))
}

/// Two outlines that share an edge each contribute a piece along it, and the two pieces are the
/// same piece: keeping both would leave the stitching with two ways to continue from the same
/// vertex. The first one wins.
fn dedup(pieces: Vec<([f32; 2], [f32; 2])>) -> Vec<([f32; 2], [f32; 2])> {
    const EPS: f32 = 0.01;
    let key = |p: [f32; 2]| ((p[0] / EPS).round() as i64, (p[1] / EPS).round() as i64);
    let mut seen: std::collections::HashSet<((i64, i64), (i64, i64))> = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(pieces.len());
    for (p, q) in pieces {
        if seen.insert((key(p), key(q))) {
            out.push((p, q));
        }
    }
    out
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
        for v in other {
            if let Some(t) = vertex_on_segment(*v, p, q) {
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

/// Whether the operation keeps a piece, and whether it runs the other way in the result.
///
/// A piece is either plainly inside the other outline, plainly outside it, or lying along it. The
/// third case is the common one for shapes that share an edge or sit side by side, and it needs its
/// own answer: two outlines that run the same way along a shared edge are on the same side of it,
/// so the edge is the union's own boundary (kept), the intersection's boundary (kept) and nothing
/// at all in an exclusion; a subtraction keeps it only where the two run opposite ways and the
/// edge is left behind. `from_a` says which of the two outlines the piece came from, because a
/// subtraction keeps B's covered pieces as the hole's inner edge, running the other way.
fn keep(op: BoolOp, from_a: bool, other: &[[f32; 2]], p: [f32; 2], q: [f32; 2]) -> Option<bool> {
    if let Some(same_way) = coincident_way(other, p, q, midpoint(p, q)) {
        return match op {
            BoolOp::Add | BoolOp::Intersect if same_way => Some(false),
            BoolOp::Subtract if from_a && !same_way => Some(false),
            _ => None,
        };
    }
    let inside = inside_outline(other, midpoint(p, q));
    match (op, from_a) {
        (BoolOp::Add, _) | (BoolOp::Subtract, true) => (!inside).then_some(false),
        (BoolOp::Subtract, false) => inside.then_some(true),
        (BoolOp::Intersect, _) => inside.then_some(false),
        // an exclusion keeps what only one of the two covers; B's covered edge is the hole's rim
        (BoolOp::Exclude, true) => (!inside).then_some(false),
        (BoolOp::Exclude, false) => Some(inside),
    }
}

/// Some(true) when the piece runs along an edge of `poly` in the same direction, Some(false) when
/// it runs along one the other way, None when the piece is not on the outline at all.
fn coincident_way(poly: &[[f32; 2]], p: [f32; 2], q: [f32; 2], m: [f32; 2]) -> Option<bool> {
    let n = poly.len();
    let (rx, ry) = (q[0] - p[0], q[1] - p[1]);
    for i in 0..n {
        let (c, d) = (poly[i], poly[(i + 1) % n]);
        if vertex_on_segment(m, c, d).is_none() {
            continue;
        }
        let (sx, sy) = (d[0] - c[0], d[1] - c[1]);
        let dot = rx * sx + ry * sy;
        if dot.abs() < 1e-6 {
            continue;
        }
        return Some(dot > 0.0);
    }
    None
}

/// Where a vertex of the other outline sits on `p→q`, as a fraction along it.
fn vertex_on_segment(v: [f32; 2], p: [f32; 2], q: [f32; 2]) -> Option<f32> {
    let (rx, ry) = (q[0] - p[0], q[1] - p[1]);
    let len2 = rx * rx + ry * ry;
    if len2 < 1e-12 {
        return None;
    }
    let t = ((v[0] - p[0]) * rx + (v[1] - p[1]) * ry) / len2;
    if !(-1e-4..=1.0 + 1e-4).contains(&t) {
        return None;
    }
    let (cx, cy) = (p[0] + rx * t, p[1] + ry * t);
    if (v[0] - cx).abs() <= 1e-3 && (v[1] - cy).abs() <= 1e-3 { Some(t) } else { None }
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
            let (kx, ky) = snap(cur);
            let next = (-1..=1)
                .flat_map(|dx| (-1..=1).map(move |dy| (dx, dy)))
                .filter_map(|(dx, dy)| key.get(&(kx + dx, ky + dy)))
                .flatten()
                .copied()
                .find(|&i| !used[i]);
            let Some(next) = next else { break };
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
