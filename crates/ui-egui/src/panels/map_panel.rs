//! The Map panel: an offline map of Egypt for a clip, drawn to the approved design.
//!
//! The geometry is embedded in this file - the coast, Sinai, the Nile and its two delta branches,
//! the cities - so the panel needs no network, no tile server and no API key. That is what the
//! design's "embedded data, no internet" line promises, and it is also why the map looks the same
//! on every machine.
//!
//! Everything on screen is live: pan and zoom on the canvas, the city search, the marker, the
//! route with its points and styling, the projection and theme of the map, and the four animation
//! keyframes at 00:00, 00:02, 00:04 and 00:06.
//!
//! Automation ids: `map.canvas`, `map.zoom.in`, `map.zoom.out`, `map.locate`, `map.search`,
//! `map.result.<n>`, `map.marker.latitude`, `map.marker.longitude`, `map.marker.name`,
//! `map.marker.snap`, `map.marker.add`, `map.marker.remove`, `map.route.draw`, `map.route.point`,
//! `map.route.clear`, `map.route.width`, `map.route.dashed`, `map.route.arrow`,
//! `map.style.projection.<id>`, `map.style.theme.<id>`, `map.layer.<water|labels|borders>`,
//! `map.anim.prev`, `map.anim.next`, `map.anim.key.<n>`, `map.createLayer`, `map.reset`.

use egui::{Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};

use filmcraft_project::map::{self, CITIES, FIT_ZOOM, Keyframe, LAKE_NASSER, MAINLAND, MAX_ZOOM, MIN_ZOOM, MapTheme, NILE, NILE_BRANCHES, Projection, SINAI};

use crate::FilmcraftApp;
use crate::theme::Tokens;

/// The panel's inner margin.
const PAD: f32 = 12.0;
/// Gap between the cards.
const GAP: f32 = 8.0;
/// The canvas never gets shorter than this, so the map stays readable in a short panel.
const CANVAS_MIN_H: f32 = 230.0;
/// How far the pointer travels before a dragged route takes its next point: far enough that a
/// stroke does not pile up points in one place, short enough that a curve keeps its shape.
const DRAG_STEP_PX: f32 = 6.0;
/// A city label and the marker chip are drawn at this size.
const LABEL_SIZE: f32 = 10.0;
/// The map panel's state: the view, the marker, the route, the style and the keyframes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapState {
    /// [longitude, latitude] in the middle of the canvas.
    pub center: [f64; 2],
    pub zoom: f32,
    pub projection: Projection,
    pub theme: MapTheme,
    pub show_water: bool,
    pub show_labels: bool,
    pub show_borders: bool,
    pub query: String,
    /// The marker the design drops on Cairo, dragged from the canvas.
    pub marker: [f64; 2],
    pub marker_name: String,
    /// Whether the pin is drawn: Remove hides it, Add puts it back.
    #[serde(default = "marker_visible_by_default")]
    pub marker_visible: bool,
    pub snap_to_city: bool,
    /// A city picked from the search, kept highlighted in the list.
    pub selected: Option<usize>,
    /// The route's points, in order.
    pub route: Vec<[f64; 2]>,
    /// The next click on the canvas adds a route point instead of moving the marker.
    pub drawing_route: bool,
    /// The country the map lights up: its fill, its glow and its name.
    pub featured: String,
    /// Draw the journey as an arc from the route's first point to its last, with the plane on it.
    pub arc: bool,
    /// How far along the arc the plane is, 0 to 1.
    pub arc_progress: f32,
    /// Hold the plane at the destination when the clip ends instead of leaving it mid-flight.
    pub arc_stop: bool,
    pub route_width: f32,
    pub route_dashed: bool,
    pub route_arrow: bool,
    /// Index into [`ROUTE_COLORS`].
    pub route_color: usize,
    pub keyframes: Vec<Keyframe>,
    pub active_key: usize,
    /// What the last action did, shown under the canvas when it is not empty.
    pub status: String,
}

/// The route's colour choices, as in the design: the accent first.
pub const ROUTE_COLORS: [(&str, Color32); 4] = [
    ("Orange", Color32::from_rgb(0xF2, 0x6B, 0x3A)),
    ("Blue", Color32::from_rgb(0x4C, 0x8F, 0xD8)),
    ("Green", Color32::from_rgb(0x4C, 0xA9, 0x6A)),
    ("White", Color32::from_rgb(0xE8, 0xEC, 0xF2)),
];

fn marker_visible_by_default() -> bool {
    true
}

impl Default for MapState {
    fn default() -> Self {
        Self {
            center: [31.2480, 30.0519],
            zoom: FIT_ZOOM,
            projection: Projection::default(),
            theme: MapTheme::default(),
            show_water: true,
            show_labels: true,
            show_borders: true,
            query: String::new(),
            marker: [31.2480, 30.0519],
            marker_name: "Cairo".into(),
            marker_visible: true,
            snap_to_city: true,
            selected: Some(0),
            route: vec![[29.9480, 31.2020], [30.40, 30.90], [30.70, 30.60], [31.2480, 30.0519]],
            drawing_route: false,
            featured: "Egypt".into(),
            arc: true,
            arc_progress: 0.6,
            arc_stop: true,
            route_width: 2.0,
            route_dashed: true,
            route_arrow: true,
            route_color: 0,
            // The first keyframe is the design's framing: Cairo centred, the delta filling the
            // canvas at 6.4. The clip opens on the picture the design shows, and the panel opens on
            // the same one; from there the view keeps pushing in, to the same last keyframe.
            keyframes: vec![
                Keyframe { at: 0.0, center: [31.2480, 30.0519], zoom: 6.4, arc: 0.0 },
                Keyframe { at: 2.0, center: [31.0320, 30.2679], zoom: 6.5, arc: 0.35 },
                Keyframe { at: 4.0, center: [30.8160, 30.4840], zoom: 6.7, arc: 0.7 },
                Keyframe { at: 6.0, center: [30.60, 30.70], zoom: 6.8, arc: 1.0 },
            ],
            active_key: 0,
            status: String::new(),
        }
    }
}

/// Where the map is looking: the canvas rect on top of the shared map view.
struct View {
    rect: Rect,
    map: map::View,
}

impl View {
    fn new(rect: Rect, st: &MapState) -> Self {
        Self { rect, map: map::View::new(rect.width(), rect.height(), st.center, st.zoom, st.projection) }
    }

    fn ppd(&self) -> f64 {
        self.map.ppd()
    }

    fn to_screen(&self, lon: f64, lat: f64) -> egui::Pos2 {
        let [x, y] = self.map.to_px(lon, lat);
        self.rect.min + vec2(x, y)
    }

    fn to_lonlat(&self, p: egui::Pos2) -> [f64; 2] {
        self.map.to_lonlat(p.x - self.rect.min.x, p.y - self.rect.min.y)
    }

    /// Kilometres one pixel covers, for the scale bar.
    fn km_per_px(&self) -> f64 {
        self.map.km_per_px()
    }
}

/// The colours one map theme draws with.
struct Palette {
    sea: Color32,
    land: Color32,
    coast: Color32,
    /// The light along the coast: drawn wide and soft under the crisp line.
    glow: Color32,
    /// Every other country: there, but quiet.
    land_dim: Color32,
    border_dim: Color32,
    nile: Color32,
    label: Color32,
    chip: Color32,
}

fn palette(theme: MapTheme, t: &Tokens) -> Palette {
    match theme {
        MapTheme::Dark => Palette {
            sea: Color32::from_rgb(0x07, 0x0C, 0x14),
            land: Color32::from_rgb(0x3C, 0x49, 0x60),
            coast: Color32::from_rgb(0x8A, 0x9C, 0xBA),
            glow: Color32::from_rgba_unmultiplied(0x8A, 0x9C, 0xBA, 60),
            land_dim: Color32::from_rgb(0x1B, 0x24, 0x31),
            border_dim: Color32::from_rgb(0x2B, 0x36, 0x46),
            nile: Color32::from_rgb(0x5A, 0xA0, 0xDC),
            label: Color32::from_rgb(0xD6, 0xDE, 0xE8),
            chip: Color32::from_rgb(0x16, 0x1E, 0x2B),
        },
        MapTheme::Light => Palette {
            sea: Color32::from_rgb(0xC2, 0xD8, 0xEC),
            land: Color32::from_rgb(0xF0, 0xEA, 0xDA),
            coast: Color32::from_rgb(0x8C, 0x84, 0x70),
            glow: Color32::from_rgba_unmultiplied(0x8C, 0x84, 0x70, 55),
            land_dim: Color32::from_rgb(0xE4, 0xDD, 0xCB),
            border_dim: Color32::from_rgb(0xC4, 0xBC, 0xA8),
            nile: Color32::from_rgb(0x3D, 0x7F, 0xB0),
            label: Color32::from_rgb(0x2A, 0x2F, 0x38),
            chip: Color32::from_rgb(0xF4, 0xF6, 0xF8),
        },
        MapTheme::Schematic => Palette {
            sea: t.panel_bg,
            land: t.field_bg,
            coast: t.separator,
            glow: Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 40),
            land_dim: t.field_bg,
            border_dim: t.separator,
            nile: t.text_dim,
            label: t.text,
            chip: t.app_bg,
        },
        // The design's green: deep green land, its coast lit, the river cool.
        MapTheme::Green => Palette {
            sea: Color32::from_rgb(0x05, 0x12, 0x0C),
            land: Color32::from_rgb(0x2C, 0x6B, 0x4C),
            coast: Color32::from_rgb(0x86, 0xE8, 0xB0),
            glow: Color32::from_rgba_unmultiplied(0x86, 0xE8, 0xB0, 90),
            land_dim: Color32::from_rgb(0x0F, 0x1F, 0x18),
            border_dim: Color32::from_rgb(0x1F, 0x3A, 0x2C),
            nile: Color32::from_rgb(0x4F, 0xB8, 0xD8),
            label: Color32::from_rgb(0xDC, 0xEF, 0xE4),
            chip: Color32::from_rgb(0x0C, 0x1D, 0x15),
        },
    }
}

/// Whether any point of a ring lands on the canvas: the rest of a far-off country is skipped.
fn in_view(pts: &[egui::Pos2], rect: Rect) -> bool {
    pts.iter().any(|p| rect.expand(8.0).contains(*p))
}

/// The journey arc: a quadratic curve from `a` to `b`, bowed away from the straight line.
fn arc_points(a: egui::Pos2, b: egui::Pos2) -> Vec<egui::Pos2> {
    let d = b - a;
    let len = d.length().max(1.0);
    let n = (len / 5.0).clamp(16.0, 72.0) as usize;
    let mut perp = vec2(-d.y, d.x) / len;
    if perp.y > 0.0 {
        perp = -perp;
    }
    let ctrl = a + d * 0.5 + perp * (len * 0.22).min(140.0);
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            a * (u * u) + ctrl.to_vec2() * (2.0 * u * t) + b.to_vec2() * (t * t)
        })
        .collect()
}

/// The plane on the arc, turned with the direction of travel.
fn plane(p: &egui::Painter, at: egui::Pos2, dir: egui::Vec2, ink: Color32) {
    let d = if dir.length() > 0.01 { dir.normalized() } else { vec2(1.0, 0.0) };
    let n = vec2(-d.y, d.x);
    let s = 8.0;
    let tip = at + d * s;
    let tail = at - d * s * 0.75;
    let wing = n * s * 0.72;
    let body = at - d * s * 0.15;
    p.add(egui::Shape::convex_polygon(vec![tip, body + wing, tail, body - wing], ink, Stroke::new(1.0, Color32::from_black_alpha(140))));
}

/// The Egyptian flag, drawn: three bands and the eagle of Saladin in gold.
fn flag(p: &egui::Painter, r: Rect) {
    let h = r.height() / 3.0;
    p.rect_filled(Rect::from_min_size(r.min, vec2(r.width(), h)), 0.0, Color32::from_rgb(0xCE, 0x11, 0x26));
    p.rect_filled(Rect::from_min_size(pos2(r.min.x, r.min.y + h), vec2(r.width(), h)), 0.0, Color32::from_rgb(0xFF, 0xFF, 0xFF));
    p.rect_filled(Rect::from_min_size(pos2(r.min.x, r.min.y + 2.0 * h), vec2(r.width(), h)), 0.0, Color32::from_rgb(0x11, 0x11, 0x11));
    let c = r.center();
    let gold = Color32::from_rgb(0xC0, 0x93, 0x3C);
    p.add(egui::Shape::convex_polygon(
        vec![pos2(c.x, c.y - 3.2), pos2(c.x + 2.6, c.y - 0.4), pos2(c.x + 1.2, c.y + 3.0), pos2(c.x - 1.2, c.y + 3.0), pos2(c.x - 2.6, c.y - 0.4)],
        gold,
        Stroke::NONE,
    ));
    p.rect_stroke(r, 1.0, Stroke::new(1.0, Color32::from_black_alpha(90)), StrokeKind::Inside);
}

fn cross(a: egui::Pos2, b: egui::Pos2, c: egui::Pos2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn inside_triangle(p: egui::Pos2, a: egui::Pos2, b: egui::Pos2, c: egui::Pos2) -> bool {
    let d1 = cross(a, b, p);
    let d2 = cross(b, c, p);
    let d3 = cross(c, a, p);
    let negative = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let positive = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(negative && positive)
}

/// Ear clipping, because the coast is concave and egui fills only convex polygons. The shapes here
/// are a couple of dozen points, so the quadratic scan costs nothing.
fn triangles(poly: &[egui::Pos2]) -> Vec<[egui::Pos2; 3]> {
    let mut pts = poly.to_vec();
    if pts.len() < 3 {
        return Vec::new();
    }
    let area: f32 = (0..pts.len())
        .map(|i| {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            a.x * b.y - b.x * a.y
        })
        .sum();
    if area < 0.0 {
        pts.reverse();
    }
    let positive_winding = area >= 0.0;
    let mut idx: Vec<usize> = (0..pts.len()).collect();
    let mut out = Vec::new();
    let mut guard = 0;
    while idx.len() > 3 && guard < 4096 {
        guard += 1;
        let n = idx.len();
        let mut clipped = false;
        for i in 0..n {
            let (ia, ib, ic) = (idx[(i + n - 1) % n], idx[i], idx[(i + 1) % n]);
            let (a, b, c) = (pts[ia], pts[ib], pts[ic]);
            let turn = cross(a, b, c);
            if (positive_winding && turn <= 0.0) || (!positive_winding && turn >= 0.0) {
                continue;
            }
            if idx.iter().any(|&j| j != ia && j != ib && j != ic && inside_triangle(pts[j], a, b, c)) {
                continue;
            }
            out.push([a, b, c]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        out.push([pts[idx[0]], pts[idx[1]], pts[idx[2]]]);
    }
    out
}

/// Fill a concave polygon with its triangles.
fn fill_polygon(p: &egui::Painter, pts: &[egui::Pos2], fill: Color32) {
    for tri in triangles(pts) {
        p.add(egui::Shape::convex_polygon(tri.to_vec(), fill, Stroke::NONE));
    }
}

/// A dashed polyline: the route in the design is dashed, and the dash has to follow the line
/// rather than the screen axes.
fn dashed_line(p: &egui::Painter, pts: &[egui::Pos2], stroke: Stroke) {
    let mut on = true;
    let mut left: f32 = 7.0;
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let seg = (b - a).length();
        if seg <= f32::EPSILON {
            continue;
        }
        let dir = (b - a) / seg;
        let mut at: f32 = 0.0;
        while at < seg {
            let step = left.min(seg - at);
            if on {
                p.line_segment([a + dir * at, a + dir * (at + step)], stroke);
            }
            at += step;
            left -= step;
            if left <= 0.0 {
                on = !on;
                left = if on { 7.0 } else { 4.0 };
            }
        }
    }
}

/// A small label on the map: the zoom readout, the attribution, a city name under its dot.
fn chip(p: &egui::Painter, anchor: egui::Pos2, align: Align2, text: &str, fg: Color32, bg: Color32, border: Color32) {
    let g = p.layout_no_wrap(text.to_owned(), FontId::proportional(LABEL_SIZE), fg);
    let r = align.anchor_size(anchor, g.size() + vec2(10.0, 4.0));
    p.rect_filled(r, CornerRadius::same(3), bg);
    p.rect_stroke(r, 3.0, Stroke::new(1.0, border), StrokeKind::Inside);
    p.galley(r.center() - g.size() / 2.0, g, fg);
}

/// Draw the map. `detail` adds the readouts a thumbnail does not need (zoom, attribution, scale).
fn paint_map(p: &egui::Painter, rect: Rect, st: &MapState, view: &View, t: &Tokens, detail: bool) {
    let pal = palette(st.theme, t);
    p.rect_filled(rect, CornerRadius::same(4), pal.sea);

    // The world behind the journey: every country in the bundled data, quiet, so any country can
    // be the one lit and a route reads at any zoom.
    let featured = st.featured.trim();
    let world = map::world::world();
    for c in world.iter().filter(|c| !c.name.eq_ignore_ascii_case(featured)) {
        for ring in &c.rings {
            let pts: Vec<egui::Pos2> = ring.iter().map(|&[lon, lat]| view.to_screen(lon as f64, lat as f64)).collect();
            if pts.len() < 3 || !in_view(&pts, rect) {
                continue;
            }
            fill_polygon(p, &pts, pal.land_dim);
            p.add(egui::Shape::closed_line(pts, Stroke::new(1.0, pal.border_dim)));
        }
    }
    // The featured country: full colour, its coast lit wide and soft, then the crisp line on top.
    if let Some(c) = world.iter().find(|c| c.name.eq_ignore_ascii_case(featured)) {
        for ring in &c.rings {
            let pts: Vec<egui::Pos2> = ring.iter().map(|&[lon, lat]| view.to_screen(lon as f64, lat as f64)).collect();
            if pts.len() < 3 || !in_view(&pts, rect) {
                continue;
            }
            fill_polygon(p, &pts, pal.land);
            p.add(egui::Shape::closed_line(pts.clone(), Stroke::new(7.0, pal.glow)));
            p.add(egui::Shape::closed_line(pts.clone(), Stroke::new(3.5, pal.glow)));
            p.add(egui::Shape::closed_line(pts, Stroke::new(1.5, pal.coast)));
        }
    }

    // Egypt's own detail - the delta, the canal, the lake - drawn over the bundled outline.
    let egypt_detail: &[&[(f64, f64)]] = if featured.eq_ignore_ascii_case("Egypt") { &[MAINLAND, SINAI] } else { &[] };
    for poly in egypt_detail {
        let pts: Vec<egui::Pos2> = poly.iter().map(|&(lon, lat)| view.to_screen(lon, lat)).collect();
        fill_polygon(p, &pts, pal.land);
        if st.show_borders {
            // The design's glow: the coast lit wide and soft, then the crisp line on top.
            p.add(egui::Shape::closed_line(pts.clone(), Stroke::new(7.0, pal.glow)));
            p.add(egui::Shape::closed_line(pts.clone(), Stroke::new(3.5, pal.glow)));
            p.add(egui::Shape::closed_line(pts, Stroke::new(1.5, pal.coast)));
        }
    }

    if st.show_water {
        let nile: Vec<egui::Pos2> = NILE.iter().map(|&(lon, lat)| view.to_screen(lon, lat)).collect();
        p.add(egui::Shape::line(nile, Stroke::new(if detail { 3.4 } else { 1.8 }, pal.nile)));
        let lake: Vec<egui::Pos2> = LAKE_NASSER.iter().map(|&(lon, lat)| view.to_screen(lon, lat)).collect();
        p.add(egui::Shape::line(lake, Stroke::new(if detail { 3.0 } else { 1.6 }, pal.nile)));
        for branch in NILE_BRANCHES {
            let pts: Vec<egui::Pos2> = branch.iter().map(|&(lon, lat)| view.to_screen(lon, lat)).collect();
            p.add(egui::Shape::line(pts, Stroke::new(if detail { 2.2 } else { 1.2 }, pal.nile)));
        }
    }

    paint_route(p, st, view, &pal, detail);

    if st.show_labels {
        for c in CITIES {
            let at = view.to_screen(c.lon, c.lat);
            if !rect.expand(30.0).contains(at) {
                continue;
            }
            let selected = st.selected.is_some_and(|i| std::ptr::eq(&CITIES[i], c));
            p.circle_filled(at, if selected { 3.0 } else { 2.0 }, pal.label);
            if detail {
                p.text(at + vec2(0.0, -5.0), Align2::CENTER_BOTTOM, crate::i18n::t(c.name), FontId::proportional(LABEL_SIZE), pal.label);
            }
        }
    }

    // The marker: the pin, and the name in a chip on the accent border, as in the design.
    let at = view.to_screen(st.marker[0], st.marker[1]);
    if st.marker_visible && rect.expand(40.0).contains(at) {
        p.circle_filled(pos2(at.x, at.y - 11.0), 6.5, t.accent);
        p.add(egui::Shape::convex_polygon(vec![pos2(at.x - 4.5, at.y - 8.0), pos2(at.x + 4.5, at.y - 8.0), pos2(at.x, at.y)], t.accent, Stroke::NONE));
        p.circle_filled(pos2(at.x, at.y - 11.0), 2.2, Color32::WHITE);
        if detail {
            chip(p, pos2(at.x, at.y + 9.0), Align2::CENTER_TOP, crate::i18n::t(&st.marker_name), pal.label, pal.chip, t.accent);
        }
    }

    if !detail {
        return;
    }
    paint_overlays(p, rect, st, view, t, &pal, featured);
}

/// The route, its arrow, its point handles and the flight arc with the plane on it.
fn paint_route(p: &egui::Painter, st: &MapState, view: &View, pal: &Palette, detail: bool) {
    if st.route.len() >= 2 {
        let pts: Vec<egui::Pos2> = st.route.iter().map(|&[lon, lat]| view.to_screen(lon, lat)).collect();
        let stroke = Stroke::new(st.route_width, ROUTE_COLORS[st.route_color.min(ROUTE_COLORS.len() - 1)].1);
        if st.route_dashed {
            dashed_line(p, &pts, stroke);
        } else {
            p.add(egui::Shape::line(pts.clone(), stroke));
        }
        if st.route_arrow && pts.len() >= 2 {
            let (a, b) = (pts[pts.len() - 2], pts[pts.len() - 1]);
            let dir = (b - a).normalized();
            let side = vec2(-dir.y, dir.x);
            let head = dir * 9.0;
            p.line_segment([b, b - head + side * 4.0], stroke);
            p.line_segment([b, b - head - side * 4.0], stroke);
        }
        if detail {
            for (i, at) in pts.iter().enumerate() {
                let on = i == 0 || i + 1 == pts.len();
                p.circle_filled(*at, if on { 3.0 } else { 2.0 }, pal.sea);
                p.circle_stroke(*at, if on { 3.0 } else { 2.0 }, Stroke::new(1.0, stroke.color));
            }
        }
        // The journey arc, and the plane at its progress along it, turned with the path.
        if st.arc {
            let curve = arc_points(pts[0], pts[pts.len() - 1]);
            let arc_stroke = Stroke::new(st.route_width.max(1.6), stroke.color);
            if st.route_dashed {
                dashed_line(p, &curve, arc_stroke);
            } else {
                p.add(egui::Shape::line(curve.clone(), arc_stroke));
            }
            let t = st.arc_progress.clamp(0.0, 1.0);
            let i = ((t * (curve.len() - 1) as f32) as usize).min(curve.len() - 2);
            plane(p, curve[i], curve[i + 1] - curve[i], pal.label);
        }
    }
}

/// The readouts that sit on the frame: the zoom, the country, the scale bar and the distance card.
fn paint_overlays(p: &egui::Painter, rect: Rect, st: &MapState, view: &View, t: &Tokens, pal: &Palette, featured: &str) {
    // The overlays sit on the part of the canvas the user can actually see. A card pinned to the
    // full canvas' bottom corner scrolls out of view, or gets cut in half, as soon as the panel is
    // shorter than the canvas; the painter's clip rect is that visible part.
    let vis = {
        let c = rect.intersect(p.clip_rect());
        if c.width() > 40.0 && c.height() > 30.0 { c } else { rect }
    };
    chip(
        p,
        crate::rtl::pick(rect.left_top() + vec2(8.0, 8.0), rect.right_top() + vec2(-8.0, 8.0)),
        crate::rtl::pick(Align2::LEFT_TOP, Align2::RIGHT_TOP),
        &tlf!("Zoom {level}", level = format!("{:.1}", st.zoom)),
        pal.label,
        pal.chip,
        pal.coast,
    );
    // The featured country: its flag where the panel knows it, and its name beside it.
    let country = if featured.is_empty() { "Egypt" } else { featured };
    if country.eq_ignore_ascii_case("Egypt") {
        flag(p, Rect::from_min_size(crate::rtl::pick(rect.left_top() + vec2(8.0, 28.0), rect.right_top() + vec2(-32.0, 28.0)), vec2(24.0, 16.0)));
        chip(
            p,
            crate::rtl::pick(rect.left_top() + vec2(38.0, 28.0), rect.right_top() + vec2(-38.0, 28.0)),
            crate::rtl::pick(Align2::LEFT_TOP, Align2::RIGHT_TOP),
            crate::i18n::t("Egypt"),
            pal.label,
            pal.chip,
            pal.coast,
        );
    } else {
        chip(
            p,
            crate::rtl::pick(rect.left_top() + vec2(8.0, 28.0), rect.right_top() + vec2(-8.0, 28.0)),
            crate::rtl::pick(Align2::LEFT_TOP, Align2::RIGHT_TOP),
            crate::i18n::t(country),
            pal.label,
            pal.chip,
            pal.coast,
        );
    }
    chip(
        p,
        rect.right_top() + vec2(-8.0, 8.0),
        Align2::RIGHT_TOP,
        &tlf!("{projection} · Natural Earth · WGS84", projection = crate::i18n::t(st.projection.title())),
        pal.label,
        pal.chip,
        pal.coast,
    );

    // Scale bar, bottom right: a round number of kilometres that fits the canvas.
    let km_per_px = view.km_per_px().max(1e-6);
    let mut km: f64 = 100.0;
    while km / km_per_px > rect.width() as f64 * 0.32 && km > 10.0 {
        km /= 2.0;
    }
    let len = (km / km_per_px) as f32;
    let y = vis.bottom() - 14.0;
    let x0 = crate::rtl::pick(vis.left() + 12.0, vis.right() - len - 12.0);
    let bar = Stroke::new(1.0, pal.label);
    p.line_segment([pos2(x0, y), pos2(x0 + len, y)], bar);
    p.line_segment([pos2(x0, y - 3.0), pos2(x0, y + 3.0)], bar);
    p.line_segment([pos2(x0 + len, y - 3.0), pos2(x0 + len, y + 3.0)], bar);
    p.text(pos2(x0 + len / 2.0, y - 4.0), Align2::CENTER_BOTTOM, tlf!("{km} km", km = format!("{km:.0}")), FontId::proportional(LABEL_SIZE), pal.label);

    // The distance card, bottom right: the length of the journey and the plane's place on it.
    if st.route.len() >= 2 {
        let total: f64 = st.route.windows(2).map(|w| haversine(w[0], w[1])).sum();
        // The card shrinks with the canvas instead of hanging off it: a short canvas gets a
        // shorter card and smaller type, and the label never sits under the card's top edge.
        let cw = 118.0_f32.min(vis.width() - 24.0).max(64.0);
        let ch = 54.0_f32.min(vis.height() - 24.0).max(30.0);
        let card = Rect::from_min_size(pos2(crate::rtl::pick(vis.right() - cw - 12.0, vis.left() + 12.0), vis.bottom() - ch - 12.0), vec2(cw, ch));
        let pad = (ch * 0.20).clamp(5.0, 11.0);
        let label_size = (ch * 0.17).clamp(7.0, 9.0);
        let value_size = (ch * 0.29).clamp(11.0, 15.0);
        p.rect_filled(card, 5.0, pal.chip);
        p.rect_stroke(card, 5.0, Stroke::new(1.0, pal.coast), StrokeKind::Inside);
        p.rect_filled(Rect::from_min_size(crate::rtl::pick(card.min, pos2(card.max.x - 3.0, card.min.y)), vec2(3.0, card.height())), 0.0, t.accent);
        p.text(
            crate::rtl::pick(card.left_top() + vec2(pad + 2.0, pad), card.right_top() + vec2(-pad - 2.0, pad)),
            crate::rtl::pick(Align2::LEFT_TOP, Align2::RIGHT_TOP),
            tl!("Distance"),
            FontId::proportional(label_size),
            pal.label,
        );
        p.text(
            crate::rtl::pick(card.left_bottom() + vec2(pad + 2.0, -pad * 0.8), card.right_bottom() + vec2(-pad - 2.0, -pad * 0.8)),
            crate::rtl::pick(Align2::LEFT_BOTTOM, Align2::RIGHT_BOTTOM),
            tlf!("{km} km", km = format!("{total:.0}")),
            FontId::proportional(value_size),
            pal.label,
        );
    }
}

/// The distance between two points, in kilometres.
fn haversine(a: [f64; 2], b: [f64; 2]) -> f64 {
    let r = 6371.0;
    let (lat1, lat2) = (a[1].to_radians(), b[1].to_radians());
    let dlat = lat2 - lat1;
    let dlon = (b[0] - a[0]).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * r * h.sqrt().asin()
}

/// The nearest city within `within` degrees, for the marker's snap.
fn nearest_city(at: [f64; 2], within: f64) -> Option<usize> {
    CITIES
        .iter()
        .enumerate()
        .map(|(i, c)| (i, ((c.lon - at[0]).powi(2) + (c.lat - at[1]).powi(2)).sqrt()))
        .filter(|(_, d)| *d <= within)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// A coordinate pair typed into the search: "30.0519, 31.2480", the order the readout prints,
/// or the other way round when the first number cannot be a latitude. Degrees may end in N, S, E
/// or W, and the comma is optional.
fn parse_coords(query: &str) -> Option<[f64; 2]> {
    let cleaned = query.replace(',', " ");
    let tokens: Vec<&str> =
        cleaned.split_whitespace().map(|t| t.trim_end_matches(['N', 'S', 'E', 'W', 'n', 's', 'e', 'w'])).filter(|t| !t.is_empty()).collect();
    if tokens.len() != 2 {
        return None;
    }
    let a: f64 = tokens[0].parse().ok()?;
    let b: f64 = tokens[1].parse().ok()?;
    let (lat, lon) = if a.abs() > 90.0 && b.abs() <= 90.0 { (b, a) } else { (a, b) };
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some([lon, lat])
}

/// The cities the search shows for a query: the English name or the name the interface draws.
fn matching(query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    CITIES
        .iter()
        .enumerate()
        .filter(|(_, c)| q.is_empty() || c.name.to_lowercase().contains(&q) || crate::i18n::t(c.name).contains(&q))
        .map(|(i, _)| i)
        .take(5)
        .collect()
}

impl MapState {
    /// Put the marker where the user clicked, on the nearest city when snapping is on.
    fn place_marker(&mut self, at: [f64; 2]) {
        self.marker = at;
        if self.snap_to_city
            && let Some(i) = nearest_city(at, 0.5)
        {
            self.marker = [CITIES[i].lon, CITIES[i].lat];
            self.marker_name = CITIES[i].name.to_string();
            self.selected = Some(i);
            return;
        }
        self.marker_name = format!("{:.4}, {:.4}", at[1], at[0]);
    }

    /// Show a keyframe: its centre and zoom become the view.
    fn apply_key(&mut self, i: usize) {
        if let Some(k) = self.keyframes.get(i) {
            self.center = k.center;
            self.zoom = k.zoom;
            self.arc_progress = k.arc;
            self.active_key = i;
        }
    }

    /// Store the current view into the active keyframe.
    fn store_key(&mut self) {
        if let Some(k) = self.keyframes.get_mut(self.active_key) {
            k.center = self.center;
            k.zoom = self.zoom;
            k.arc = self.arc_progress;
        }
    }
}

/// Add a route point at `at` when the pointer has travelled far enough from the last one, so a
/// stroke draws a line instead of a pile of points. Returns whether a point was added.
fn route_point_at(st: &mut MapState, view: &View, at: egui::Pos2) -> bool {
    let ll = view.to_lonlat(at);
    if let Some(last) = st.route.last()
        && view.to_screen(last[0], last[1]).distance(at) < DRAG_STEP_PX
    {
        return false;
    }
    st.route.push(ll);
    true
}

/// One section of the panel: the recessed card the design puts every group of controls in.
fn card(ui: &mut Ui, t: &Tokens, title: &str, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(t.field_bg).stroke(Stroke::new(1.0, t.separator)).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::same(8)).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
            ui.label(RichText::new(title).size(11.0).strong().color(t.text_dim));
            add(ui);
        },
    );
}

/// A chip that reads as chosen without relying on colour alone: the chosen one is bold as well as
/// filled (#395).
fn chip_label(ui: &mut Ui, on: bool, label: &str) -> egui::Response {
    let text = RichText::new(label.to_owned()).size(10.5);
    ui.selectable_label(on, if on { text.strong() } else { text })
}

pub fn show(app: &mut FilmcraftApp, ui: &mut Ui, rect: Rect) {
    let t = app.tokens;
    let body = rect.shrink(PAD);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt("map-panel"));
    inner.spacing_mut().item_spacing = vec2(0.0, GAP);
    egui::ScrollArea::vertical().id_salt("map-panel-scroll").auto_shrink([false, false]).show(&mut inner, |ui| {
        canvas(app, ui, &t);
        if !app.ui.map.status.is_empty() {
            ui.add(egui::Label::new(RichText::new(app.ui.map.status.clone()).size(10.0).color(t.text_dim)).wrap());
        }
        search(app, ui, &t);
        marker(app, ui, &t);
        route(app, ui, &t);
        style(app, ui, &t);
        animation(app, ui, &t);
        footer(app, ui, &t);
    });
}

/// The map itself, with the zoom, locate and readout overlays.
fn canvas(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    let w = ui.available_width();
    // A share of what the panel has, not a fixed height: the cards under the map have to stay
    // reachable in a short column, and the map still has to be big enough to read.
    let h = (w * 0.66).min(ui.available_height() * 0.44).max(CANVAS_MIN_H * 0.7);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
    {
        let st = &mut app.ui.map;
        let view = View::new(rect, st);
        // While the route is being drawn a drag traces it, and the right button still pans so the
        // user can reach the rest of the map without leaving the mode.
        let tracing = st.drawing_route && !resp.dragged_by(egui::PointerButton::Secondary);
        if resp.dragged() && !tracing {
            let d = resp.drag_delta();
            let ppd = view.ppd();
            st.center[0] = (st.center[0] - d.x as f64 / ppd).clamp(24.0, 38.0);
            st.center[1] = (st.center[1] + d.y as f64 / ppd).clamp(21.0, 32.5);
            st.store_key();
        }
        if tracing
            && (resp.drag_started() || resp.dragged())
            && let Some(p) = resp.interact_pointer_pos()
        {
            let view = View::new(rect, st);
            if route_point_at(st, &view, p) {
                st.status = tlf!("Route point added · {n} points", n = st.route.len());
            }
        }
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.5 {
                st.zoom = (st.zoom + scroll * 0.004).clamp(MIN_ZOOM, MAX_ZOOM);
                st.store_key();
            }
        }
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let ll = View::new(rect, st).to_lonlat(p);
            if st.drawing_route {
                st.route.push(ll);
            } else {
                st.place_marker(ll);
            }
        }
        let view = View::new(rect, st);
        paint_map(&ui.painter_at(rect), rect, st, &view, t, true);
        ui.painter_at(rect).rect_stroke(rect, 4.0, Stroke::new(1.0, t.separator), StrokeKind::Inside);
    }
    app.auto.add("map.canvas", rect, "Map canvas");

    // Zoom and locate, down the left edge as in the design. They sit on a child of the canvas, not
    // on the panel's own ui: `put` moves the column's cursor to the widget it placed, so placing
    // them directly left every control below the map starting inside the canvas.
    let mut overlay = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    let size = vec2(26.0, 26.0);
    let x = rect.left() + 8.0;
    let mut y = rect.center().y - 44.0;
    for (id, label, tip) in [("map.zoom.in", "+", "Zoom in"), ("map.zoom.out", "−", "Zoom out"), ("map.locate", "⌖", "Centre on the marker")] {
        let r = Rect::from_min_size(pos2(x, y), size);
        let b = overlay.put(r, egui::Button::new(RichText::new(label).size(13.0)).corner_radius(CornerRadius::same(4)).fill(t.field_bg));
        app.auto.add(id, b.rect, tip);
        if b.clicked() {
            let st = &mut app.ui.map;
            match id {
                "map.zoom.in" => st.zoom = (st.zoom + 0.4).clamp(MIN_ZOOM, MAX_ZOOM),
                "map.zoom.out" => st.zoom = (st.zoom - 0.4).clamp(MIN_ZOOM, MAX_ZOOM),
                _ => st.center = st.marker,
            }
            st.store_key();
        }
        y += size.y + 4.0;
    }
}

/// The city search and the coordinates readout under the canvas.
fn search(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    let resp = {
        let st = &mut app.ui.map;
        ui.add(
            egui::TextEdit::singleline(&mut st.query)
                .hint_text(tl!("Search a city or coordinates"))
                .align(crate::rtl::pick(Align2::LEFT_CENTER, Align2::RIGHT_CENTER))
                .desired_width(f32::INFINITY),
        )
    };
    app.auto.add_response("map.search", &resp, "Search a city or coordinates");

    let at = parse_coords(&app.ui.map.query);
    let found = if at.is_some() { Vec::new() } else { matching(&app.ui.map.query) };
    if let Some([lon, lat]) = at {
        let text = format!("{lat:.4}, {lon:.4}");
        let r = ui.selectable_label(false, RichText::new(text.clone()).size(10.0));
        app.auto.add("map.result.coords", r.rect, "Coordinates");
        if r.clicked() {
            let st = &mut app.ui.map;
            st.selected = None;
            st.center = [lon, lat];
            st.marker = [lon, lat];
            st.marker_visible = true;
            st.marker_name = text;
            st.store_key();
        }
    } else if found.is_empty() {
        ui.label(RichText::new(tl!("No city matches that search.")).size(10.0).color(t.text_faint));
    }
    for &i in &found {
        let c = &CITIES[i];
        let text = format!("{} · {} · {:.4} N, {:.4} E", crate::i18n::t(c.name), c.name, c.lat, c.lon);
        let on = app.ui.map.selected == Some(i);
        let r = ui.selectable_label(on, RichText::new(text).size(10.0));
        app.auto.add(&format!("map.result.{i}"), r.rect, c.name);
        if r.clicked() {
            let st = &mut app.ui.map;
            st.selected = Some(i);
            st.center = [c.lon, c.lat];
            st.marker = [c.lon, c.lat];
            st.marker_name = c.name.to_string();
            st.store_key();
        }
    }

    crate::rtl::row_centered(ui, |ui| {
        ui.label(RichText::new(tl!("Coordinates")).size(10.5).color(t.text_dim));
        ui.with_layout(crate::rtl::pick(egui::Layout::right_to_left(egui::Align::Center), egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            let m = app.ui.map.marker;
            ui.label(RichText::new(format!("{:.4}, {:.4}", m[1], m[0])).size(10.5).color(t.text));
        });
    });
}

/// The marker: where it is, what it is called, and whether it snaps to a city.
fn marker(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    card(ui, t, tl!("Marker"), |ui| {
        ui.label(RichText::new(tl!("Drag on the map to move it")).size(10.0).color(t.text_faint));
        crate::rtl::row_centered(ui, |ui| {
            ui.label(RichText::new(tl!("Latitude")).size(10.5).color(t.text_dim));
            let r = ui.add(egui::DragValue::new(&mut app.ui.map.marker[1]).speed(0.001).range(-90.0..=90.0).max_decimals(4));
            app.auto.add_response("map.marker.latitude", &r, "Latitude");
            ui.label(RichText::new(tl!("Longitude")).size(10.5).color(t.text_dim));
            let r = ui.add(egui::DragValue::new(&mut app.ui.map.marker[0]).speed(0.001).range(-180.0..=180.0).max_decimals(4));
            app.auto.add_response("map.marker.longitude", &r, "Longitude");
        });
        crate::rtl::row_centered(ui, |ui| {
            let snap = ui.checkbox(&mut app.ui.map.snap_to_city, tl!("Snap to the nearest city"));
            app.auto.add("map.marker.snap", snap.rect, "Snap to the nearest city");
            ui.label(RichText::new(tl!("Name")).size(10.5).color(t.text_dim));
            let r = ui.add(
                egui::TextEdit::singleline(&mut app.ui.map.marker_name).align(crate::rtl::pick(Align2::LEFT_CENTER, Align2::RIGHT_CENTER)).desired_width(90.0),
            );
            app.auto.add_response("map.marker.name", &r, "Marker name");
        });
        crate::rtl::row_centered(ui, |ui| {
            let remove = ui.add(egui::Button::new(RichText::new(tl!("Remove")).size(10.5)).min_size(vec2(0.0, 26.0)));
            app.auto.add("map.marker.remove", remove.rect, "Remove marker");
            if remove.clicked() {
                app.ui.map.marker_visible = false;
                app.ui.map.status = tl!("Marker removed").to_string();
            }
            let add = ui.add(
                egui::Button::new(RichText::new(tl!("Add marker")).size(10.5).strong().color(Color32::WHITE))
                    .fill(t.accent)
                    .corner_radius(CornerRadius::same(4))
                    .min_size(vec2(0.0, 26.0)),
            );
            app.auto.add("map.marker.add", add.rect, "Add marker");
            if add.clicked() {
                let st = &mut app.ui.map;
                st.marker_visible = true;
                if st.marker_name.trim().is_empty()
                    && let Some(i) = nearest_city(st.marker, 0.5)
                {
                    st.marker_name = CITIES[i].name.to_string();
                }
                let name = st.marker_name.clone();
                st.status = tlf!("Marker at {name}", name = if name.is_empty() { format!("{:.4}, {:.4}", st.marker[1], st.marker[0]) } else { name });
            }
        });
    });
}

/// The route: its points, its length, and how it is drawn.
fn route(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    let km: f64 = app.ui.map.route.windows(2).map(|w| haversine(w[0], w[1])).sum();
    let n = app.ui.map.route.len();
    card(ui, t, tl!("Route"), |ui| {
        ui.label(RichText::new(tlf!("{n} points · {km} km", n = n, km = format!("{km:.0}"))).size(10.0).color(t.text_faint));
        crate::rtl::row_centered(ui, |ui| {
            let drawing = app.ui.map.drawing_route;
            let draw = ui.add(
                egui::Button::new(RichText::new(tl!("Draw route")).size(10.5).strong().color(Color32::WHITE))
                    .fill(if drawing { t.accent } else { t.pill_active_bg })
                    .corner_radius(CornerRadius::same(4))
                    .min_size(vec2(0.0, 26.0)),
            );
            app.auto.add("map.route.draw", draw.rect, "Draw route");
            if draw.clicked() {
                app.ui.map.drawing_route = !drawing;
            }
            let point = ui.add(egui::Button::new(RichText::new(tl!("Add point")).size(10.5)).min_size(vec2(0.0, 26.0)));
            app.auto.add("map.route.point", point.rect, "Add point");
            if point.clicked() {
                let st = &mut app.ui.map;
                st.route.push(st.marker);
            }
            let clear = ui.add(egui::Button::new(RichText::new(tl!("Clear")).size(10.5)).min_size(vec2(0.0, 26.0)));
            app.auto.add("map.route.clear", clear.rect, "Clear route");
            if clear.clicked() {
                let st = &mut app.ui.map;
                st.route.clear();
                st.drawing_route = false;
            }
        });
        crate::rtl::row_centered(ui, |ui| {
            ui.label(RichText::new(tl!("Width")).size(10.5).color(t.text_dim));
            let w = ui.add(egui::DragValue::new(&mut app.ui.map.route_width).speed(0.1).range(0.5..=8.0).suffix(" px").max_decimals(1));
            app.auto.add_response("map.route.width", &w, "Route width");
            ui.label(RichText::new(tl!("Colour")).size(10.5).color(t.text_dim));
            for (i, (name, color)) in ROUTE_COLORS.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
                let on = app.ui.map.route_color == i;
                ui.painter().circle_filled(r.center(), 7.0, *color);
                if on {
                    ui.painter().circle_stroke(r.center(), 8.0, Stroke::new(1.5, t.text));
                }
                app.auto.add(&format!("map.route.color.{i}"), r, name);
                if resp.clicked() {
                    app.ui.map.route_color = i;
                }
            }
        });
        crate::rtl::row_centered(ui, |ui| {
            let d = ui.checkbox(&mut app.ui.map.route_dashed, tl!("Dashed"));
            app.auto.add("map.route.dashed", d.rect, "Dashed route");
            let a = ui.checkbox(&mut app.ui.map.route_arrow, tl!("Arrow"));
            app.auto.add("map.route.arrow", a.rect, "Route arrow");
            let arc = ui.checkbox(&mut app.ui.map.arc, tl!("Flight arc"));
            app.auto.add("map.route.arc", arc.rect, "Flight arc");
        });
        crate::rtl::row_centered(ui, |ui| {
            let stop = ui.checkbox(&mut app.ui.map.arc_stop, tl!("Stop at the end"));
            app.auto.add("map.route.arc.stop", stop.rect, "Stop at the end");
        });
        crate::rtl::row_centered(ui, |ui| {
            ui.label(RichText::new(tl!("Plane")).size(10.5).color(t.text_dim));
            let mut pct = app.ui.map.arc_progress * 100.0;
            let r = ui.add(egui::DragValue::new(&mut pct).speed(0.5).range(0.0..=100.0).suffix(" %").max_decimals(0));
            app.auto.add_response("map.route.progress", &r, "Plane progress");
            if r.changed() {
                app.ui.map.arc_progress = (pct / 100.0).clamp(0.0, 1.0);
                app.ui.map.store_key();
            }
        });
    });
}

/// The map's own style: projection, theme and layers. All three are drawn from the same geometry,
/// so the thumbnails are the real thing rather than pictures of it.
fn style(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    card(ui, t, tl!("Map style"), |ui| {
        ui.label(RichText::new(tl!("Embedded data, no internet")).size(10.0).color(t.text_faint));
        crate::rtl::row_centered(ui, |ui| {
            ui.label(RichText::new(tl!("Country")).size(10.5).color(t.text_dim));
            let r = ui.add(
                egui::TextEdit::singleline(&mut app.ui.map.featured)
                    .hint_text(tl!("Any country, by name"))
                    .align(crate::rtl::pick(Align2::LEFT_CENTER, Align2::RIGHT_CENTER))
                    .desired_width(150.0),
            );
            app.auto.add_response("map.country", &r, tl!("Any country, by name"));
        });
        crate::rtl::row_wrapped(ui, |ui| {
            ui.label(RichText::new(tl!("Projection")).size(10.5).color(t.text_dim));
            for p in Projection::ALL {
                let r = chip_label(ui, app.ui.map.projection == p, crate::i18n::t(p.title()));
                app.auto.add(&format!("map.style.projection.{}", p.id()), r.rect, p.title());
                if r.clicked() {
                    app.ui.map.projection = p;
                }
            }
        });
        crate::rtl::row_centered(ui, |ui| {
            ui.label(RichText::new(tl!("Theme")).size(10.5).color(t.text_dim));
            let w = ui.available_width();
            let tw = ((w - 12.0) / MapTheme::ALL.len() as f32).max(36.0);
            for theme in MapTheme::ALL {
                let (r, resp) = ui.allocate_exact_size(vec2(tw, 46.0), Sense::click());
                let mut preview = app.ui.map.clone();
                preview.theme = theme;
                preview.show_labels = false;
                let view = View::new(r, &preview);
                paint_map(&ui.painter_at(r), r, &preview, &view, t, false);
                if app.ui.map.theme == theme {
                    ui.painter_at(r).rect_stroke(r, 3.0, Stroke::new(1.5, t.accent), StrokeKind::Inside);
                }
                app.auto.add(&format!("map.style.theme.{}", theme.id()), r, theme.title());
                if resp.clicked() {
                    app.ui.map.theme = theme;
                }
            }
        });
        crate::rtl::row_wrapped(ui, |ui| {
            ui.label(RichText::new(tl!("Layers")).size(10.5).color(t.text_dim));
            let w = ui.checkbox(&mut app.ui.map.show_water, tl!("Water"));
            app.auto.add("map.layer.water", w.rect, "Water layer");
            let l = ui.checkbox(&mut app.ui.map.show_labels, tl!("Labels"));
            app.auto.add("map.layer.labels", l.rect, "Labels layer");
            let b = ui.checkbox(&mut app.ui.map.show_borders, tl!("Borders"));
            app.auto.add("map.layer.borders", b.rect, "Borders layer");
        });
    });
}

/// The four keyframes, each a thumbnail of the real view, and the view of the chosen one.
fn animation(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    let times: Vec<String> = app.ui.map.keyframes.iter().map(Keyframe::timecode).collect();
    card(ui, t, tl!("Animation"), |ui| {
        ui.label(RichText::new(tlf!("Keyframes at {times}", times = times.join(" · "))).size(10.0).color(t.text_faint));
        crate::rtl::row_centered(ui, |ui| {
            ui.label(RichText::new(tl!("Centre")).size(10.5).color(t.text_dim));
            let lon = ui.add(egui::DragValue::new(&mut app.ui.map.center[0]).speed(0.001).range(-180.0..=180.0).max_decimals(4));
            app.auto.add_response("map.anim.center.longitude", &lon, "Keyframe centre longitude");
            let lat = ui.add(egui::DragValue::new(&mut app.ui.map.center[1]).speed(0.001).range(-90.0..=90.0).max_decimals(4));
            app.auto.add_response("map.anim.center.latitude", &lat, "Keyframe centre latitude");
            if lon.changed() || lat.changed() {
                app.ui.map.store_key();
            }
            ui.label(RichText::new(tl!("Zoom")).size(10.5).color(t.text_dim));
            let z = ui.add(egui::DragValue::new(&mut app.ui.map.zoom).speed(0.05).range(MIN_ZOOM..=MAX_ZOOM).max_decimals(1));
            app.auto.add_response("map.anim.zoom", &z, "Keyframe zoom");
            if z.changed() {
                app.ui.map.store_key();
            }
        });
        let count = app.ui.map.keyframes.len();
        crate::rtl::row_centered(ui, |ui| {
            let prev = ui.add(egui::Button::new("◀").min_size(vec2(30.0, 22.0)));
            app.auto.add("map.anim.prev", prev.rect, "Previous keyframe");
            if prev.clicked() && count > 0 {
                let i = (app.ui.map.active_key + count - 1) % count;
                app.ui.map.apply_key(i);
            }
            let next = ui.add(egui::Button::new("▶").min_size(vec2(30.0, 22.0)));
            app.auto.add("map.anim.next", next.rect, "Next keyframe");
            if next.clicked() && count > 0 {
                let i = (app.ui.map.active_key + 1) % count;
                app.ui.map.apply_key(i);
            }
            if let Some(k) = app.ui.map.keyframes.get(app.ui.map.active_key) {
                ui.label(RichText::new(k.timecode()).size(10.5).color(t.text));
            }
        });
        crate::rtl::row_centered(ui, |ui| {
            let w = ui.available_width();
            let tw = ((w - 18.0) / 4.0).max(30.0);
            for (i, k) in app.ui.map.keyframes.clone().into_iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(tw, 44.0), Sense::click());
                let mut preview = app.ui.map.clone();
                preview.center = k.center;
                preview.zoom = k.zoom;
                preview.show_labels = false;
                let view = View::new(r, &preview);
                paint_map(&ui.painter_at(r), r, &preview, &view, t, false);
                if app.ui.map.active_key == i {
                    ui.painter_at(r).rect_stroke(r, 3.0, Stroke::new(1.5, t.accent), StrokeKind::Inside);
                }
                let tc = k.timecode();
                ui.painter().text(r.center_bottom() - vec2(0.0, 6.0), Align2::CENTER_CENTER, &tc, FontId::proportional(9.0), t.text);
                app.auto.add(&format!("map.anim.key.{i}"), r, &tc);
                if resp.clicked() {
                    app.ui.map.apply_key(i);
                }
            }
        });
    });
}

/// What the panel hands the map layer: the view, the marker, the route, the styles, the
/// keyframes, the labels in the interface's language and the theme's colours.
fn layer_params(app: &FilmcraftApp, t: &Tokens) -> serde_json::Value {
    use serde_json::json;
    let st = &app.ui.map;
    let pal = palette(st.theme, t);
    let rgba = |c: Color32| [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, c.a() as f32 / 255.0];
    let labels: Vec<serde_json::Value> =
        if st.show_labels { CITIES.iter().map(|c| json!({"text": crate::i18n::t(c.name), "at": [c.lon, c.lat]})).collect() } else { Vec::new() };
    let last = st.keyframes.len().saturating_sub(1);
    let keyframes: Vec<serde_json::Value> = st
        .keyframes
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let arc = Keyframe::plane_progress(k, i == last, st.arc_stop);
            json!({"at": k.at, "center": k.center, "zoom": k.zoom, "arc": arc})
        })
        .collect();
    json!({
        "center": st.center,
        "zoom": st.zoom,
        "projection": st.projection.id(),
        "marker": st.marker,
        "markerName": st.marker_name,
        "markerVisible": st.marker_visible,
        "water": st.show_water,
        "borders": st.show_borders,
        "route": st.route,
        "routeWidth": st.route_width,
        "routeDashed": st.route_dashed,
        "routeArrow": st.route_arrow,
        "featured": st.featured.trim(),
        "countryName": crate::i18n::t(if st.featured.trim().is_empty() { "Egypt" } else { st.featured.trim() }),
        "distanceTitle": tl!("Distance"),
        "glow": rgba(pal.glow),
        "arc": st.arc,
        "arcProgress": st.arc_progress,
        "arcStop": st.arc_stop,
        "routeColor": rgba(ROUTE_COLORS[st.route_color.min(ROUTE_COLORS.len() - 1)].1),
        "keyframes": keyframes,
        "labels": labels,
        "colors": {
            "sea": rgba(pal.sea),
            "land": rgba(pal.land),
            "coast": rgba(pal.coast),
            "nile": rgba(pal.nile),
            "label": rgba(pal.label),
            "chip": rgba(pal.chip),
            "landDim": rgba(pal.land_dim),
            "borderDim": rgba(pal.border_dim),
        },
    })
}

/// Reset, and the button that puts the map on the timeline.
fn footer(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    crate::rtl::row_centered(ui, |ui| {
        let reset = ui.add(egui::Button::new(RichText::new(tl!("Reset")).size(11.0)).min_size(vec2(78.0, 34.0)));
        app.auto.add("map.reset", reset.rect, "Reset the map");
        if reset.clicked() {
            let status = tl!("Map reset").to_string();
            app.ui.map = MapState::default();
            app.ui.map.status = status;
        }
        let w = ui.available_width();
        let can = app.session.active_sequence().is_some();
        let create = ui.add_enabled(
            can,
            egui::Button::new(RichText::new(tl!("Create map layer")).size(13.0).strong().color(Color32::WHITE))
                .fill(t.accent)
                .corner_radius(CornerRadius::same(6))
                .min_size(vec2(w, 34.0)),
        );
        app.auto.add("map.createLayer", create.rect, "Create map layer");
        if create.clicked() {
            let params = layer_params(app, t);
            match crate::menus::invoke(app, ui.ctx(), "map.createLayer", params) {
                Ok(_) => app.ui.map.status = tl!("Map layer added to the timeline").to_string(),
                Err(e) => app.ui.map.status = format!("{}: {e}", tl!("The map layer was not added")),
            }
        }
    });
    ui.label(RichText::new(tl!("The layer is placed at the playhead and animates through the four keyframes.")).size(10.0).color(t.text_faint));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(st: &MapState) -> (Rect, View) {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let v = View::new(rect, st);
        (rect, v)
    }

    #[test]
    fn coordinates_parse_in_the_order_the_readout_prints() {
        assert_eq!(parse_coords("30.0519, 31.2480"), Some([31.2480, 30.0519]));
        assert_eq!(parse_coords("30.0519 31.2480"), Some([31.2480, 30.0519]));
        assert_eq!(parse_coords("30.0519N, 31.2480E"), Some([31.2480, 30.0519]));
        // A first number that cannot be a latitude is read as the longitude.
        assert_eq!(parse_coords("120.5, 30.0"), Some([120.5, 30.0]));
        assert_eq!(parse_coords("  "), None);
        assert_eq!(parse_coords("Cairo"), None);
        assert_eq!(parse_coords("30.05, 31.24, 5"), None);
        assert_eq!(parse_coords("95, 95"), None, "neither number can be a latitude");
    }

    #[test]
    fn a_removed_marker_keeps_its_place_so_add_puts_it_back() {
        let mut st = MapState::default();
        assert!(st.marker_visible);
        let kept = st.marker;
        st.marker_visible = false;
        st.marker_visible = true;
        assert_eq!(st.marker, kept, "Remove hides the pin without moving it");
    }

    #[test]
    fn a_dragged_stroke_adds_a_point_only_after_the_pointer_moves() {
        let mut st = MapState { route: Vec::new(), ..MapState::default() };
        let (_, v) = view(&st);
        let start = pos2(120.0, 140.0);
        assert!(route_point_at(&mut st, &v, start), "the stroke starts with a point");
        assert_eq!(st.route.len(), 1);
        assert!(!route_point_at(&mut st, &v, start + vec2(2.0, 1.0)), "a 2 px wobble adds nothing");
        assert_eq!(st.route.len(), 1);
        assert!(route_point_at(&mut st, &v, start + vec2(40.0, 10.0)), "a real move adds the next point");
        assert_eq!(st.route.len(), 2);
        let (_, v2) = view(&st);
        let back = v2.to_screen(st.route[1][0], st.route[1][1]);
        assert!((back.x - (start.x + 40.0)).abs() < 1.0 && (back.y - (start.y + 10.0)).abs() < 1.0, "the point sits where the pointer was");
    }

    #[test]
    fn a_stroke_keeps_the_route_it_already_had() {
        let mut st = MapState::default();
        let before = st.route.clone();
        let (_, v) = view(&st);
        route_point_at(&mut st, &v, pos2(200.0, 200.0));
        assert_eq!(st.route.len(), before.len() + 1, "drawing extends the route, it never replaces it");
        assert_eq!(&st.route[..before.len()], before.as_slice());
    }
}
