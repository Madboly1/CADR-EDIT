//! Turns a parsed SVG ([`filmcraft_text::svg::SvgDoc`]) into editable path-shape layers.
//!
//! Automation only: nothing here reads a file, calls a service or shows UI. Each closed, single
//! outline becomes one shape layer (shape 3) whose curve edges are stored as curve handles.
//! Outlines the layer model cannot hold yet (open paths, several sub-paths in one shape) are
//! counted in [`SvgLayers::skipped`] instead of being drawn wrongly.

use filmcraft_geom::Vec2;
use filmcraft_project::graphic::new_shape_layer;
use filmcraft_project::{EffectInstance, Param, ParamValue};
use filmcraft_text::svg::{Seg, SvgDoc, SvgShape};

/// The layers built from a document, in paint order (first = bottom).
#[derive(Debug)]
pub struct SvgLayers {
    pub layers: Vec<EffectInstance>,
    /// Shapes left out because the layer model cannot hold them yet.
    pub skipped: usize,
}

type Pt = [f32; 2];

/// One closed outline: vertices and, when any edge is curved, two cubic controls per edge.
struct Outline {
    points: Vec<Pt>,
    handles: Vec<Pt>,
}

fn lerp(a: Pt, b: Pt, t: f32) -> Pt {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// The outline of a shape made of exactly one closed sub-path, else `None`.
fn outline(shape: &SvgShape) -> Option<Outline> {
    let mut it = shape.segs.iter();
    let Some(&Seg::Move(x0, y0)) = it.next() else { return None };
    let start = [x0, y0];
    let mut points = vec![start];
    // per edge: (control 1, control 2) for cubics, None for lines
    let mut edges: Vec<Option<(Pt, Pt)>> = Vec::new();
    let mut closed = false;
    for s in it {
        if closed {
            return None; // anything after Close is another sub-path
        }
        match *s {
            Seg::Move(..) => return None,
            Seg::Line(x, y) => {
                points.push([x, y]);
                edges.push(None);
            }
            Seg::Cubic(a, b, c, d, x, y) => {
                points.push([x, y]);
                edges.push(Some(([a, b], [c, d])));
            }
            Seg::Close => closed = true,
        }
    }
    // A path that ends on its start point is closed even without `Close`; one that neither
    // closes nor returns to the start is an open line.
    let returns = points.len() > 1 && points.last() == Some(&start);
    if !closed && !returns {
        return None;
    }
    if returns {
        points.pop();
    } else {
        edges.push(None); // the implied straight edge back to the start
    }
    if points.len() < 3 {
        return None;
    }
    let handles = if edges.iter().any(Option::is_some) {
        edges
            .iter()
            .enumerate()
            .flat_map(|(i, e)| {
                let (a, b) = (points[i], points[(i + 1) % points.len()]);
                let (c1, c2) = e.unwrap_or((lerp(a, b, 1.0 / 3.0), lerp(a, b, 2.0 / 3.0)));
                [c1, c2]
            })
            .collect()
    } else {
        Vec::new()
    };
    Some(Outline { points, handles })
}

fn set(e: &mut EffectInstance, id: &str, v: ParamValue) {
    e.params.insert(id.to_string(), Param::new(v));
}

fn colour(c: [u8; 4]) -> ParamValue {
    ParamValue::Color([c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, c[3] as f32 / 255.0])
}

/// Build one layer per supported shape, scaled to fit a `canvas` (width, height) in pixels and
/// centred in it, keeping the drawing's aspect ratio.
pub fn svg_to_layers(doc: &SvgDoc, canvas: (f32, f32)) -> SvgLayers {
    let mut out = SvgLayers { layers: Vec::new(), skipped: 0 };
    if !(doc.width > 0.0 && doc.height > 0.0 && canvas.0 > 0.0 && canvas.1 > 0.0) {
        out.skipped = doc.shapes.len();
        return out;
    }
    let scale = (canvas.0 / doc.width).min(canvas.1 / doc.height);
    let (ox, oy) = ((canvas.0 - doc.width * scale) / 2.0, (canvas.1 - doc.height * scale) / 2.0);
    for shape in &doc.shapes {
        let Some(o) = outline(shape) else {
            out.skipped += 1;
            continue;
        };
        // bounds of vertices and handles, in document units; the layer is centred on their middle
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in o.points.iter().chain(&o.handles) {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let rel = |p: &Pt| [(p[0] - cx) * scale, (p[1] - cy) * scale];
        let size = Vec2::new(((x1 - x0) * scale) as f64, ((y1 - y0) * scale) as f64);
        let pos = Vec2::new((ox + cx * scale) as f64, (oy + cy * scale) as f64);
        let mut e = new_shape_layer(3, pos, size, o.points.iter().map(rel).collect());
        if !o.handles.is_empty() {
            set(&mut e, "curve_handles", ParamValue::Curve(o.handles.iter().map(rel).collect()));
        }
        set(&mut e, "fill", ParamValue::Bool(shape.fill.is_some()));
        if let Some(f) = shape.fill {
            set(&mut e, "fill_color", colour(f));
        }
        set(&mut e, "stroke", ParamValue::Bool(shape.stroke.is_some() && shape.stroke_width > 0.0));
        if let Some(s) = shape.stroke {
            set(&mut e, "stroke_color", colour(s));
            set(&mut e, "stroke_width", ParamValue::Float((shape.stroke_width * scale) as f64));
        }
        out.layers.push(e);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use filmcraft_text::svg::parse;

    fn curve(e: &EffectInstance, k: &str) -> Vec<Pt> {
        e.params[k].value.as_curve().map(<[_]>::to_vec).unwrap_or_default()
    }

    #[test]
    fn rectangle_becomes_one_filled_path_layer_scaled_and_centred() {
        let doc = parse("<svg viewBox=\"0 0 100 50\"><rect x=\"10\" y=\"10\" width=\"20\" height=\"20\" fill=\"#ff0000\"/></svg>").unwrap();
        let r = svg_to_layers(&doc, (200.0, 100.0));
        assert_eq!((r.layers.len(), r.skipped), (1, 0));
        let e = &r.layers[0];
        // scale 2: the square is 40x40 and its centre (20,20) lands at (40,40)
        assert_eq!(e.params["position"].value.as_vec2().map(|v| (v.x, v.y)), Some((40.0, 40.0)));
        let pts = curve(e, "points");
        assert_eq!(pts.len(), 4);
        assert!(pts.iter().all(|p| p[0].abs() <= 20.0001 && p[1].abs() <= 20.0001));
        assert!(curve(e, "curve_handles").is_empty());
    }

    #[test]
    fn curved_closed_path_keeps_its_cubic_handles() {
        let doc = parse("<svg viewBox=\"0 0 100 100\"><path d=\"M10 50 C10 10 90 10 90 50 L50 90 Z\" fill=\"#00ff00\"/></svg>").unwrap();
        let r = svg_to_layers(&doc, (100.0, 100.0));
        assert_eq!((r.layers.len(), r.skipped), (1, 0));
        let e = &r.layers[0];
        assert_eq!(curve(e, "points").len(), 3);
        // two controls per edge, 3 edges
        assert_eq!(curve(e, "curve_handles").len(), 6);
    }

    #[test]
    fn open_paths_and_multi_subpath_shapes_are_counted_not_drawn() {
        let doc = parse("<svg viewBox=\"0 0 10 10\"><path d=\"M0 0 L10 10\" stroke=\"#000\" fill=\"none\"/><path d=\"M0 0 L5 0 L5 5 Z M6 6 L9 6 L9 9 Z\" fill=\"#000\"/></svg>").unwrap();
        let r = svg_to_layers(&doc, (10.0, 10.0));
        assert!(r.layers.is_empty());
        assert_eq!(r.skipped, 2);
    }
}
