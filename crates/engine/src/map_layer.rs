//! Map layer: the Map panel's view drawn onto the timeline as a graphic clip.
//!
//! `map.createLayer` takes what the panel is showing — the coast, Sinai, the Nile and its delta
//! branches, Lake Nasser, the route, the marker and the four animation keyframes — and places it
//! at the playhead as an ordinary graphic clip: one shape layer per feature and one text layer per
//! label, filled with the theme's colours, with position/scale keyframes on every layer so the
//! view pans and zooms the way the keyframes say. Because it is a normal graphic clip it cuts,
//! trims, moves, copies and saves like any other clip, and it renders through the vector path
//! with embedded geometry: no network, no tile server, no key.
//!
//! The geometry, the projection and the view math come from `filmcraft_project::map`, the same
//! copy the panel draws with, so the clip is the map the user was looking at.

use filmcraft_geom::Vec2;
use filmcraft_project::graphic::{new_shape_layer, new_text_layer};
use filmcraft_project::map::{self, CITIES, FIT_ZOOM, Keyframe, LAKE_NASSER, MAINLAND, NILE, NILE_BRANCHES, Projection, SINAI};
use filmcraft_project::{EffectInstance, ParamValue};
use filmcraft_time::{FrameRate, Tick};
use serde_json::{Value, json};

use crate::Session;
use crate::commands::{CommandSpec, bad, bool_p, f64_p, has_seq, str_p};
use crate::graphics::{graphic_source, place_video_clip};

/// The width the panel's canvas is about, in pixels. Widths the panel gives in canvas pixels (the
/// route, the labels) are multiplied by `frame width / this` so the clip keeps their proportions.
const PANEL_WIDTH: f32 = 380.0;

/// How many dashes a dashed route is cut into at most, so a long route cannot explode the layer
/// count.
const MAX_DASHES: usize = 48;

/// The colours one theme draws with, as the panel resolved them.
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub sea: [f32; 4],
    pub land: [f32; 4],
    pub coast: [f32; 4],
    pub nile: [f32; 4],
    pub label: [f32; 4],
    pub chip: [f32; 4],
    /// Every country but the featured one: there, but quiet.
    pub land_dim: [f32; 4],
    pub border_dim: [f32; 4],
}

impl Default for Colors {
    fn default() -> Self {
        let c = |r: u8, g: u8, b: u8| [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0];
        Self {
            sea: c(0x07, 0x0C, 0x14),
            land: c(0x3C, 0x49, 0x60),
            coast: c(0x8A, 0x9C, 0xBA),
            nile: c(0x5A, 0xA0, 0xDC),
            label: c(0xD6, 0xDE, 0xE8),
            chip: c(0x16, 0x1E, 0x2B),
            land_dim: c(0x1B, 0x24, 0x31),
            border_dim: c(0x2B, 0x36, 0x46),
        }
    }
}

/// Everything the panel hands over: the view, the marker, the route, the styles and the keyframes.
#[derive(Clone, Debug)]
pub struct Spec {
    pub center: [f64; 2],
    pub zoom: f32,
    pub projection: Projection,
    pub marker: [f64; 2],
    pub marker_name: String,
    pub route: Vec<[f64; 2]>,
    pub route_width: f32,
    pub route_dashed: bool,
    pub route_arrow: bool,
    pub route_color: [f32; 4],
    /// The country the map lights up: its fill, its glow and its name.
    pub featured: String,
    /// The light along the coast of the featured country.
    pub glow: [f32; 4],
    /// The country's name in the interface's language, and the distance card's title.
    pub country_name: String,
    pub distance_title: String,
    /// The flight arc: the journey bowed over the map, with the plane riding it.
    pub arc: bool,
    pub arc_progress: f32,
    /// Hold the plane at the destination when the clip ends.
    pub arc_stop: bool,
    pub keyframes: Vec<Keyframe>,
    pub labels: Vec<(String, [f64; 2])>,
    pub colors: Colors,
    /// Whether the water ribbons, the border strokes and the marker are drawn: the panel's
    /// Layers toggles and its Remove button, carried through to the clip.
    pub water: bool,
    pub borders: bool,
    pub marker_visible: bool,
}

fn pair(v: &Value) -> Option<[f64; 2]> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])
}

fn rgba(v: &Value) -> Option<[f32; 4]> {
    let a = v.as_array()?;
    let f = |i: usize| a.get(i).and_then(Value::as_f64).map(|x| x.clamp(0.0, 1.0) as f32);
    Some([f(0)?, f(1)?, f(2)?, f(3).unwrap_or(1.0)])
}

impl Spec {
    /// Read the panel's state. Every field the clip needs has a default, so a caller that knows
    /// only the view still gets the map.
    pub fn parse(p: &Value) -> std::result::Result<Self, String> {
        let center = p.get("center").and_then(pair).unwrap_or([31.2480, 30.0519]);
        let zoom = f64_p(p, "zoom").unwrap_or(FIT_ZOOM as f64) as f32;
        let projection = str_p(p, "projection").and_then(Projection::from_id).unwrap_or_default();
        let marker = p.get("marker").and_then(pair).unwrap_or(center);
        let marker_name = str_p(p, "markerName").unwrap_or("").to_string();
        let route: Vec<[f64; 2]> = p.get("route").and_then(Value::as_array).map(|a| a.iter().filter_map(pair).collect()).unwrap_or_default();
        let route_width = f64_p(p, "routeWidth").unwrap_or(2.0) as f32;
        let route_color = p.get("routeColor").and_then(rgba).unwrap_or([0.949, 0.420, 0.227, 1.0]);
        let mut keyframes: Vec<Keyframe> = p
            .get("keyframes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|k| {
                        let at = k.get("at").and_then(Value::as_f64)? as f32;
                        let center = k.get("center").and_then(pair).unwrap_or(center);
                        let zoom = k.get("zoom").and_then(Value::as_f64).unwrap_or(zoom as f64) as f32;
                        let arc = k.get("arc").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                        Some(Keyframe { at, center, zoom, arc })
                    })
                    .collect()
            })
            .unwrap_or_default();
        keyframes.sort_by(|a, b| a.at.partial_cmp(&b.at).unwrap_or(std::cmp::Ordering::Equal));
        let labels = p
            .get("labels")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|l| {
                        let text = l.get("text")?.as_str()?.trim().to_string();
                        let at = l.get("at").and_then(pair)?;
                        (!text.is_empty()).then_some((text, at))
                    })
                    .collect()
            })
            .unwrap_or_else(|| CITIES.iter().map(|c| (c.name.to_string(), [c.lon, c.lat])).collect());
        let featured = str_p(p, "featured").unwrap_or("Egypt").trim().to_string();
        let colors = p
            .get("colors")
            .map(|c| Colors {
                sea: c.get("sea").and_then(rgba).unwrap_or(Colors::default().sea),
                land: c.get("land").and_then(rgba).unwrap_or(Colors::default().land),
                coast: c.get("coast").and_then(rgba).unwrap_or(Colors::default().coast),
                nile: c.get("nile").and_then(rgba).unwrap_or(Colors::default().nile),
                label: c.get("label").and_then(rgba).unwrap_or(Colors::default().label),
                chip: c.get("chip").and_then(rgba).unwrap_or(Colors::default().chip),
                land_dim: c.get("landDim").and_then(rgba).unwrap_or(Colors::default().land_dim),
                border_dim: c.get("borderDim").and_then(rgba).unwrap_or(Colors::default().border_dim),
            })
            .unwrap_or_default();
        if !(map::MIN_ZOOM..=map::MAX_ZOOM).contains(&zoom) {
            return Err(format!("zoom {zoom} is outside {}..{}", map::MIN_ZOOM, map::MAX_ZOOM));
        }
        Ok(Self {
            center,
            zoom,
            projection,
            marker,
            marker_name,
            route,
            route_width,
            route_dashed: bool_p(p, "routeDashed").unwrap_or(true),
            route_arrow: bool_p(p, "routeArrow").unwrap_or(true),
            arc: bool_p(p, "arc").unwrap_or(false),
            arc_progress: p.get("arcProgress").and_then(Value::as_f64).unwrap_or(0.0) as f32,
            arc_stop: bool_p(p, "arcStop").unwrap_or(true),
            route_color,
            featured,
            glow: p.get("glow").and_then(rgba).unwrap_or([0.541, 0.612, 0.729, 0.24]),
            country_name: str_p(p, "countryName").unwrap_or("Egypt").trim().to_string(),
            distance_title: str_p(p, "distanceTitle").unwrap_or("Distance").trim().to_string(),
            keyframes,
            labels,
            colors,
            water: bool_p(p, "water").unwrap_or(true),
            borders: bool_p(p, "borders").unwrap_or(true),
            marker_visible: bool_p(p, "markerVisible").unwrap_or(true),
        })
    }

    /// The view the geometry is laid out in: the first keyframe, else the panel's view.
    pub fn base(&self) -> Keyframe {
        self.keyframes.first().cloned().unwrap_or(Keyframe { at: 0.0, center: self.center, zoom: self.zoom, arc: 0.0 })
    }

    /// How long the clip is: the last keyframe, so the animation is complete.
    pub fn seconds(&self) -> f64 {
        self.keyframes.last().map_or(1.0, |k| k.at as f64).max(1.0)
    }
}

/// The journey arc: a quadratic curve from `a` to `b`, bowed away from the straight line, the way
/// the panel draws it.
fn arc_points(a: [f32; 2], b: [f32; 2]) -> Vec<[f32; 2]> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    let (ux, uy) = (dx / len.max(1e-6), dy / len.max(1e-6));
    let bow = (len * 0.22).min(140.0);
    let c = [(a[0] + b[0]) * 0.5 - uy * bow, (a[1] + b[1]) * 0.5 + ux * bow];
    (0..=24)
        .map(|i| {
            let t = i as f32 / 24.0;
            let u = 1.0 - t;
            [u * u * a[0] + 2.0 * u * t * c[0] + t * t * b[0], u * u * a[1] + 2.0 * u * t * c[1] + t * t * b[1]]
        })
        .collect()
}

/// Where the plane sits on the arc at `t`, and which way it points there.
fn arc_at(curve: &[[f32; 2]], t: f32) -> ([f32; 2], [f32; 2]) {
    let t = t.clamp(0.0, 1.0);
    let f = t * (curve.len() - 1) as f32;
    let i = (f as usize).min(curve.len() - 2);
    let local = f - i as f32;
    let a = curve[i];
    let b = curve[i + 1];
    ([a[0] + (b[0] - a[0]) * local, a[1] + (b[1] - a[1]) * local], [b[0] - a[0], b[1] - a[1]])
}

/// The plane: a small arrow at `at`, turned to `dir`.
fn plane_points(at: [f32; 2], dir: [f32; 2], k: f32) -> Vec<[f32; 2]> {
    let len = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt().max(1e-6);
    let (ux, uy) = (dir[0] / len, dir[1] / len);
    let (l, h) = (20.0 * k, 7.0 * k);
    // nose, two wings, tail: a convex dart pointing along the path
    [[l * 0.5, 0.0], [-l * 0.30, h], [-l * 0.50, 0.0], [-l * 0.30, -h]].iter().map(|&[x, y]| [at[0] + ux * x - uy * y, at[1] + uy * x + ux * y]).collect()
}

/// The distance between two points, in kilometres.
fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    let r = 6371.0;
    let (lo1, la1, lo2, la2) = (a[0].to_radians(), a[1].to_radians(), b[0].to_radians(), b[1].to_radians());
    let (dlo, dla) = (lo2 - lo1, la2 - la1);
    let h = (dla / 2.0).sin().powi(2) + la1.cos() * la2.cos() * (dlo / 2.0).sin().powi(2);
    2.0 * r * h.sqrt().asin()
}

/// Whether any point of a ring lands on the frame: the rest of a far-off country is skipped, so
/// the layer count stays the size of what is actually on screen.
fn on_canvas(pts: &[[f32; 2]], canvas: (f32, f32)) -> bool {
    let (w, h) = (canvas.0 + 8.0, canvas.1 + 8.0);
    pts.iter().any(|p| p[0] >= -8.0 && p[1] >= -8.0 && p[0] <= w && p[1] <= h)
}

/// A filled polygon layer from absolute canvas points.
fn polygon(name: &str, points: Vec<[f32; 2]>, fill: [f32; 4], stroke: Option<([f32; 4], f32)>) -> Option<EffectInstance> {
    if points.len() < 3 {
        return None;
    }
    let mut e = new_shape_layer(3, Vec2::new(0.0, 0.0), Vec2::new(0.0, 0.0), points);
    put(&mut e, "name", ParamValue::Text(name.into()));
    put(&mut e, "fill_color", ParamValue::Color(fill));
    if let Some((c, w)) = stroke {
        put(&mut e, "stroke", ParamValue::Bool(true));
        put(&mut e, "stroke_color", ParamValue::Color(c));
        put(&mut e, "stroke_width", ParamValue::Float(w as f64));
    }
    Some(e)
}

/// An ellipse layer centred on `at`.
fn ellipse(name: &str, at: [f32; 2], size: f32, fill: [f32; 4]) -> EffectInstance {
    let mut e = new_shape_layer(1, Vec2::new(at[0] as f64, at[1] as f64), Vec2::new(size as f64, size as f64), Vec::new());
    put(&mut e, "name", ParamValue::Text(name.into()));
    put(&mut e, "fill_color", ParamValue::Color(fill));
    e
}

fn put(e: &mut EffectInstance, id: &str, v: ParamValue) {
    if let Some(p) = e.params.get_mut(id) {
        p.value = v;
    }
}

/// A closed ribbon `w` pixels wide around an open polyline: how the map draws a river or a route.
fn ribbon(line: &[[f32; 2]], w: f32) -> Vec<[f32; 2]> {
    if line.len() < 2 {
        return Vec::new();
    }
    let half = (w * 0.5).max(0.5);
    let n = line.len();
    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);
    for i in 0..n {
        let mut nx = 0.0f32;
        let mut ny = 0.0f32;
        for (a, b) in [(i.checked_sub(1).map(|j| line[j]), Some(line[i])), (Some(line[i]), line.get(i + 1).copied())] {
            if let (Some(a), Some(b)) = (a, b) {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len = (dx * dx + dy * dy).sqrt().max(1e-6);
                nx += -dy / len;
                ny += dx / len;
            }
        }
        let len = (nx * nx + ny * ny).sqrt().max(1e-6);
        nx /= len;
        ny /= len;
        left.push([line[i][0] + nx * half, line[i][1] + ny * half]);
        right.push([line[i][0] - nx * half, line[i][1] - ny * half]);
    }
    let mut out = left;
    out.extend(right.into_iter().rev());
    out
}

/// Cut a polyline into dash polylines `dash` long with `gap` between them, at most `max` of them.
fn dashes(line: &[[f32; 2]], dash: f32, gap: f32, max: usize) -> Vec<Vec<[f32; 2]>> {
    let mut out: Vec<Vec<[f32; 2]>> = Vec::new();
    if line.len() < 2 || dash <= 0.0 {
        return out;
    }
    let mut cur: Vec<[f32; 2]> = vec![line[0]];
    let mut left = dash;
    let mut drawing = true;
    for w in line.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt();
        if len <= 1e-6 {
            continue;
        }
        let (ux, uy) = (dx / len, dy / len);
        let mut t = 0.0f32;
        while t < len {
            let step = left.min(len - t);
            t += step;
            left -= step;
            let at = [a[0] + ux * t, a[1] + uy * t];
            if drawing {
                cur.push(at);
            } else {
                cur = vec![at];
            }
            if left <= 1e-6 {
                if drawing {
                    if cur.len() >= 2 && out.len() < max {
                        out.push(std::mem::take(&mut cur));
                    } else {
                        cur.clear();
                    }
                }
                drawing = !drawing;
                left = if drawing { dash } else { gap };
                if out.len() >= max {
                    return out;
                }
            }
        }
    }
    if drawing && cur.len() >= 2 && out.len() < max {
        out.push(cur);
    }
    out
}

/// The scale and shift one keyframe means for a layer laid out in the base view.
struct Move {
    s: f32,
    shift: [f32; 2],
}

/// Put position/scale keyframes (and, for text, a size that keeps the label the same size on
/// screen) on a layer laid out at `p0` in the base view.
fn animate(e: &mut EffectInstance, p0: [f32; 2], base_size: Option<f64>, spec: &Spec, canvas: (f32, f32), rate: FrameRate) {
    let base = spec.base();
    let v0 = map::View::new(canvas.0, canvas.1, base.center, base.zoom, spec.projection);
    let ppd0 = v0.ppd();
    let c = [canvas.0 * 0.5, canvas.1 * 0.5];
    let keys: Vec<(Tick, Move)> = if spec.keyframes.is_empty() {
        Vec::new()
    } else {
        spec.keyframes
            .iter()
            .map(|k| {
                let s = 2f32.powf(k.zoom - base.zoom);
                let shift = [((base.center[0] - k.center[0]) * ppd0) as f32, (-(v0.y_of(base.center[1]) - v0.y_of(k.center[1])) * ppd0) as f32];
                (rate.snap(Tick::from_seconds_f64(k.at as f64)), Move { s, shift })
            })
            .collect()
    };
    if keys.is_empty() {
        put(e, "position", ParamValue::Vec2(Vec2::new(p0[0] as f64, p0[1] as f64)));
        put(e, "scale", ParamValue::Float(100.0));
        return;
    }
    for (t, m) in keys {
        let s = m.s;
        let pos = [c[0] * (1.0 - s) + (p0[0] + m.shift[0]) * s, c[1] * (1.0 - s) + (p0[1] + m.shift[1]) * s];
        if let Some(p) = e.params.get_mut("position") {
            p.put_keyframe(t, ParamValue::Vec2(Vec2::new(pos[0] as f64, pos[1] as f64)));
        }
        if let Some(p) = e.params.get_mut("scale") {
            p.put_keyframe(t, ParamValue::Float((s * 100.0) as f64));
        }
        if let (Some(size), Some(p)) = (base_size, e.params.get_mut("size")) {
            p.put_keyframe(t, ParamValue::Float(size / s.max(0.01) as f64));
        }
    }
}

/// Build the clip's layers, bottom first, in the base view of a `canvas`-sized frame.
pub fn layers(spec: &Spec, canvas: (f32, f32), rate: FrameRate) -> Vec<EffectInstance> {
    let base = spec.base();
    let v = map::View::new(canvas.0, canvas.1, base.center, base.zoom, spec.projection);
    let k = canvas.0 / PANEL_WIDTH;
    let px = |lon: f64, lat: f64| v.to_px(lon, lat);
    let mut out: Vec<EffectInstance> = Vec::new();

    // the sea, edge to edge, so the map is the picture and not a floating shape
    let mut sea = new_shape_layer(0, Vec2::new(canvas.0 as f64 * 0.5, canvas.1 as f64 * 0.5), Vec2::new(canvas.0 as f64, canvas.1 as f64), Vec::new());
    put(&mut sea, "name", ParamValue::Text("Sea".into()));
    put(&mut sea, "fill_color", ParamValue::Color(spec.colors.sea));
    out.push(sea);

    // the land: every country in the bundled world, quiet, so any of them can be the one lit
    let featured = spec.featured.trim();
    let land = |name: &str, ring: &[[f32; 2]], fill: [f32; 4], stroke: Option<([f32; 4], f32)>, out: &mut Vec<EffectInstance>| {
        let pts: Vec<[f32; 2]> = ring.iter().map(|&[lon, lat]| px(lon as f64, lat as f64)).collect();
        if pts.len() < 3 || !on_canvas(&pts, canvas) {
            return;
        }
        if let Some(e) = polygon(name, pts, fill, stroke) {
            out.push(e);
        }
    };
    let stroke = |color: [f32; 4], width: f32| spec.borders.then_some((color, width));
    for c in map::world::world().iter().filter(|c| !c.name.eq_ignore_ascii_case(featured)) {
        for ring in &c.rings {
            land(c.name, ring, spec.colors.land_dim, stroke(spec.colors.border_dim, 1.0 * k), &mut out);
        }
    }
    // the featured country: full colour, its coast lit wide and soft, then the crisp line on top
    if let Some(c) = map::world::world().iter().find(|c| c.name.eq_ignore_ascii_case(featured)) {
        for ring in &c.rings {
            land(c.name, ring, spec.colors.land, stroke(spec.glow, 7.0 * k), &mut out);
            if spec.borders {
                land(&format!("{} glow", c.name), ring, [0.0, 0.0, 0.0, 0.0], Some((spec.glow, 3.5 * k)), &mut out);
                land(&format!("{} coast", c.name), ring, [0.0, 0.0, 0.0, 0.0], Some((spec.colors.coast, 1.5 * k)), &mut out);
            }
        }
    }
    // Egypt's own detail - the delta, the canal, the lake - drawn over the bundled outline
    if featured.eq_ignore_ascii_case("Egypt") {
        for (name, poly) in [("Egypt detail", MAINLAND), ("Sinai detail", SINAI)] {
            let pts: Vec<[f32; 2]> = poly.iter().map(|&(lon, lat)| px(lon, lat)).collect();
            if let Some(e) = polygon(name, pts, spec.colors.land, stroke(spec.colors.coast, 1.5 * k)) {
                out.push(e);
            }
        }
    }

    // the Nile, its two delta branches and Lake Nasser, as ribbons of the water colour
    let water = |name: &str, line: &[(f64, f64)], w: f32, out: &mut Vec<EffectInstance>| {
        let pts: Vec<[f32; 2]> = line.iter().map(|&(lon, lat)| px(lon, lat)).collect();
        if let Some(e) = polygon(name, ribbon(&pts, w), spec.colors.nile, None) {
            out.push(e);
        }
    };
    if spec.water {
        water("Lake Nasser", LAKE_NASSER, 12.0 * k, &mut out);
        water("Nile", NILE, 9.0 * k, &mut out);
        for (i, b) in NILE_BRANCHES.iter().enumerate() {
            water(if i == 0 { "Rosetta branch" } else { "Damietta branch" }, b, 6.0 * k, &mut out);
        }
    }

    let route: Vec<[f32; 2]> = spec.route.iter().map(|&[lon, lat]| px(lon, lat)).collect();
    let plane = route_layers(spec, &route, k, &mut out);
    // the marker: a chip ring, the accent dot and the pin's point
    if spec.marker_visible {
        let m = px(spec.marker[0], spec.marker[1]);
        out.push(ellipse("Marker", m, 18.0 * k, spec.colors.chip));
        out.push(ellipse("Marker dot", m, 9.0 * k, spec.route_color));
        if let Some(e) =
            polygon("Marker point", vec![[m[0] - 6.0 * k, m[1] + 5.0 * k], [m[0] + 6.0 * k, m[1] + 5.0 * k], [m[0], m[1] + 17.0 * k]], spec.colors.chip, None)
        {
            out.push(e);
        }
    }

    // the labels
    for (text, at) in &spec.labels {
        let p = px(at[0], at[1]);
        let size = (10.0 * k) as f64;
        let mut e = new_text_layer(text, Vec2::new((p[0] + 9.0 * k) as f64, p[1] as f64 - size * 0.5), size);
        put(&mut e, "name", ParamValue::Text(text.clone()));
        put(&mut e, "fill_color", ParamValue::Color(spec.colors.label));
        out.push(e);
    }

    // one animation for every layer, so the whole map pans and zooms together
    for e in &mut out {
        let p0 = e
            .params
            .get("position")
            .and_then(|p| match p.value {
                ParamValue::Vec2(v) => Some([v.x as f32, v.y as f32]),
                _ => None,
            })
            .unwrap_or([0.0, 0.0]);
        let is_text = e.effect == filmcraft_project::graphic::TEXT_LAYER;
        let base_size = is_text.then(|| match e.params.get("size").map(|p| p.value.clone()) {
            Some(ParamValue::Float(f)) => f,
            _ => 10.0 * k as f64,
        });
        animate(e, p0, base_size, spec, canvas, rate);
    }

    readouts(spec, featured, canvas, k, &mut out);
    plane_keys(spec, canvas, rate, plane, &mut out);
    out
}

/// The route, its arrow, the flight arc and the plane on it. Returns the plane's layer index,
/// the curve it travels and where it starts, so the keyframes can move it along the arc.
fn route_layers(spec: &Spec, route: &[[f32; 2]], k: f32, out: &mut Vec<EffectInstance>) -> Option<(usize, Vec<[f32; 2]>, [f32; 2], [f32; 2])> {
    // the route: one ribbon, or a row of dashes when it is dashed
    let w = (spec.route_width * k).max(1.0);
    if route.len() >= 2 {
        if spec.route_dashed {
            for (i, d) in dashes(route, 8.0 * k, 5.0 * k, MAX_DASHES).into_iter().enumerate() {
                if let Some(e) = polygon(&format!("Route {}", i + 1), ribbon(&d, w), spec.route_color, None) {
                    out.push(e);
                }
            }
        } else if let Some(e) = polygon("Route", ribbon(route, w), spec.route_color, None) {
            out.push(e);
        }
        if spec.route_arrow
            && let (Some(&a), Some(&b)) = (route.iter().rev().nth(1), route.last())
        {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = (dx * dx + dy * dy).sqrt().max(1e-6);
            let (ux, uy) = (dx / len, dy / len);
            let (head, half) = (14.0 * k, 7.0 * k);
            // The tip sits on the route's last point, the way the panel draws it, so the head lands
            // on the marker instead of poking out past it.
            let base = [b[0] - ux * head, b[1] - uy * head];
            let tri = vec![b, [base[0] - uy * half, base[1] + ux * half], [base[0] + uy * half, base[1] - ux * half]];
            if let Some(e) = polygon("Route arrow", tri, spec.route_color, None) {
                out.push(e);
            }
        }
    }

    // the flight arc and the plane on it
    let mut plane: Option<(usize, Vec<[f32; 2]>, [f32; 2], [f32; 2])> = None;
    if spec.arc && route.len() >= 2 {
        let curve = arc_points(route[0], route[route.len() - 1]);
        let aw = (spec.route_width * k).max(1.6 * k);
        if spec.route_dashed {
            for (i, d) in dashes(&curve, 8.0 * k, 5.0 * k, MAX_DASHES).into_iter().enumerate() {
                if let Some(e) = polygon(&format!("Flight arc {}", i + 1), ribbon(&d, aw), spec.route_color, None) {
                    out.push(e);
                }
            }
        } else if let Some(e) = polygon("Flight arc", ribbon(&curve, aw), spec.route_color, None) {
            out.push(e);
        }
        let (at, dir) = arc_at(&curve, spec.arc_progress);
        let points = plane_points(at, dir, k);
        if let Some(e) = polygon("Plane", points.clone(), spec.colors.label, Some((spec.colors.chip, 1.0 * k))) {
            out.push(e);
            plane = Some((out.len() - 1, curve.clone(), at, dir));
        }
    }

    plane
}

/// The readouts that sit on the frame: the flag and the country's name, and the distance card.
fn readouts(spec: &Spec, featured: &str, canvas: (f32, f32), k: f32, out: &mut Vec<EffectInstance>) {
    // the readouts that sit on the frame: the flag and the country's name, and the distance card
    let fixed = |e: EffectInstance, out: &mut Vec<EffectInstance>| {
        out.push(e);
    };
    let (fw, fh) = (28.0 * k, 18.0 * k);
    let flag_at = [14.0 * k, 14.0 * k];
    if featured.eq_ignore_ascii_case("Egypt") {
        let bands = [[0.808, 0.067, 0.149, 1.0], [1.0, 1.0, 1.0, 1.0], [0.067, 0.067, 0.067, 1.0]];
        for (i, col) in bands.into_iter().enumerate() {
            let y = flag_at[1] + i as f32 * fh / 3.0;
            let band = vec![[flag_at[0], y], [flag_at[0] + fw, y], [flag_at[0] + fw, y + fh / 3.0], [flag_at[0], y + fh / 3.0]];
            if let Some(e) = polygon(&format!("Flag {}", i + 1), band, col, None) {
                fixed(e, out);
            }
        }
        let c = [flag_at[0] + fw * 0.5, flag_at[1] + fh * 0.5];
        let eagle = vec![
            [c[0], c[1] - 3.2 * k],
            [c[0] + 2.6 * k, c[1] - 0.4 * k],
            [c[0] + 1.2 * k, c[1] + 3.0 * k],
            [c[0] - 1.2 * k, c[1] + 3.0 * k],
            [c[0] - 2.6 * k, c[1] - 0.4 * k],
        ];
        if let Some(e) = polygon("Eagle of Saladin", eagle, [0.753, 0.576, 0.235, 1.0], None) {
            fixed(e, out);
        }
    }
    // the name in a chip beside the flag, or the flag's place when the panel has no flag for it
    let name = if spec.country_name.is_empty() { featured } else { spec.country_name.as_str() };
    let text_size = (10.0 * k) as f64;
    let name_x = if featured.eq_ignore_ascii_case("Egypt") { flag_at[0] + fw + 6.0 * k } else { flag_at[0] };
    let chip_w = (name.chars().count() as f32 * 6.4 * k + 12.0 * k).max(30.0 * k);
    let chip = vec![[name_x, flag_at[1]], [name_x + chip_w, flag_at[1]], [name_x + chip_w, flag_at[1] + fh], [name_x, flag_at[1] + fh]];
    if let Some(e) = polygon("Country chip", chip, spec.colors.chip, Some((spec.colors.coast, 1.0 * k))) {
        fixed(e, out);
    }
    let mut label = new_text_layer(name, Vec2::new((name_x + 6.0 * k) as f64, (flag_at[1] + fh * 0.5 - text_size as f32 * 0.35) as f64), text_size);
    put(&mut label, "name", ParamValue::Text(format!("Country: {name}")));
    put(&mut label, "fill_color", ParamValue::Color(spec.colors.label));
    fixed(label, out);

    // the distance card, bottom right: how long the journey is
    if spec.route.len() >= 2 {
        let total: f64 = spec.route.windows(2).map(|w| distance(w[0], w[1])).sum();
        let (cw, ch) = (118.0 * k, 50.0 * k);
        let (cx, cy) = (canvas.0 - cw - 12.0 * k, canvas.1 - ch - 12.0 * k);
        let card = vec![[cx, cy], [cx + cw, cy], [cx + cw, cy + ch], [cx, cy + ch]];
        if let Some(e) = polygon("Distance card", card, spec.colors.chip, Some((spec.colors.coast, 1.0 * k))) {
            fixed(e, out);
        }
        let bar = vec![[cx, cy], [cx + 3.0 * k, cy], [cx + 3.0 * k, cy + ch], [cx, cy + ch]];
        if let Some(e) = polygon("Distance card accent", bar, spec.route_color, None) {
            fixed(e, out);
        }
        let mut title = new_text_layer(&spec.distance_title, Vec2::new((cx + 12.0 * k) as f64, (cy + 9.0 * k) as f64), (8.5 * k) as f64);
        put(&mut title, "name", ParamValue::Text("Distance title".into()));
        put(&mut title, "fill_color", ParamValue::Color(spec.colors.label));
        fixed(title, out);
        let km = format!("{total:.0} km");
        let mut value = new_text_layer(&km, Vec2::new((cx + 12.0 * k) as f64, (cy + ch - 26.0 * k) as f64), (16.0 * k) as f64);
        put(&mut value, "name", ParamValue::Text("Distance".into()));
        put(&mut value, "fill_color", ParamValue::Color(spec.colors.label));
        fixed(value, out);
    }
}

/// The plane travels the arc: its own keyframes, on top of the map's pan and zoom.
fn plane_keys(spec: &Spec, canvas: (f32, f32), rate: FrameRate, plane: Option<(usize, Vec<[f32; 2]>, [f32; 2], [f32; 2])>, out: &mut [EffectInstance]) {
    let base = spec.base();
    // the plane travels the arc: its own keyframes, on top of the map's pan and zoom
    if let Some((i, curve, base_at, base_dir)) = plane
        && !spec.keyframes.is_empty()
    {
        let v0 = map::View::new(canvas.0, canvas.1, base.center, base.zoom, spec.projection);
        let ppd0 = v0.ppd();
        let c = [canvas.0 * 0.5, canvas.1 * 0.5];
        let last = spec.keyframes.len() - 1;
        let angle = |d: [f32; 2]| d[1].atan2(d[0]).to_degrees();
        let base_angle = angle(base_dir);
        for (n, key) in spec.keyframes.iter().enumerate() {
            let t = rate.snap(Tick::from_seconds_f64(key.at as f64));
            let s = 2f32.powf(key.zoom - base.zoom);
            let shift = [((base.center[0] - key.center[0]) * ppd0) as f32, (-(v0.y_of(base.center[1]) - v0.y_of(key.center[1])) * ppd0) as f32];
            let a = Keyframe::plane_progress(key, n == last, spec.arc_stop);
            let (at, dir) = arc_at(&curve, a);
            let d = [at[0] - base_at[0], at[1] - base_at[1]];
            let pos = [c[0] * (1.0 - s) + (d[0] + shift[0]) * s, c[1] * (1.0 - s) + (d[1] + shift[1]) * s];
            let e = &mut out[i];
            if let Some(p) = e.params.get_mut("position") {
                p.put_keyframe(t, ParamValue::Vec2(Vec2::new(pos[0] as f64, pos[1] as f64)));
            }
            if let Some(p) = e.params.get_mut("scale") {
                p.put_keyframe(t, ParamValue::Float((s * 100.0) as f64));
            }
            if let Some(p) = e.params.get_mut("rotation") {
                p.put_keyframe(t, ParamValue::Float((angle(dir) - base_angle) as f64));
            }
        }
    }
}

fn create_layer_cmd(s: &mut Session, p: &Value) -> crate::Result<Value> {
    const CMD: &str = "map.createLayer";
    let spec = Spec::parse(p).map_err(|e| bad(CMD, e))?;
    let (w, h, rate) = {
        let q = s.active_sequence().ok_or(crate::EngineError::NoSequence)?;
        (q.settings.width as f32, q.settings.height as f32, q.settings.frame_rate)
    };
    let built = layers(&spec, (w, h), rate);
    let count = built.len();
    let seconds = f64_p(p, "seconds").unwrap_or_else(|| spec.seconds()).max(0.04);
    let mut placement = p.clone();
    if let Some(o) = placement.as_object_mut() {
        o.remove("seconds");
    }
    let name = if spec.marker_name.trim().is_empty() { "Map".to_string() } else { format!("Map · {}", spec.marker_name.trim()) };
    let clip = place_video_clip(s, CMD, &name, &placement, "Map Layer", built, move |pr, (w, h, rate)| {
        let src = graphic_source(pr, w, h, rate);
        (src, rate.snap_nearest(Tick::from_seconds_f64(seconds)).max(rate.frame_duration()))
    })?;
    Ok(json!({"clip": clip.0, "layers": count, "seconds": seconds, "marker": spec.marker_name}))
}

#[cfg(test)]
mod tests;

pub fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "map.createLayer",
        label: "Create Map Layer",
        menu: &[],
        shortcut: None,
        params: r#"{"center":[lon,lat],"zoom":f64,"projection":"mercator"|"equidistant","marker":[lon,lat],"markerName":str,"route":[[lon,lat]],"routeWidth":f64,"routeDashed":bool,"routeArrow":bool,"routeColor":[r,g,b,a],"keyframes":[{"at":sec,"center":[lon,lat],"zoom":f64}],"labels":[{"text":str,"at":[lon,lat]}],"colors":{sea,land,coast,nile,label,chip},"water":bool,"borders":bool,"markerVisible":bool,"seconds":f64?,"track":index?,"time":ticks?}"#,
        enabled: has_seq,
        run: create_layer_cmd,
        journal: true,
        named: crate::commands::NamedKeys::NONE,
    }]
}
