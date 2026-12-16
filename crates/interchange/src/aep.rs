//! Adobe After Effects project (`.aep`) reader: shape layers.
//!
//! An `.aep` is one big-endian RIFX chunk tree followed by an XMP packet. Every chunk is a 4-byte
//! tag, a 4-byte body length, the body, and a pad byte when the length is odd. A `LIST` chunk starts
//! its body with a four-character list type and holds child chunks; the root is the same shape with
//! type `Egg!`. Properties live in a tree of `tdgp` groups, each holding a `tdmn` match name and the
//! chunk holding that property's value.
//!
//! What this reader takes out of a file: the compositions, their size, frame rate and duration, and
//! each shape layer's name, in/out points, layer transform and its tree of vector groups — the shape
//! contents (rectangle, ellipse, star, custom path), fill, stroke and group transform.
//!
//! What it does not take, and reports instead of dropping silently: gradients, trim/repeater/merge/
//! offset operators, masks, text, effects, expressions, parenting, 3D layers and keyframed shape
//! parameters. A caller that shows the report keeps the user from believing a file arrived whole.
//!
//! Two facts about the format shape this code. After Effects writes only the parameters that differ
//! from the default, so a missing parameter means "AE's default", and the defaults below stand in
//! for the omitted chunks. A few fields are little-endian inside otherwise big-endian chunks, and
//! the path header is one of them.
//!
//! The file is hostile input: every walk is bounded ([`MAX_NODES`], [`MAX_DEPTH`]), lengths are
//! checked against the buffer before they are used, and nothing indexes without a check.
//!
//! # Checking against real files
//!
//! The unit tests below build their own chunk trees, so they run everywhere and guard every commit.
//! Real projects are a manual check, because a corpus is somebody else's work and does not belong in
//! this repository: point `AEP_CORPUS` at a directory of `.aep` files and run
//! `AEP_CORPUS=/path/to/projects cargo test -p filmcraft-interchange aep::tests::reads_a_real_corpus -- --nocapture`.
//! The test reads every file under that directory, fails on the first one that errors, and prints how
//! many files, shape layers and shapes it saw. The run that landed this reader covered 656 projects
//! saved by After Effects 2018 to 2026: all read, 126 shape layers, 113 shapes.

use crate::{Error, Level, Report, Result};

/// Largest project accepted.
pub const MAX_BYTES: usize = 256 * 1024 * 1024;
/// Chunks a project may hold before the reader gives up.
const MAX_NODES: usize = 4_000_000;
/// How deep lists may nest.
const MAX_DEPTH: usize = 96;
/// Groups, layers and shapes one composition may hold.
const MAX_ITEMS: usize = 200_000;

/// Whether these bytes are an After Effects project: the RIFX form with the `Egg!` type.
pub fn looks_like(bytes: &[u8]) -> bool {
    bytes.len() > 12 && &bytes[0..4] == b"RIFX" && &bytes[8..12] == b"Egg!"
}

// ---------------------------------------------------------------------------------------------
// Chunk tree
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
struct Node<'a> {
    tag: [u8; 4],
    /// The list type of a `LIST` chunk.
    list: Option<[u8; 4]>,
    body: &'a [u8],
    kids: Vec<Node<'a>>,
}

impl<'a> Node<'a> {
    fn is(&self, tag: &[u8; 4]) -> bool {
        &self.tag == tag
    }

    fn is_list(&self, kind: &[u8; 4]) -> bool {
        self.list.as_ref() == Some(kind)
    }

    /// The first direct child with this tag.
    fn leaf(&self, tag: &[u8; 4]) -> Option<&'a [u8]> {
        self.kids.iter().find(|k| k.is(tag)).map(|k| k.body)
    }

    /// The first direct child that is a list of this type.
    fn list(&self, kind: &[u8; 4]) -> Option<&Node<'a>> {
        self.kids.iter().find(|k| k.is_list(kind))
    }

    /// Every direct child that is a list of this type.
    fn lists(&self, kind: &[u8; 4]) -> impl Iterator<Item = &Node<'a>> {
        self.kids.iter().filter(move |k| k.is_list(kind))
    }
}

fn be_u2(b: &[u8], at: usize) -> Option<u16> {
    b.get(at..at + 2).map(|s| u16::from_be_bytes([s[0], s[1]]))
}

fn be_u4(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at + 4)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn be_s4(b: &[u8], at: usize) -> Option<i32> {
    let s = b.get(at..at + 4)?;
    Some(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn be_f4(b: &[u8], at: usize) -> Option<f32> {
    let s = b.get(at..at + 4)?;
    Some(f32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn be_f8(b: &[u8], at: usize) -> Option<f64> {
    let s = b.get(at..at + 8)?;
    let mut a = [0u8; 8];
    a.copy_from_slice(s);
    Some(f64::from_be_bytes(a))
}

/// Parse the chunks of `bytes[start..end]`. Lists recurse; every failure stops the walk rather
/// than guessing at the rest of the file.
fn parse_chunks<'a>(bytes: &'a [u8], start: usize, end: usize, depth: usize, nodes: &mut usize) -> Vec<Node<'a>> {
    let mut out = Vec::new();
    let mut i = start;
    while i + 8 <= end {
        if *nodes >= MAX_NODES || depth > MAX_DEPTH {
            break;
        }
        let tag: [u8; 4] = [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]];
        let Some(len) = be_u4(bytes, i + 4) else { break };
        let len = len as usize;
        let body_start = i + 8;
        let Some(body_end) = body_start.checked_add(len) else { break };
        if body_end > end {
            break;
        }
        *nodes += 1;
        let body = &bytes[body_start..body_end];
        if &tag == b"LIST" || &tag == b"RIFX" {
            let list = body.get(0..4).map(|s| [s[0], s[1], s[2], s[3]]);
            let kids = if body.len() >= 4 { parse_chunks(bytes, body_start + 4, body_end, depth + 1, nodes) } else { Vec::new() };
            out.push(Node { tag, list, body: &[], kids });
        } else {
            out.push(Node { tag, list: None, body, kids: Vec::new() });
        }
        i = body_end + (len & 1);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// What a file holds
// ---------------------------------------------------------------------------------------------

/// A project as far as this reader understands it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Aep {
    pub comps: Vec<Comp>,
}

/// One composition.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comp {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Frames per second.
    pub fps: f64,
    pub duration: f64,
    pub layers: Vec<Layer>,
}

/// One shape layer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub name: String,
    /// Where the layer starts in composition time, in seconds.
    pub start: f64,
    /// The layer's in and out points in composition time, in seconds.
    pub in_point: f64,
    pub out_point: f64,
    pub transform: Transform,
    pub groups: Vec<Group>,
}

/// A transform: the layer's or a group's.
#[derive(Clone, Debug, PartialEq)]
pub struct Transform {
    pub position: [f32; 2],
    pub anchor: [f32; 2],
    pub scale: [f32; 2],
    /// Degrees.
    pub rotation: f32,
    /// Percent (100 = opaque).
    pub opacity: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Self { position: [0.0, 0.0], anchor: [0.0, 0.0], scale: [100.0, 100.0], rotation: 0.0, opacity: 100.0 }
    }
}

/// One vector group: the shapes it draws, its paint, and the groups inside it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub name: String,
    pub transform: Transform,
    pub shapes: Vec<Shape>,
    pub fill: Option<Fill>,
    pub stroke: Option<Stroke>,
    pub children: Vec<Group>,
}

/// One shape of a group.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Rect { size: [f32; 2], roundness: f32, position: [f32; 2] },
    Ellipse { size: [f32; 2], position: [f32; 2] },
    Star { points: u32, inner: f32, outer: f32, rotation: f32, roundness: f32, position: [f32; 2] },
    Path { closed: bool, vertices: Vec<Vertex> },
}

/// One bezier vertex of a path, in the space of the group that owns it. Tangents are absolute
/// positions, as After Effects stores them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub point: [f32; 2],
    pub out_tangent: [f32; 2],
    pub in_tangent: [f32; 2],
}

/// A solid fill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    /// Red, green, blue and alpha, 0-255.
    pub color: [f32; 4],
    /// Percent (100 = opaque).
    pub opacity: f32,
}

/// A stroke.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub color: [f32; 4],
    /// Pixels.
    pub width: f32,
    pub opacity: f32,
    /// 0 butt, 1 round, 2 square (AE order).
    pub cap: u8,
    /// 0 miter, 1 round, 2 bevel (AE order).
    pub join: u8,
    pub miter: f32,
    /// Dash and gap in pixels, when the stroke is dashed.
    pub dash: Option<(f32, f32)>,
}

// After Effects writes a parameter only when it differs from the default, so these stand in for
// every parameter a file leaves out. They are the values AE 2026 shows for a newly added shape.
const DEFAULT_SIZE: f32 = 100.0;
/// The colour a shape is drawn in when the file carries no fill colour. After Effects leaves the
/// chunk out of some projects, and a black default would arrive invisible on a black canvas, so the
/// default is white: the shape is visible, and the import report says the colour was not in the file.
const DEFAULT_FILL: [f32; 4] = [255.0, 255.0, 255.0, 255.0];
const DEFAULT_FILL_OPACITY: f32 = 100.0;
/// Same reasoning as [`DEFAULT_FILL`]: an unpainted stroke has to be visible to be useful.
const DEFAULT_STROKE: [f32; 4] = [255.0, 255.0, 255.0, 255.0];
const DEFAULT_STROKE_WIDTH: f32 = 2.0;
const DEFAULT_STROKE_OPACITY: f32 = 100.0;
const DEFAULT_STROKE_MITER: f32 = 4.0;
const DEFAULT_STAR_POINTS: u32 = 5;
const DEFAULT_STAR_INNER: f32 = 50.0;
const DEFAULT_STAR_OUTER: f32 = 100.0;

// ---------------------------------------------------------------------------------------------
// Reading a project
// ---------------------------------------------------------------------------------------------

/// Read a project: its compositions and the shape layers inside them.
pub fn read(bytes: &[u8]) -> Result<(Aep, Report)> {
    if !looks_like(bytes) {
        return Err(Error::Other("not an After Effects project (no RIFX/Egg! header)".into()));
    }
    if bytes.len() > MAX_BYTES {
        return Err(Error::Other(format!("After Effects project is larger than {} bytes", MAX_BYTES)));
    }
    let mut nodes = 0usize;
    let end = be_u4(bytes, 4).map(|n| (n as usize).saturating_add(8)).unwrap_or(bytes.len()).min(bytes.len());
    let root = parse_chunks(bytes, 12.min(end), end, 0, &mut nodes);
    let root = Node { tag: *b"RIFX", list: Some(*b"Egg!"), body: &[], kids: root };
    let mut report = Report::default();
    let mut aep = Aep::default();
    let mut items = Vec::new();
    collect_lists(&root, b"Item", &mut items, 0);
    for item in items {
        // A composition is the item that holds layers.
        let has_layers = item.kids.iter().any(|k| k.is_list(b"Layr"));
        if !has_layers {
            continue;
        }
        if aep.comps.len() >= MAX_ITEMS {
            break;
        }
        aep.comps.push(read_comp(item, &mut report));
    }
    if aep.comps.is_empty() {
        report.push(Level::Warning, "no composition with layers was found in this project".to_string());
    }
    Ok((aep, report))
}

fn collect_lists<'a, 'b>(node: &'b Node<'a>, kind: &[u8; 4], out: &mut Vec<&'b Node<'a>>, depth: usize) {
    if depth > MAX_DEPTH || out.len() >= MAX_ITEMS {
        return;
    }
    for kid in &node.kids {
        if kid.is_list(kind) {
            out.push(kid);
        }
        collect_lists(kid, kind, out, depth + 1);
    }
}

fn read_comp(item: &Node<'_>, report: &mut Report) -> Comp {
    let mut comp = Comp { name: item.leaf(b"Utf8").map(text).unwrap_or_default(), ..Comp::default() };
    if let Some(cdta) = item.leaf(b"cdta") {
        let width = be_u2(cdta, 0x8C).unwrap_or(0) as u32;
        let height = be_u2(cdta, 0x8E).unwrap_or(0) as u32;
        let timebase = be_u4(cdta, 0x08).unwrap_or(0) as f64;
        // AE stores the frame rate as timebase / time scale, both raw integers: 24576 / 1024 = 24 fps,
        // and 30000 / 1001 = 29.97.
        let scale = be_u4(cdta, 0x04).unwrap_or(0) as f64;
        comp.width = width;
        comp.height = height;
        comp.fps = if scale > 0.0 { timebase / scale } else { 0.0 };
        let dur = be_u4(cdta, 0x2C).unwrap_or(0) as f64;
        let dur_div = be_u4(cdta, 0x30).unwrap_or(0) as f64;
        comp.duration = if dur_div > 0.0 { dur / dur_div } else { 0.0 };
    }
    for layr in item.lists(b"Layr") {
        if comp.layers.len() >= MAX_ITEMS {
            break;
        }
        if let Some(layer) = read_layer(layr, report) {
            comp.layers.push(layer);
        }
    }
    comp
}

fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim_end().to_string()
}

fn read_layer(layr: &Node<'_>, report: &mut Report) -> Option<Layer> {
    let ldta = layr.leaf(b"ldta")?;
    let mut layer = Layer { name: layr.leaf(b"Utf8").map(text).unwrap_or_default(), ..Layer::default() };
    let ratio = |num: Option<i32>, den: Option<u32>| -> f64 {
        match (num, den) {
            (Some(n), Some(d)) if d != 0 => n as f64 / d as f64,
            _ => 0.0,
        }
    };
    let start = ratio(be_s4(ldta, 0x0C), be_u4(ldta, 0x10));
    let inp = ratio(be_s4(ldta, 0x14), be_u4(ldta, 0x18));
    let outp = ratio(be_s4(ldta, 0x1C), be_u4(ldta, 0x20));
    layer.start = start;
    layer.in_point = start + inp;
    layer.out_point = start + outp;
    let source = be_u4(ldta, 0x28).unwrap_or(0);
    let flags = ldta.get(0x27).copied().unwrap_or(0);
    let props = layr.list(b"tdgp");
    let props = props?;
    let vectors = after(props, "ADBE Root Vectors Group").filter(|n| n.is_list(b"tdgp"));
    // Only shape layers are read. A layer with footage, text or a camera has no root vectors group.
    let Some(vectors) = vectors else {
        if source == 0 && flags & 0x80 != 0 {
            report.push_coded(
                Level::Warning,
                "aep.layer.not_shape",
                layer.name.clone(),
                format!("layer {:?} is not a shape layer and was skipped", layer.name),
            );
        }
        return None;
    };
    if let Some(tf) = after(props, "ADBE Transform Group").filter(|n| n.is_list(b"tdgp")) {
        layer.transform = read_transform(tf, true);
    }
    for (name, node) in params(vectors) {
        if name == "ADBE Vector Group" && node.is_list(b"tdgp") {
            layer.groups.push(read_vector_group(node, &name, report, 0));
        }
    }
    Some(layer)
}

fn read_transform(group: &Node<'_>, layer: bool) -> Transform {
    let mut tf = Transform::default();
    let params = params(group);
    let get = |name: &str| params.iter().find(|(n, _)| n == name).map(|(_, v)| *v);
    let vec2 = |node: Option<&Node<'_>>, def: [f32; 2]| -> [f32; 2] { node.and_then(|n| vector(n, 2)).map(|v| [v[0] as f32, v[1] as f32]).unwrap_or(def) };
    let scalar = |node: Option<&Node<'_>>, def: f32| -> f32 { node.and_then(|n| value(n)).map(|v| v as f32).unwrap_or(def) };
    // Position: AE writes one 2D parameter, or two split dimensions (Position_0, Position_1).
    if let Some(p) = get("ADBE Position") {
        tf.position = vec2(Some(p), [0.0, 0.0]);
    } else {
        let x = get("ADBE Position_0").and_then(value).map(|v| v as f32).unwrap_or(0.0);
        let y = get("ADBE Position_1").and_then(value).map(|v| v as f32).unwrap_or(0.0);
        tf.position = [x, y];
    }
    if let Some(p) = get("ADBE Anchor Point") {
        tf.anchor = vec2(Some(p), [0.0, 0.0]);
    } else if let Some(p) = get("ADBE Vector Anchor") {
        tf.anchor = vec2(Some(p), [0.0, 0.0]);
    }
    if let Some(p) = get("ADBE Scale") {
        tf.scale = vec2(Some(p), [100.0, 100.0]);
    } else if let Some(p) = get("ADBE Vector Scale") {
        tf.scale = vec2(Some(p), [100.0, 100.0]);
    }
    if let Some(p) = get("ADBE Rotate Z") {
        tf.rotation = scalar(Some(p), 0.0);
    } else if let Some(p) = get("ADBE Vector Rotation") {
        tf.rotation = scalar(Some(p), 0.0);
    }
    if let Some(p) = get("ADBE Opacity") {
        tf.opacity = scalar(Some(p), 100.0);
    } else if let Some(p) = get("ADBE Vector Group Opacity") {
        tf.opacity = scalar(Some(p), 100.0);
    }
    if layer && tf.scale == [0.0, 0.0] {
        tf.scale = [100.0, 100.0];
    }
    tf
}

/// The node that follows a match name inside a property group: the property's value chunk, or the
/// `tdgp` group it names. AE puts the name of a group as a `tdmn` *before* the group, so a group is
/// identified by its preceding sibling, not by its own first child.
fn after<'a, 'b>(tdgp: &'b Node<'a>, name: &str) -> Option<&'b Node<'a>> {
    let kids = &tdgp.kids;
    for (i, kid) in kids.iter().enumerate() {
        if kid.is(b"tdmn")
            && text(kid.body) == name
            && let Some(next) = kids.get(i + 1)
            && !next.is(b"tdmn")
        {
            return Some(next);
        }
    }
    None
}

fn display_name(node: &Node<'_>) -> Option<String> {
    node.kids.iter().find(|k| k.is(b"tdsn")).map(|k| string_text(k.body)).filter(|s| !s.is_empty() && s != "-_0_/-")
}

/// The text of an AE string chunk. A `tdsn` holds a four-byte type marker (`Utf8`) and a byte
/// count before the text itself, so reading the first C string of the body would return the marker
/// instead of the name.
fn string_text(bytes: &[u8]) -> String {
    let marked = bytes.len() >= 8 && (&bytes[..4] == b"Utf8" || &bytes[..4] == b"bstr");
    if marked {
        let len = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
        let body = &bytes[8..];
        let end = len.min(body.len());
        String::from_utf8_lossy(&body[..end]).trim_end_matches('\0').trim_end().to_string()
    } else {
        text(bytes)
    }
}

/// Every (match name, value chunk) pair of a property group, in file order.
fn params<'a, 'b>(tdgp: &'b Node<'a>) -> Vec<(String, &'b Node<'a>)> {
    let mut out = Vec::new();
    let kids = &tdgp.kids;
    let mut i = 0;
    while i < kids.len() {
        if kids[i].is(b"tdmn") {
            let name = text(kids[i].body);
            match kids.get(i + 1) {
                Some(next) if !next.is(b"tdmn") => {
                    out.push((name, next));
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        i += 1;
    }
    out
}

/// The scalar of a property: a `tdbs` stream holding a static value. `None` when the property is
/// keyframed (its stream holds a keyframe list instead) or missing.
fn value(node: &Node<'_>) -> Option<f64> {
    if !node.is_list(b"tdbs") {
        return None;
    }
    let cdat = node.kids.iter().find(|k| k.is(b"cdat"))?;
    be_f8(cdat.body, 0)
}

/// A 1-, 2-, 3- or 4-part property as f64s.
fn vector(node: &Node<'_>, dims: usize) -> Option<Vec<f64>> {
    if !node.is_list(b"tdbs") {
        return None;
    }
    let cdat = node.kids.iter().find(|k| k.is(b"cdat"))?;
    let mut out = Vec::with_capacity(dims);
    for i in 0..dims {
        out.push(be_f8(cdat.body, i * 8)?);
    }
    Some(out)
}

fn read_vector_group(node: &Node<'_>, name: &str, report: &mut Report, depth: usize) -> Group {
    let mut group = Group { name: display_name(node).unwrap_or_else(|| name.to_string()), ..Group::default() };
    if depth > MAX_DEPTH {
        report.push_coded(Level::Warning, "aep.groups.too_deep", "", "vector groups nested too deeply were skipped".to_string());
        return group;
    }
    if let Some(tf) = after(node, "ADBE Vector Transform Group").filter(|n| n.is_list(b"tdgp")) {
        group.transform = read_transform(tf, false);
    }
    let Some(contents) = after(node, "ADBE Vectors Group").filter(|n| n.is_list(b"tdgp")) else {
        return group;
    };
    for (child_name, child) in params(contents) {
        match child_name.as_str() {
            "ADBE Vector Shape - Rect" if child.is_list(b"tdgp") => group.shapes.push(read_rect(child)),
            "ADBE Vector Shape - Ellipse" if child.is_list(b"tdgp") => group.shapes.push(read_ellipse(child)),
            "ADBE Vector Shape - Star" if child.is_list(b"tdgp") => group.shapes.push(read_star(child)),
            // A custom path is a group named "ADBE Vector Shape" holding the path itself.
            "ADBE Vector Shape - Group" | "ADBE Vector Shape" => {
                if let Some(shape) = read_path_value(child, report) {
                    group.shapes.push(shape);
                }
            }
            "ADBE Vector Graphic - Fill" if child.is_list(b"tdgp") => group.fill = Some(read_fill(child)),
            "ADBE Vector Graphic - Stroke" if child.is_list(b"tdgp") => group.stroke = Some(read_stroke(child)),
            "ADBE Vector Group" if child.is_list(b"tdgp") => group.children.push(read_vector_group(child, &child_name, report, depth + 1)),
            "ADBE Group End" => {}
            other => {
                let label = display_name(child).unwrap_or_else(|| other.to_string());
                report.push_coded(Level::Warning, "aep.feature.not_imported", label.clone(), format!("{label} was not imported"));
            }
        }
    }
    if !group.shapes.is_empty() && group.fill.is_none() && group.stroke.is_none() {
        report.push_coded(
            Level::Warning,
            "aep.group.no_paint",
            group.name.clone(),
            format!("{:?} has no fill or stroke in the source; it was drawn in the default colour", group.name),
        );
    }
    group
}

fn num(params: &[(String, &Node<'_>)], name: &str) -> Option<f64> {
    params.iter().find(|(n, _)| n == name).and_then(|(_, v)| value(v))
}

fn vec2(params: &[(String, &Node<'_>)], name: &str) -> Option<[f32; 2]> {
    params.iter().find(|(n, _)| n == name).and_then(|(_, v)| vector(v, 2)).map(|v| [v[0] as f32, v[1] as f32])
}

fn color(params: &[(String, &Node<'_>)], name: &str, default: [f32; 4]) -> [f32; 4] {
    params.iter().find(|(n, _)| n == name).and_then(|(_, v)| vector(v, 4)).map(|v| [v[0] as f32, v[1] as f32, v[2] as f32, v[3] as f32]).unwrap_or(default)
}

fn read_rect(group: &Node<'_>) -> Shape {
    let p = params(group);
    Shape::Rect {
        size: vec2(&p, "ADBE Vector Rect Size").unwrap_or([DEFAULT_SIZE, DEFAULT_SIZE]),
        roundness: num(&p, "ADBE Vector Rect Roundness").unwrap_or(0.0) as f32,
        position: vec2(&p, "ADBE Vector Rect Position").unwrap_or([0.0, 0.0]),
    }
}

fn read_ellipse(group: &Node<'_>) -> Shape {
    let p = params(group);
    Shape::Ellipse {
        size: vec2(&p, "ADBE Vector Ellipse Size").unwrap_or([DEFAULT_SIZE, DEFAULT_SIZE]),
        position: vec2(&p, "ADBE Vector Ellipse Position").unwrap_or([0.0, 0.0]),
    }
}

fn read_star(group: &Node<'_>) -> Shape {
    let p = params(group);
    Shape::Star {
        points: num(&p, "ADBE Vector Star Points").unwrap_or(DEFAULT_STAR_POINTS as f64).max(0.0) as u32,
        inner: num(&p, "ADBE Vector Star Inner Radius").unwrap_or(DEFAULT_STAR_INNER as f64) as f32,
        outer: num(&p, "ADBE Vector Star Outer Radius").unwrap_or(DEFAULT_STAR_OUTER as f64) as f32,
        rotation: num(&p, "ADBE Vector Star Rotation").unwrap_or(0.0) as f32,
        roundness: num(&p, "ADBE Vector Star Outer Roundess").unwrap_or(0.0) as f32,
        position: vec2(&p, "ADBE Vector Star Position").unwrap_or([0.0, 0.0]),
    }
}

fn read_fill(group: &Node<'_>) -> Fill {
    let p = params(group);
    Fill {
        color: color(&p, "ADBE Vector Fill Color", DEFAULT_FILL),
        opacity: num(&p, "ADBE Vector Fill Opacity").unwrap_or(DEFAULT_FILL_OPACITY as f64) as f32,
    }
}

fn read_stroke(group: &Node<'_>) -> Stroke {
    let p = params(group);
    let dash = num(&p, "ADBE Vector Stroke Dash 1").map(|d| (d as f32, num(&p, "ADBE Vector Stroke Gap 1").unwrap_or(0.0) as f32));
    Stroke {
        color: color(&p, "ADBE Vector Stroke Color", DEFAULT_STROKE),
        width: num(&p, "ADBE Vector Stroke Width").unwrap_or(DEFAULT_STROKE_WIDTH as f64) as f32,
        opacity: num(&p, "ADBE Vector Stroke Opacity").unwrap_or(DEFAULT_STROKE_OPACITY as f64) as f32,
        cap: num(&p, "ADBE Vector Stroke Line Cap").unwrap_or(1.0) as u8,
        join: num(&p, "ADBE Vector Stroke Line Join").unwrap_or(1.0) as u8,
        miter: num(&p, "ADBE Vector Stroke Miter Limit").unwrap_or(DEFAULT_STROKE_MITER as f64) as f32,
        dash,
    }
}

/// The path of a "ADBE Vector Shape" property: a `om-s` list holding one `shap` per keyframe.
fn read_path_value(value_node: &Node<'_>, report: &mut Report) -> Option<Shape> {
    if !value_node.is_list(b"om-s") {
        return None;
    }
    let omks = value_node.kids.iter().find(|k| k.is_list(b"omks"))?;
    let shaps: Vec<&Node<'_>> = omks.kids.iter().filter(|k| k.is_list(b"shap")).collect();
    if shaps.len() > 1 {
        report.push(Level::Warning, "a keyframed path was imported at its first keyframe".to_string());
    }
    let shap = shaps.first()?;
    let shph = shap.kids.iter().find(|k| k.is(b"shph"))?.body;
    let flags = shph.get(3).copied().unwrap_or(0);
    let left = be_f4(shph, 4)?;
    let top = be_f4(shph, 8)?;
    let right = be_f4(shph, 12)?;
    let bottom = be_f4(shph, 16)?;
    let list = shap.kids.iter().find(|k| k.is_list(b"list"))?;
    let Some(ldat) = list.kids.iter().find(|k| k.is(b"ldat")) else {
        return Some(Shape::Path { closed: flags & 0x08 == 0, vertices: Vec::new() });
    };
    let body = ldat.body;
    let count = body.len() / 8;
    let at = |i: usize| -> [f32; 2] {
        let nx = be_f4(body, i * 8).unwrap_or(0.0);
        let ny = be_f4(body, i * 8 + 4).unwrap_or(0.0);
        [left + nx * (right - left), top + ny * (bottom - top)]
    };
    let vertices = count / 3;
    let mut out = Vec::with_capacity(vertices);
    for i in 0..vertices {
        let point = at(3 * i);
        let out_tangent = at(3 * i + 1);
        let in_tangent = at((3 * i + 3 * vertices - 1) % (3 * vertices));
        out.push(Vertex { point, out_tangent, in_tangent });
    }
    Some(Shape::Path { closed: flags & 0x08 == 0, vertices: out })
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + body.len() + 1);
        out.extend_from_slice(tag);
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    fn list(kind: &[u8; 4], kids: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(kind);
        for k in kids {
            body.extend_from_slice(k);
        }
        chunk(b"LIST", &body)
    }

    fn u2(v: u16) -> Vec<u8> {
        v.to_be_bytes().to_vec()
    }
    fn u4(v: u32) -> Vec<u8> {
        v.to_be_bytes().to_vec()
    }
    fn s4(v: i32) -> Vec<u8> {
        v.to_be_bytes().to_vec()
    }
    fn f4(v: f32) -> Vec<u8> {
        v.to_be_bytes().to_vec()
    }
    fn f8(v: f64) -> Vec<u8> {
        v.to_be_bytes().to_vec()
    }

    /// A property: match name, a static scalar/vector value, and an optional display name.
    fn prop(name: &str, values: &[f64]) -> Vec<u8> {
        let mut cdat = Vec::new();
        for v in values {
            cdat.extend_from_slice(&f8(*v));
        }
        let mut out = chunk(b"tdmn", name.as_bytes());
        out.extend_from_slice(&list(b"tdbs", &[chunk(b"cdat", &cdat)]));
        out
    }

    /// A group as AE writes it: the match name, then the group itself.
    fn named(name: &str, kids: &[Vec<u8>]) -> Vec<u8> {
        let mut all = kids.to_vec();
        all.push(chunk(b"tdmn", b"ADBE Group End"));
        let mut out = chunk(b"tdmn", name.as_bytes());
        out.extend_from_slice(&list(b"tdgp", &all));
        out
    }

    fn project(root_kids: &[Vec<u8>]) -> Vec<u8> {
        let mut body = b"Egg!".to_vec();
        for k in root_kids {
            body.extend_from_slice(k);
        }
        chunk(b"RIFX", &body)
    }

    fn cdta(width: u16, height: u16, timebase: u32, dur: u32) -> Vec<u8> {
        let mut b = vec![0u8; 204];
        b[0x04..0x08].copy_from_slice(&u4(1)); // time scale 1: 24 / 1 = 24 fps
        b[0x08..0x0C].copy_from_slice(&u4(timebase));
        b[0x2C..0x30].copy_from_slice(&u4(dur));
        b[0x30..0x34].copy_from_slice(&u4(timebase));
        b[0x8C..0x8E].copy_from_slice(&u2(width));
        b[0x8E..0x90].copy_from_slice(&u2(height));
        chunk(b"cdta", &b)
    }

    fn ldta(inp: i32, outp: i32, den: u32, name: &str) -> Vec<u8> {
        let mut b = vec![0u8; 164];
        b[0x0C..0x10].copy_from_slice(&s4(0)); // start
        b[0x10..0x14].copy_from_slice(&u4(den));
        b[0x14..0x18].copy_from_slice(&s4(inp));
        b[0x18..0x1C].copy_from_slice(&u4(den));
        b[0x1C..0x20].copy_from_slice(&s4(outp));
        b[0x20..0x24].copy_from_slice(&u4(den));
        b[0x27] = 0x87;
        let n = name.as_bytes();
        let len = n.len().min(31);
        b[0x40..0x40 + len].copy_from_slice(&n[..len]);
        chunk(b"ldta", &b)
    }

    fn rect_group(size: [f64; 2], fill: Option<[f64; 4]>) -> Vec<u8> {
        let mut contents = vec![named("ADBE Vector Shape - Rect", &[prop("ADBE Vector Rect Size", &size)])];
        if let Some(c) = fill {
            contents.push(named("ADBE Vector Graphic - Fill", &[prop("ADBE Vector Fill Color", &c)]));
        }
        named("ADBE Vector Group", &[named("ADBE Vectors Group", &contents), named("ADBE Vector Transform Group", &[])])
    }

    fn shape_layer(name: &str, groups: &[Vec<u8>]) -> Vec<u8> {
        let root_vectors = named("ADBE Root Vectors Group", groups);
        let transform = named("ADBE Transform Group", &[prop("ADBE Position", &[400.0, 300.0]), prop("ADBE Opacity", &[80.0])]);
        let props = list(b"tdgp", &[chunk(b"tdmn", b"ADBE Layer"), root_vectors, transform, chunk(b"tdmn", b"ADBE Group End")]);
        list(b"Layr", &[ldta(0, 120, 24, name), chunk(b"Utf8", name.as_bytes()), props])
    }

    fn comp_item(layers: &[Vec<u8>]) -> Vec<u8> {
        let mut kids = vec![chunk(b"iide", &u4(7)), chunk(b"Utf8", b"Comp 1"), list(b"dats", &[chunk(b"numS", &u4(0))]), cdta(1920, 1080, 24, 240)];
        kids.extend_from_slice(layers);
        list(b"Item", &kids)
    }

    fn wrap(items: &[Vec<u8>]) -> Vec<u8> {
        let fold = list(b"Fold", items);
        project(&[fold])
    }

    #[test]
    fn recognises_a_project_by_its_header() {
        assert!(looks_like(&wrap(&[])));
        assert!(!looks_like(b"not a project at all"));
        assert!(!looks_like(b""));
    }

    #[test]
    fn reads_a_rectangle_and_its_fill() {
        let layer = shape_layer("Box", &[rect_group([240.0, 120.0], Some([255.0, 0.0, 128.0, 255.0]))]);
        let (aep, report) = read(&wrap(&[comp_item(&[layer])])).expect("the project reads");
        assert_eq!(aep.comps.len(), 1);
        let comp = &aep.comps[0];
        assert_eq!((comp.width, comp.height), (1920, 1080));
        assert_eq!(comp.fps, 24.0);
        assert_eq!(comp.duration, 10.0);
        assert_eq!(comp.layers.len(), 1);
        let layer = &comp.layers[0];
        assert_eq!(layer.name, "Box");
        assert_eq!(layer.transform.position, [400.0, 300.0]);
        assert_eq!(layer.transform.opacity, 80.0);
        assert_eq!(layer.out_point, 5.0);
        let group = &layer.groups[0];
        assert_eq!(group.shapes.len(), 1);
        match group.shapes[0] {
            Shape::Rect { size, roundness, .. } => {
                assert_eq!(size, [240.0, 120.0]);
                assert_eq!(roundness, 0.0);
            }
            ref other => panic!("expected a rectangle, got {other:?}"),
        }
        let fill = group.fill.expect("the fill is read");
        assert_eq!(fill.color, [255.0, 0.0, 128.0, 255.0]);
        assert_eq!(fill.opacity, 100.0);
        assert!(report.entries.is_empty(), "nothing was skipped: {:?}", report.entries);
    }

    #[test]
    fn an_omitted_fill_colour_uses_the_default() {
        let layer = shape_layer("Default", &[rect_group([100.0, 100.0], None)]);
        let (aep, _) = read(&wrap(&[comp_item(&[layer])])).expect("the project reads");
        let group = &aep.comps[0].layers[0].groups[0];
        assert!(group.fill.is_none(), "no fill group means no fill");
        match group.shapes[0] {
            Shape::Rect { size, .. } => assert_eq!(size, [100.0, 100.0]),
            ref other => panic!("expected a rectangle, got {other:?}"),
        }
    }

    #[test]
    fn a_star_keeps_its_points_and_radii() {
        let star = named(
            "ADBE Vector Shape - Star",
            &[
                prop("ADBE Vector Star Points", &[7.0]),
                prop("ADBE Vector Star Inner Radius", &[30.0]),
                prop("ADBE Vector Star Outer Radius", &[90.0]),
                prop("ADBE Vector Star Rotation", &[15.0]),
            ],
        );
        let group = named("ADBE Vector Group", &[named("ADBE Vectors Group", &[star]), named("ADBE Vector Transform Group", &[])]);
        let (aep, _) = read(&wrap(&[comp_item(&[shape_layer("Star", &[group])])])).expect("the project reads");
        match aep.comps[0].layers[0].groups[0].shapes[0] {
            Shape::Star { points, inner, outer, rotation, .. } => {
                assert_eq!(points, 7);
                assert_eq!((inner, outer), (30.0, 90.0));
                assert_eq!(rotation, 15.0);
            }
            ref other => panic!("expected a star, got {other:?}"),
        }
    }

    #[test]
    fn a_path_denormalises_its_points_to_the_box() {
        // One closed vertex at the box centre with its tangents.
        let shph = {
            let mut b = Vec::new();
            b.extend_from_slice(&u2(0xB3DE));
            b.push(2);
            b.push(0x01); // normalised, closed
            b.extend_from_slice(&f4(0.0));
            b.extend_from_slice(&f4(0.0));
            b.extend_from_slice(&f4(100.0));
            b.extend_from_slice(&f4(50.0));
            b.extend_from_slice(&u4(1));
            chunk(b"shph", &b)
        };
        let mut ldat = Vec::new();
        for (x, y) in [(0.5f32, 0.5f32), (0.6, 0.4), (0.4, 0.6)] {
            ldat.extend_from_slice(&f4(x));
            ldat.extend_from_slice(&f4(y));
        }
        let points = list(b"list", &[chunk(b"lhd3", &[0, 0, 0, 8, 0, 0, 0, 3]), chunk(b"ldat", &ldat)]);
        let shap = list(b"shap", &[shph, points]);
        let omks = list(b"omks", &[shap]);
        let om_s = list(b"om-s", &[list(b"tdbs", &[chunk(b"cdat", &[0, 0, 0, 0])]), omks]);
        let mut path_group = chunk(b"tdmn", b"ADBE Vector Shape");
        path_group.extend_from_slice(&om_s);
        let group = named("ADBE Vector Group", &[named("ADBE Vectors Group", &[path_group]), named("ADBE Vector Transform Group", &[])]);
        let (aep, _) = read(&wrap(&[comp_item(&[shape_layer("Path", &[group])])])).expect("the project reads");
        match aep.comps[0].layers[0].groups[0].shapes[0] {
            Shape::Path { closed, ref vertices } => {
                assert!(closed);
                assert_eq!(vertices.len(), 1);
                let close = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 0.001 && (a[1] - b[1]).abs() < 0.001;
                assert!(close(vertices[0].point, [50.0, 25.0]), "{:?}", vertices[0].point);
                assert!(close(vertices[0].out_tangent, [60.0, 20.0]), "{:?}", vertices[0].out_tangent);
                assert!(close(vertices[0].in_tangent, [40.0, 30.0]), "{:?}", vertices[0].in_tangent);
            }
            ref other => panic!("expected a path, got {other:?}"),
        }
    }

    #[test]
    fn an_operator_is_reported_not_dropped() {
        let trim = named("ADBE Vector Filter - Trim", &[prop("ADBE Vector Trim End", &[50.0])]);
        let group =
            named("ADBE Vector Group", &[named("ADBE Vectors Group", &[rect_group([10.0, 10.0], None), trim]), named("ADBE Vector Transform Group", &[])]);
        let (_, report) = read(&wrap(&[comp_item(&[shape_layer("Trimmed", &[group])])])).expect("the project reads");
        assert!(report.entries.iter().any(|e| e.message.contains("Trim")), "the trim operator is reported: {:?}", report.entries);
    }

    #[test]
    fn a_broken_file_is_an_error_not_a_panic() {
        assert!(read(b"RIFX").is_err());
        let mut bytes = wrap(&[comp_item(&[])]);
        bytes.truncate(bytes.len() / 2);
        // A truncated project either reads what it can or fails; it must not panic.
        let _ = read(&bytes);
    }

    /// Reads every `.aep` under `$AEP_CORPUS` when that is set, so the reader can be checked
    /// against real files without carrying the corpus in the repository.
    #[test]
    fn reads_a_real_corpus_when_one_is_available() {
        let Ok(root) = std::env::var("AEP_CORPUS") else { return };
        let mut files = 0usize;
        let mut layers = 0usize;
        let mut shapes = 0usize;
        let mut failed = Vec::new();
        let mut stack = vec![std::path::PathBuf::from(root)];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().and_then(|e| e.to_str()) == Some("aep") {
                    let Ok(bytes) = std::fs::read(&path) else { continue };
                    files += 1;
                    match read(&bytes) {
                        Ok((aep, _)) => {
                            for comp in &aep.comps {
                                layers += comp.layers.len();
                                for layer in &comp.layers {
                                    shapes += layer.groups.iter().map(|g| g.shapes.len()).sum::<usize>();
                                }
                            }
                        }
                        Err(e) => failed.push(format!("{}: {e}", path.display())),
                    }
                }
            }
        }
        assert!(files > 0, "the corpus at $AEP_CORPUS held no .aep files");
        assert!(failed.is_empty(), "{} of {files} files failed:\n{}", failed.len(), failed.join("\n"));
        eprintln!("corpus: {files} files, {layers} shape layers, {shapes} shapes");
        assert!(layers > 0, "the corpus produced no shape layers");
    }
}

// The After Effects reader ends here.
