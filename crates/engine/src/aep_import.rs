//! After Effects shape import (`file.importAep`): a `.aep` project's shape layers become editable
//! Kadr graphic clips.
//!
//! The reading is done by [`filmcraft_interchange::aep`], which is where the format knowledge and
//! its tests live. This module is the mapping: an AE shape layer becomes one graphic clip placed at
//! the layer's in point and as long as its in/out points, and every vector group inside it becomes
//! a shape layer.
//!
//! Mapping decisions, so they can be argued with:
//! - One graphic clip per AE shape layer. AE layers are independent; a Kadr clip holds a stack of
//!   layers, so one clip per layer keeps the timeline readable and each layer separately movable.
//! - A vector group becomes one shape layer. A group holding several shapes becomes one layer per
//!   shape, in file order (bottom first), because a Kadr shape layer holds one shape.
//! - A group with children becomes a Kadr group layer carrying that group's transform, and
//!   everything inside it is parented to that layer through the layer record's parent uid, so a
//!   nested group keeps its offset, scale and rotation instead of being flattened into its parent.
//! - AE positions are composition pixels with the origin at the comp centre and y pointing down,
//!   which is what a Kadr layer position expects, so they are used as they are.
//! - Paths: AE stores each vertex with an incoming and an outgoing tangent, so the edge from vertex
//!   i to i+1 gets `out_tangent[i]` and `in_tangent[i+1]` as its two cubic controls.
//! - Transforms compose by multiplying percentages (a group at 50% inside a layer at 50% is a
//!   quarter size), rotation adds, opacity multiplies.
//! - Colours arrive 0-255 and are stored 0-1; opacities arrive as percentages in both.
//! - Anything the reader reports as unsupported travels back in the command result, so the UI can
//!   list it instead of the user believing the file came across whole.

use serde_json::{Value, json};

use filmcraft_geom::Vec2;
use filmcraft_interchange::aep::{self, Group, Shape};
use filmcraft_project::graphic::{GROUP_SHAPE, SHAPE_OPTS, new_shape_layer};
use filmcraft_project::graphic_design::LayerExtra;
use filmcraft_project::{EffectInstance, Param, ParamValue};
use filmcraft_time::{FrameRate, Tick};

use crate::commands::{bad, str_p};
use crate::graphics::{graphic_source, place_video_clip};
use crate::{EngineError, Result, Session};

/// The command this module backs, as registered in [`crate::commands`].
pub const CMD: &str = "file.importAep";
/// Clips one import may create, so a runaway file cannot fill the timeline.
const MAX_CLIPS: usize = 500;

/// Read a project and place its shape layers on the active sequence.
pub fn import(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_p(p, "path").ok_or_else(|| bad(CMD, "need `path`"))?.to_string();
    let bytes = s.services.read_file(&path).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    let (project, report) = aep::read(&bytes).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    let frame = s.sequence_size();
    let mut fit = 1.0f64;
    let mut fits: Vec<Value> = Vec::new();
    let mut clips = 0usize;
    let mut layers = 0usize;
    // Every line the reader reported, with the code and subject an interface needs to say it in
    // another language. The English text stays alongside so anything that reads it keeps working.
    let mut skipped: Vec<(String, String, String)> = report.entries.iter().map(|e| (e.message.clone(), e.code.clone(), e.subject.clone())).collect();
    for comp in &project.comps {
        fit = fit_scale(comp, frame);
        fits.push(json!({"name": comp.name, "width": comp.width, "height": comp.height, "fit": fit}));
        for layer in &comp.layers {
            if clips >= MAX_CLIPS {
                skipped.push((format!("stopped after {MAX_CLIPS} layers"), "aep.layers.truncated".to_string(), MAX_CLIPS.to_string()));
                break;
            }
            let built = build_layers(layer, fit);
            if built.is_empty() {
                continue;
            }
            layers += built.len();
            let rate = s.sequence_rate();
            let start = rate.snap_nearest(Tick::from_seconds_f64(layer.in_point.max(0.0)));
            let seconds = (layer.out_point - layer.in_point).max(0.0);
            let mut placement = p.clone();
            if let Some(o) = placement.as_object_mut() {
                o.remove("path");
                o.insert("time".into(), json!(start.0));
            }
            let name = if layer.name.is_empty() { comp.name.clone() } else { layer.name.clone() };
            place_video_clip(s, CMD, &name, &placement, "Import After Effects Shapes", built, move |pr, (w, h, rate)| {
                let src = graphic_source(pr, w, h, rate);
                (src, duration_ticks(rate, seconds))
            })?;
            clips += 1;
        }
    }
    if clips == 0 {
        return Err(bad(CMD, "this project has no shape layers that can be imported"));
    }
    skipped.sort();
    skipped.dedup();
    let skipped_detail: Vec<Value> = skipped.iter().map(|(text, code, subject)| json!({"text": text, "code": code, "subject": subject})).collect();
    let skipped: Vec<String> = skipped.into_iter().map(|(text, ..)| text).collect();
    Ok(json!({"clips": clips, "layers": layers, "skipped": skipped, "skipped_detail": skipped_detail, "fit": fit, "fits": fits, "frame": [frame.0, frame.1]}))
}

fn duration_ticks(rate: FrameRate, seconds: f64) -> Tick {
    rate.snap_nearest(Tick::from_seconds_f64(seconds)).max(rate.frame_duration())
}

fn set(e: &mut EffectInstance, id: &str, v: ParamValue) {
    e.params.insert(id.to_string(), Param::new(v));
}

fn colour(c: [f32; 4]) -> ParamValue {
    ParamValue::Color([c[0] / 255.0, c[1] / 255.0, c[2] / 255.0, c[3] / 255.0])
}

fn shape_index(name: &str) -> u32 {
    SHAPE_OPTS.iter().position(|n| *n == name).unwrap_or(0) as u32
}

/// One uniform scale for a whole composition. After Effects draws in composition pixels; Kadr draws
/// the graphic into the sequence frame, so a composition smaller than the frame would arrive as a
/// stamp in the middle. The smaller of the two ratios fits the composition inside the frame without
/// distorting it, so a rectangle that fills the composition fills the frame.
fn fit_scale(comp: &aep::Comp, frame: (u32, u32)) -> f64 {
    let cw = comp.width.max(1) as f64;
    let ch = comp.height.max(1) as f64;
    let fw = frame.0.max(1) as f64;
    let fh = frame.1.max(1) as f64;
    (fw / cw).min(fh / ch)
}

/// Every shape layer an AE layer becomes, in paint order.
fn build_layers(layer: &aep::Layer, fit: f64) -> Vec<EffectInstance> {
    let mut out = Vec::new();
    let mut next_uid = 1u64;
    for group in &layer.groups {
        push_group(group, &layer.transform, &mut out, None, &mut next_uid, fit);
    }
    out
}

/// One vector group. A group with children becomes a Kadr group layer carrying the group's
/// transform, and everything inside it is parented to that layer, so a nested group keeps its
/// offset, scale and rotation instead of being flattened into its parent.
fn push_group(group: &Group, layer_transform: &aep::Transform, out: &mut Vec<EffectInstance>, parent: Option<u64>, next_uid: &mut u64, fit: f64) {
    let mut child_parent = parent;
    if !group.children.is_empty() {
        let mut g = new_shape_layer(GROUP_SHAPE, Vec2::new(0.0, 0.0), Vec2::new(0.0, 0.0), Vec::new());
        set(&mut g, "name", ParamValue::Text(if group.name.is_empty() { "Group".into() } else { group.name.clone() }));
        apply_transform(&mut g, &group.transform, layer_transform, fit);
        let uid = *next_uid;
        *next_uid += 1;
        g.layer = Some(Box::new(LayerExtra { uid, parent, ..LayerExtra::default() }));
        out.push(g);
        child_parent = Some(uid);
    }
    for shape in &group.shapes {
        let mut e = layer_for(shape, group, layer_transform, fit);
        set(&mut e, "name", ParamValue::Text(if group.name.is_empty() { "Shape".into() } else { group.name.clone() }));
        if let Some(p) = child_parent {
            e.layer = Some(Box::new(LayerExtra { uid: *next_uid, parent: Some(p), ..LayerExtra::default() }));
            *next_uid += 1;
        }
        out.push(e);
    }
    for child in &group.children {
        push_group(child, layer_transform, out, child_parent, next_uid, fit);
    }
}

/// The group transform on a layer: percentages compose by multiplying, rotation adds, opacity
/// multiplies.
fn apply_transform(e: &mut EffectInstance, group: &aep::Transform, layer: &aep::Transform, fit: f64) {
    set(e, "anchor", ParamValue::Vec2(Vec2::new(group.anchor[0] as f64 * fit, group.anchor[1] as f64 * fit)));
    let pos = Vec2::new((layer.position[0] + group.position[0]) as f64 * fit, (layer.position[1] + group.position[1]) as f64 * fit);
    set(e, "position", ParamValue::Vec2(pos));
    let sx = layer.scale[0] as f64 * group.scale[0] as f64 / 100.0;
    let sy = layer.scale[1] as f64 * group.scale[1] as f64 / 100.0;
    set(e, "scale", ParamValue::Float(sx.max(sy)));
    set(e, "rotation", ParamValue::Float((group.rotation + layer.rotation) as f64));
    set(e, "opacity", ParamValue::Float(layer.opacity as f64 * group.opacity as f64 / 100.0));
}

fn layer_for(shape: &Shape, group: &Group, layer_transform: &aep::Transform, fit: f64) -> EffectInstance {
    let (index, size, position, points) = match shape {
        Shape::Rect { size, position, .. } => (shape_index("Rectangle"), *size, *position, Vec::new()),
        Shape::Ellipse { size, position } => (shape_index("Ellipse"), *size, *position, Vec::new()),
        Shape::Star { position, .. } => (shape_index("Star"), [0.0, 0.0], *position, Vec::new()),
        Shape::Path { vertices, .. } => {
            let pts: Vec<[f32; 2]> = vertices.iter().map(|v| v.point).collect();
            (shape_index("Path"), [0.0, 0.0], [0.0, 0.0], pts)
        }
    };
    let pos = Vec2::new(
        (layer_transform.position[0] + group.transform.position[0] + position[0]) as f64 * fit,
        (layer_transform.position[1] + group.transform.position[1] + position[1]) as f64 * fit,
    );
    let mut e = new_shape_layer(index, pos, Vec2::new(size[0] as f64 * fit, size[1] as f64 * fit), points);
    set(&mut e, "shape_pos", ParamValue::Vec2(Vec2::new(position[0] as f64 * fit, position[1] as f64 * fit)));
    apply_transform(&mut e, &group.transform, layer_transform, fit);
    match shape {
        Shape::Rect { roundness, .. } => set(&mut e, "corner_radius", ParamValue::Float(*roundness as f64)),
        Shape::Star { points, inner, outer, rotation, .. } => {
            set(&mut e, "star_points", ParamValue::Float((*points).clamp(3, 64) as f64));
            set(&mut e, "star_inner", ParamValue::Float(*inner as f64 * fit));
            set(&mut e, "star_outer", ParamValue::Float(*outer as f64 * fit));
            set(&mut e, "star_rotation", ParamValue::Float(*rotation as f64));
        }
        Shape::Path { vertices, .. } => {
            let mut handles: Vec<[f32; 2]> = Vec::new();
            let n = vertices.len();
            for i in 0..n {
                let o = vertices[i].out_tangent;
                let it = vertices[(i + 1) % n].in_tangent;
                handles.push([o[0] * fit as f32, o[1] * fit as f32]);
                handles.push([it[0] * fit as f32, it[1] * fit as f32]);
            }
            set(&mut e, "curve_handles", ParamValue::Curve(handles));
        }
        Shape::Ellipse { .. } => {}
    }
    set(&mut e, "fill", ParamValue::Bool(group.fill.is_some()));
    if let Some(f) = group.fill {
        set(&mut e, "fill_color", colour(f.color));
        set(&mut e, "fill_opacity", ParamValue::Float(f.opacity as f64));
    }
    if let Some(st) = group.stroke {
        set(&mut e, "stroke", ParamValue::Bool(st.width > 0.0));
        set(&mut e, "stroke_color", colour(st.color));
        set(&mut e, "stroke_width", ParamValue::Float(st.width as f64 * fit));
        set(&mut e, "stroke_cap", ParamValue::Choice(st.cap as u32));
        set(&mut e, "stroke_join", ParamValue::Choice(st.join as u32));
        if let Some((len, gap)) = st.dash {
            set(&mut e, "dash_len", ParamValue::Float(len as f64 * fit));
            set(&mut e, "dash_gap", ParamValue::Float(gap as f64 * fit));
        }
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;
    use filmcraft_interchange::aep::{Fill, Group, Layer, Shape, Transform, Vertex};

    fn transform(position: [f32; 2]) -> Transform {
        Transform { position, ..Transform::default() }
    }

    fn layer_with(groups: Vec<Group>) -> Layer {
        Layer { name: "Layer".into(), transform: transform([960.0, 540.0]), groups, ..Layer::default() }
    }

    fn rect(size: [f32; 2]) -> Group {
        Group {
            name: "Box".into(),
            transform: Transform::default(),
            shapes: vec![Shape::Rect { size, roundness: 8.0, position: [0.0, 0.0] }],
            fill: Some(Fill { color: [255.0, 0.0, 0.0, 255.0], opacity: 100.0 }),
            stroke: None,
            children: Vec::new(),
        }
    }

    #[test]
    fn a_rectangle_becomes_a_shape_layer_at_the_layer_position() {
        let layers = build_layers(&layer_with(vec![rect([200.0, 100.0])]), 1.0);
        assert_eq!(layers.len(), 1);
        let e = &layers[0];
        assert_eq!(e.params["shape"].value, ParamValue::Choice(shape_index("Rectangle")));
        assert_eq!(e.params["size"].value, ParamValue::Vec2(Vec2::new(200.0, 100.0)));
        assert_eq!(e.params["position"].value, ParamValue::Vec2(Vec2::new(960.0, 540.0)));
        assert_eq!(e.params["corner_radius"].value, ParamValue::Float(8.0));
        assert_eq!(e.params["fill"].value, ParamValue::Bool(true));
        assert_eq!(e.params["fill_color"].value, ParamValue::Color([1.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn a_nested_group_keeps_its_transform_through_a_parent_layer() {
        let child = Group {
            name: "Inner".into(),
            transform: transform([50.0, 0.0]),
            shapes: vec![Shape::Ellipse { size: [10.0, 10.0], position: [0.0, 0.0] }],
            fill: None,
            stroke: None,
            children: Vec::new(),
        };
        let mut outer = rect([100.0, 100.0]);
        outer.children.push(child);
        let layers = build_layers(&layer_with(vec![outer]), 1.0);
        // the group layer, its own shape, then the child's shape
        assert_eq!(layers.len(), 3);
        let group = &layers[0];
        assert_eq!(group.params["shape"].value, ParamValue::Choice(GROUP_SHAPE));
        let group_uid = group.layer.as_ref().expect("the group has a layer record").uid;
        assert_eq!(group.layer.as_ref().expect("group record").parent, None);
        let child_layer = &layers[2];
        let extra = child_layer.layer.as_ref().expect("the child has a layer record");
        assert_eq!(extra.parent, Some(group_uid), "the child follows the group layer");
        // the child's own offset is carried on the child, not folded into the parent
        assert_eq!(child_layer.params["position"].value, ParamValue::Vec2(Vec2::new(1010.0, 540.0)));
    }

    #[test]
    fn a_path_keeps_its_tangents_as_curve_handles() {
        let vertex = |x: f32, y: f32| Vertex { point: [x, y], out_tangent: [x + 1.0, y], in_tangent: [x - 1.0, y] };
        let path = Group {
            name: "Path".into(),
            transform: Transform::default(),
            shapes: vec![Shape::Path { closed: true, vertices: vec![vertex(0.0, 0.0), vertex(10.0, 0.0)] }],
            fill: None,
            stroke: None,
            children: Vec::new(),
        };
        let layers = build_layers(&layer_with(vec![path]), 1.0);
        assert_eq!(layers[0].params["shape"].value, ParamValue::Choice(shape_index("Path")));
        assert_eq!(layers[0].params["points"].value, ParamValue::Curve(vec![[0.0, 0.0], [10.0, 0.0]]));
        // edge 0 -> 1 is out_tangent[0] then in_tangent[1]; the closing edge is out_tangent[1] then
        // in_tangent[0].
        assert_eq!(layers[0].params["curve_handles"].value, ParamValue::Curve(vec![[1.0, 0.0], [9.0, 0.0], [11.0, 0.0], [-1.0, 0.0]]));
    }
}

// The After Effects import ends here.
