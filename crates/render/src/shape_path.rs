//! Shape outlines and what can be done to them before they are painted: Trim Paths, dashes, and
//! turning a stroke into polygons that a coverage mask can fill.
//!
//! A shape layer's outline is a closed polyline in layer pixels. Curves are sampled into short
//! segments here, once, so trimming and dashing work on a length that is easy to measure and a
//! stroke can be built from the same points the fill uses.

use filmcraft_project::graphic::ShapeProps;

/// Segments a quarter circle is sampled into; enough that a large ellipse reads as smooth.
const ARC_STEPS: usize = 16;

/// Segments one cubic of a path is sampled into.
const CURVE_STEPS: usize = 12;

/// The closed outline of a shape layer, in layer pixels, centred on the layer origin and moved by
/// the shape's own offset.
pub fn outline(s: &ShapeProps) -> Vec<[f32; 2]> {
    let (hw, hh) = (s.size.0 / 2.0, s.size.1 / 2.0);
    let mut pts = match s.shape {
        1 => ellipse(hw, hh),
        2 => regular(s.sides.max(3) as usize, hw, hh, 0.0),
        3 if s.points.len() >= 3 => path_points(s),
        4 => star(s),
        _ => round_rect(hw, hh, s.corner_radius.max(0.0)),
    };
    if s.offset_paths != 0.0 {
        pts = offset_normals(&pts, s.offset_paths);
    }
    for p in &mut pts {
        p[0] += s.offset.0;
        p[1] += s.offset.1;
    }
    pts
}

/// Move a closed polyline along its own normals: each vertex steps along the average of the
/// normals of the edges it joins, so a rectangle grows by `d` on every side and an ellipse grows
/// evenly round its rim. A negative `d` pulls the outline inward. Points are kept distinct, so a
/// shape that is pushed past its own centre folds instead of collapsing to one point.
pub fn offset_normals(pts: &[[f32; 2]], d: f32) -> Vec<[f32; 2]> {
    let n = pts.len();
    if n < 3 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let prev = pts[(i + n - 1) % n];
        let cur = pts[i];
        let next = pts[(i + 1) % n];
        let e0 = (cur[0] - prev[0], cur[1] - prev[1]);
        let e1 = (next[0] - cur[0], next[1] - cur[1]);
        // the edge normals, pointing out of the shape for a clockwise outline in screen pixels
        let n0 = normal(e0);
        let n1 = normal(e1);
        let (mut nx, mut ny) = (n0.0 + n1.0, n0.1 + n1.1);
        let len = (nx * nx + ny * ny).sqrt();
        if len < 1e-6 {
            // a spike: fall back to the incoming edge's normal
            (nx, ny) = n0;
            let l = (nx * nx + ny * ny).sqrt().max(1e-6);
            nx /= l;
            ny /= l;
        } else {
            nx /= len;
            ny /= len;
            // the mitre at a corner needs the extra length of the average normal
            let cos = n0.0 * nx + n0.1 * ny;
            let scale = if cos.abs() > 1e-3 { 1.0 / cos } else { 1.0 };
            nx *= scale;
            ny *= scale;
        }
        out.push([cur[0] + nx * d, cur[1] + ny * d]);
    }
    out
}

/// The outward normal of an edge in screen pixels (y down), pointing away from the shape for an
/// outline that runs clockwise on screen.
fn normal(e: (f32, f32)) -> (f32, f32) {
    let l = (e.0 * e.0 + e.1 * e.1).sqrt().max(1e-6);
    (e.1 / l, -e.0 / l)
}

fn ellipse(hw: f32, hh: f32) -> Vec<[f32; 2]> {
    let n = ARC_STEPS * 4;
    (0..n)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / n as f32;
            [a.cos() * hw, a.sin() * hh]
        })
        .collect()
}

fn regular(n: usize, hw: f32, hh: f32, rotation: f32) -> Vec<[f32; 2]> {
    (0..n)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2 + rotation;
            [a.cos() * hw, a.sin() * hh]
        })
        .collect()
}

/// A star (inner and outer radius alternating) or a regular polygon, turned by its own rotation.
fn star(s: &ShapeProps) -> Vec<[f32; 2]> {
    let n = s.star_points.max(3) as usize;
    let rot = s.star_rotation.to_radians();
    if s.star_type == 1 {
        return (0..n)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2 + rot;
                [a.cos() * s.star_outer, a.sin() * s.star_outer]
            })
            .collect();
    }
    (0..n * 2)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / (n * 2) as f32 - std::f32::consts::FRAC_PI_2 + rot;
            let r = if i % 2 == 0 { s.star_outer } else { s.star_inner };
            [a.cos() * r, a.sin() * r]
        })
        .collect()
}

/// A rectangle whose corners are arcs of `r` (a plain rectangle when `r` is 0).
fn round_rect(hw: f32, hh: f32, r: f32) -> Vec<[f32; 2]> {
    let r = r.min(hw).min(hh).max(0.0);
    if r <= 0.01 {
        return vec![[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]];
    }
    let mut pts = Vec::new();
    // corners: (centre, start angle) clockwise from the top-left
    for (cx, cy, a0) in [(-hw + r, -hh + r, 180.0f32), (hw - r, -hh + r, 270.0), (hw - r, hh - r, 0.0), (-hw + r, hh - r, 90.0)] {
        for i in 0..=ARC_STEPS {
            let a = (a0 + 90.0 * i as f32 / ARC_STEPS as f32).to_radians();
            pts.push([cx + a.cos() * r, cy + a.sin() * r]);
        }
    }
    pts
}

/// The vertices of a path layer, with each curved edge sampled into segments.
fn path_points(s: &ShapeProps) -> Vec<[f32; 2]> {
    let n = s.points.len();
    let mut pts = Vec::new();
    for i in 0..n {
        let a = s.points[i];
        let b = s.points[(i + 1) % n];
        match (s.handles.get(2 * i), s.handles.get(2 * i + 1)) {
            (Some(c1), Some(c2)) => {
                for k in 0..CURVE_STEPS {
                    let t = k as f32 / CURVE_STEPS as f32;
                    pts.push(cubic(a, *c1, *c2, b, t));
                }
            }
            _ => pts.push(a),
        }
    }
    pts
}

fn cubic(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    [a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0], a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1]]
}

/// The length of every segment of `pts` walked as a closed loop when `closed`.
fn segment_lengths(pts: &[[f32; 2]], closed: bool) -> Vec<f32> {
    let n = pts.len();
    let last = if closed { n } else { n.saturating_sub(1) };
    (0..last)
        .map(|i| {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
        })
        .collect()
}

/// Total length of a closed outline.
pub fn perimeter(pts: &[[f32; 2]]) -> f32 {
    segment_lengths(pts, true).iter().sum()
}

/// The point `d` pixels along the outline from vertex `i` in the direction of travel.
fn along(pts: &[[f32; 2]], i: usize, d: f32) -> [f32; 2] {
    let a = pts[i % pts.len()];
    let b = pts[(i + 1) % pts.len()];
    let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    if len <= 1e-6 {
        return a;
    }
    let u = (d / len).clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u]
}

/// Trim Paths: the part of the closed outline between `start` and `end` (fractions of its length,
/// both moved by `offset`), as an open polyline. The whole outline comes back closed when the
/// range covers it.
pub fn trim(pts: &[[f32; 2]], trim: (f32, f32, f32)) -> (Vec<[f32; 2]>, bool) {
    let (start, end, offset) = trim;
    if pts.len() < 3 {
        return (pts.to_vec(), true);
    }
    let mut a = start + offset;
    let mut b = end + offset;
    if (b - a).abs() < 1e-6 || (b - a).abs() >= 1.0 {
        return (pts.to_vec(), true);
    }
    if b < a {
        std::mem::swap(&mut a, &mut b);
    }
    let total = perimeter(pts);
    if total <= 1e-6 {
        return (pts.to_vec(), true);
    }
    let mut out = Vec::new();
    walk(pts, a.rem_euclid(1.0) * total, b.rem_euclid(1.0) * total, total, &mut out);
    if out.len() < 2 { (pts.to_vec(), true) } else { (out, false) }
}

/// Append the outline from `from` to `to` (pixels along the loop, `to` may wrap past the end).
fn walk(pts: &[[f32; 2]], from: f32, to: f32, total: f32, out: &mut Vec<[f32; 2]>) {
    let lens = segment_lengths(pts, true);
    let to = if to <= from { to + total } else { to };
    let mut travelled = 0.0f32;
    let mut started = false;
    for (i, len) in lens.iter().enumerate() {
        let next = travelled + len;
        if next < from {
            travelled = next;
            continue;
        }
        if !started {
            out.push(along(pts, i, from - travelled));
            started = true;
        }
        if next >= to {
            out.push(along(pts, i, to - travelled));
            return;
        }
        out.push(pts[(i + 1) % pts.len()]);
        travelled = next;
    }
}

/// Split a polyline into dashes: `dash` pixels of line, then `gap` of nothing.
pub fn dashes(pts: &[[f32; 2]], closed: bool, dash: (f32, f32)) -> Vec<Vec<[f32; 2]>> {
    let (on, off) = dash;
    if on <= 0.01 {
        return vec![pts.to_vec()];
    }
    let mut lens = segment_lengths(pts, closed);
    if closed {
        let a = pts[pts.len() - 1];
        let b = pts[0];
        lens.push(((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt());
    }
    let cycle = on + off.max(0.01);
    let mut out = Vec::new();
    let mut current: Vec<[f32; 2]> = Vec::new();
    let mut travelled = 0.0f32;
    for (i, len) in lens.iter().enumerate() {
        let mut done = 0.0f32;
        while done < *len {
            let pos = travelled + done;
            let phase = pos % cycle;
            let step = if phase < on { (on - phase).min(len - done) } else { (cycle - phase).min(len - done) };
            let (p0, p1) = (along(pts, i, done), along(pts, i, done + step));
            if phase < on {
                if current.is_empty() {
                    current.push(p0);
                }
                current.push(p1);
            } else if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            done += step.max(1e-4);
        }
        travelled += len;
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// The polygons whose union is a stroke of `pts` at `width`, with the given cap and join.
pub fn stroke(pts: &[[f32; 2]], closed: bool, width: f32, cap: u32, join: u32) -> Vec<Vec<[f32; 2]>> {
    let hw = (width / 2.0).max(0.01);
    let mut out = Vec::new();
    if pts.len() < 2 {
        return out;
    }
    let n = pts.len();
    let segs = if closed { n } else { n - 1 };
    for i in 0..segs {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        out.push(quad(a, b, hw));
        let joint = if i + 1 < segs || closed { Some(pts[(i + 1) % n]) } else { None };
        if let Some(j) = joint {
            let (prev, next) = (a, pts[(i + 2) % n]);
            out.push(joint_shape(j, prev, next, hw, join));
        }
    }
    if !closed {
        for (p, towards) in [(pts[0], pts[1]), (pts[n - 1], pts[n - 2])] {
            if let Some(c) = cap_shape(p, towards, hw, cap) {
                out.push(c);
            }
        }
    }
    out
}

/// The rectangle covering one segment.
fn quad(a: [f32; 2], b: [f32; 2], hw: f32) -> Vec<[f32; 2]> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt().max(1e-6);
    let (nx, ny) = (-dy / len * hw, dx / len * hw);
    vec![[a[0] + nx, a[1] + ny], [b[0] + nx, b[1] + ny], [b[0] - nx, b[1] - ny], [a[0] - nx, a[1] - ny]]
}

/// A disc at `c`, sampled as a polygon.
fn disc(c: [f32; 2], r: f32) -> Vec<[f32; 2]> {
    (0..ARC_STEPS * 2)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / (ARC_STEPS * 2) as f32;
            [c[0] + a.cos() * r, c[1] + a.sin() * r]
        })
        .collect()
}

/// The wedge a join adds at `at`, between the incoming and outgoing directions.
fn joint_shape(at: [f32; 2], prev: [f32; 2], next: [f32; 2], hw: f32, join: u32) -> Vec<[f32; 2]> {
    if join == 1 {
        return disc(at, hw);
    }
    let d1 = unit(at, prev);
    let d2 = unit(at, next);
    let n1 = [-d1[1] * hw, d1[0] * hw];
    let n2 = [-d2[1] * hw, d2[0] * hw];
    let (p1, p2) = ([at[0] + n1[0], at[1] + n1[1]], [at[0] + n2[0], at[1] + n2[1]]);
    let (q1, q2) = ([at[0] - n1[0], at[1] - n1[1]], [at[0] - n2[0], at[1] - n2[1]]);
    let mut out = vec![[at[0], at[1]], p1, p2, [at[0], at[1]], q1, q2];
    if join == 0
        && let Some(tip) = miter_tip(at, d1, d2, hw)
    {
        out = vec![[at[0], at[1]], p1, tip, p2, [at[0], at[1]], q1, q2];
    }
    out
}

/// Where the two outer edges of a miter join meet, when the corner is sharp enough to have one.
fn miter_tip(at: [f32; 2], d1: [f32; 2], d2: [f32; 2], hw: f32) -> Option<[f32; 2]> {
    let bis = unit2([d1[0] - d2[0], d1[1] - d2[1]]);
    let len = (bis[0] * bis[0] + bis[1] * bis[1]).sqrt();
    if len < 1e-4 {
        return None;
    }
    let cos_half = ((1.0 + d1[0] * d2[0] + d1[1] * d2[1]) / 2.0).max(0.0).sqrt();
    if cos_half < 0.25 {
        return None;
    }
    let reach = (hw / cos_half).min(hw * 4.0);
    Some([at[0] + bis[0] * reach, at[1] + bis[1] * reach])
}

fn unit(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    unit2([a[0] - b[0], a[1] - b[1]])
}

fn unit2(v: [f32; 2]) -> [f32; 2] {
    let l = (v[0] * v[0] + v[1] * v[1]).sqrt().max(1e-6);
    [v[0] / l, v[1] / l]
}

/// What a cap adds at the end of an open stroke.
fn cap_shape(p: [f32; 2], towards: [f32; 2], hw: f32, cap: u32) -> Option<Vec<[f32; 2]>> {
    match cap {
        1 => Some(disc(p, hw)),
        2 => {
            let d = unit(p, towards);
            let (nx, ny) = (-d[1] * hw, d[0] * hw);
            let tip = [p[0] - d[0] * hw, p[1] - d[1] * hw];
            Some(vec![[p[0] + nx, p[1] + ny], [tip[0] + nx, tip[1] + ny], [tip[0] - nx, tip[1] - ny], [p[0] - nx, p[1] - ny]])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> ShapeProps {
        ShapeProps {
            shape: 0,
            size: (200.0, 100.0),
            sides: 6,
            corner_radius: 0.0,
            points: Vec::new(),
            handles: Vec::new(),
            offset: (0.0, 0.0),
            star_type: 0,
            star_points: 5,
            star_inner: 50.0,
            star_outer: 100.0,
            star_rotation: 0.0,
            fill_opacity: 1.0,
            cap: 1,
            join: 1,
            dash: (0.0, 0.0),
            trim: (0.0, 1.0, 0.0),
            offset_paths: 0.0,
            merge: 0,
        }
    }

    #[test]
    fn a_rectangle_outline_is_its_four_corners_and_a_star_alternates_its_radii() {
        let r = outline(&rect());
        assert_eq!(r.len(), 4);
        assert_eq!(r[0], [-100.0, -50.0]);
        let mut s = rect();
        s.shape = 4;
        let star = outline(&s);
        assert_eq!(star.len(), 10, "five points, inner and outer");
        let inner = (star[1][0] * star[1][0] + star[1][1] * star[1][1]).sqrt();
        let outer = (star[0][0] * star[0][0] + star[0][1] * star[0][1]).sqrt();
        assert!((inner - 50.0).abs() < 0.01 && (outer - 100.0).abs() < 0.01);
    }

    #[test]
    fn the_shape_offset_moves_every_point() {
        let mut s = rect();
        s.offset = (10.0, -5.0);
        let r = outline(&s);
        assert_eq!(r[0], [-90.0, -55.0]);
    }

    #[test]
    fn trimming_keeps_the_requested_share_of_the_outline() {
        let pts = outline(&rect());
        let full = perimeter(&pts);
        assert!((full - 600.0).abs() < 0.01, "200x100 rectangle: {full}");
        let (half, closed) = trim(&pts, (0.0, 0.5, 0.0));
        assert!(!closed);
        assert!((perimeter_open(&half) - 300.0).abs() < 0.5, "half the outline: {}", perimeter_open(&half));
        let (all, closed) = trim(&pts, (0.0, 1.0, 0.0));
        assert!(closed && all.len() == 4, "the whole range keeps the closed outline");
        let (none, _) = trim(&pts, (0.3, 0.3, 0.0));
        assert_eq!(none.len(), 4, "an empty range falls back to the whole outline");
    }

    fn perimeter_open(pts: &[[f32; 2]]) -> f32 {
        segment_lengths(pts, false).iter().sum()
    }

    #[test]
    fn dashing_leaves_gaps() {
        let pts = vec![[0.0, 0.0], [100.0, 0.0]];
        let d = dashes(&pts, false, (10.0, 10.0));
        assert!(d.len() >= 4, "ten on, ten off over a hundred: {d:?}");
        assert!((perimeter_open(&d[0]) - 10.0).abs() < 0.5);
    }

    #[test]
    fn a_stroke_covers_the_segment_and_a_round_cap_goes_past_its_end() {
        let pts = vec![[0.0, 0.0], [100.0, 0.0]];
        let butt = stroke(&pts, false, 10.0, 0, 1);
        let round = stroke(&pts, false, 10.0, 1, 1);
        assert!(round.len() > butt.len(), "a round cap adds a disc at each end");
        let far = |v: &Vec<Vec<[f32; 2]>>| v.iter().flatten().fold(f32::MIN, |m, p| m.max(p[0]));
        assert!((far(&butt) - 100.0).abs() < 0.01);
        assert!((far(&round) - 105.0).abs() < 0.01, "the round cap reaches half the width past the end");
    }
}
