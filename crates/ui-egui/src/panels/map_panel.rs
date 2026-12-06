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

use crate::FilmcraftApp;
use crate::theme::Tokens;

/// The panel's inner margin.
const PAD: f32 = 12.0;
/// Gap between the cards.
const GAP: f32 = 8.0;
/// The canvas never gets shorter than this, so the map stays readable in a short panel.
const CANVAS_MIN_H: f32 = 230.0;
/// The zoom at which the whole country fits the canvas width: the design's 6.4.
const FIT_ZOOM: f32 = 6.4;
/// Degrees of longitude the canvas shows at [`FIT_ZOOM`].
const FIT_SPAN_DEG: f64 = 14.0;
const MIN_ZOOM: f32 = 4.0;
const MAX_ZOOM: f32 = 12.0;
/// A city label and the marker chip are drawn at this size.
const LABEL_SIZE: f32 = 10.0;

/// Egypt west of Suez: (longitude, latitude), clockwise from Sallum on the Mediterranean.
const MAINLAND: &[(f64, f64)] = &[
    (25.15, 31.60),
    (26.50, 31.35),
    (28.00, 30.95),
    (29.50, 31.05),
    (30.50, 31.40),
    (31.50, 31.55),
    (32.05, 31.25),
    (32.35, 31.27),
    (32.30, 30.60),
    (32.55, 29.95),
    (32.90, 29.00),
    (33.50, 28.20),
    (34.00, 27.50),
    (34.50, 26.50),
    (35.00, 25.50),
    (35.60, 24.50),
    (36.00, 23.90),
    (36.90, 22.00),
    (25.00, 22.00),
    (25.00, 25.00),
    (25.15, 29.00),
];

/// Sinai, across the canal and the two gulfs.
const SINAI: &[(f64, f64)] = &[
    (32.55, 29.95),
    (33.20, 28.50),
    (33.80, 27.90),
    (34.00, 27.70),
    (34.45, 28.10),
    (34.60, 28.90),
    (34.95, 29.50),
    (34.90, 30.00),
    (34.50, 30.50),
    (34.25, 31.10),
    (33.50, 31.10),
    (32.90, 31.20),
    (32.55, 31.20),
];

/// The Nile, Aswan to the delta apex at Cairo.
const NILE: &[(f64, f64)] = &[
    (32.90, 24.10),
    (32.85, 25.00),
    (32.70, 26.00),
    (32.60, 26.90),
    (32.40, 27.50),
    (31.90, 28.30),
    (31.50, 29.00),
    (31.25, 29.60),
    (31.00, 30.20),
    (31.20, 30.60),
    (31.05, 30.95),
    (31.23, 31.05),
];

/// Lake Nasser behind the High Dam.
const LAKE_NASSER: &[(f64, f64)] = &[(32.90, 22.60), (32.95, 23.20), (32.88, 23.80), (32.90, 24.10)];

/// The delta: the Rosetta branch west, the Damietta branch east.
const NILE_BRANCHES: [&[(f64, f64)]; 2] = [
    &[(31.23, 31.05), (30.90, 31.30), (30.40, 31.45)],
    &[(31.23, 31.05), (31.50, 31.30), (31.80, 31.50)],
];

/// A city the search knows and the map labels. `name` is the English source the catalogs
/// translate, so an Arabic interface labels القاهرة.
struct City {
    name: &'static str,
    lon: f64,
    lat: f64,
}

const CITIES: &[City] = &[
    City { name: "Cairo", lon: 31.2480, lat: 30.0519 },
    City { name: "Alexandria", lon: 29.9480, lat: 31.2020 },
    City { name: "Port Said", lon: 32.3019, lat: 31.2653 },
    City { name: "Ismailia", lon: 32.2715, lat: 30.5965 },
    City { name: "Suez", lon: 32.5498, lat: 29.9668 },
    City { name: "Luxor", lon: 32.6396, lat: 25.6872 },
    City { name: "Aswan", lon: 32.8998, lat: 24.0889 },
];

/// How the map turns latitude into a vertical position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Projection {
    #[default]
    Mercator,
    Equidistant,
}

impl Projection {
    const ALL: [Projection; 2] = [Projection::Mercator, Projection::Equidistant];

    fn id(self) -> &'static str {
        match self {
            Projection::Mercator => "mercator",
            Projection::Equidistant => "equidistant",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Projection::Mercator => "Mercator",
            Projection::Equidistant => "Equidistant",
        }
    }
}

/// The map's colouring. All three are drawn from the same geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MapTheme {
    #[default]
    Dark,
    Light,
    Schematic,
}

impl MapTheme {
    const ALL: [MapTheme; 3] = [MapTheme::Dark, MapTheme::Light, MapTheme::Schematic];

    fn id(self) -> &'static str {
        match self {
            MapTheme::Dark => "dark",
            MapTheme::Light => "light",
            MapTheme::Schematic => "schematic",
        }
    }

    fn title(self) -> &'static str {
        match self {
            MapTheme::Dark => "Dark",
            MapTheme::Light => "Light",
            MapTheme::Schematic => "Schematic",
        }
    }
}

/// One animation keyframe: where the map is looking at that moment of the sequence.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Keyframe {
    /// Seconds into the layer.
    pub at: f32,
    pub center: [f64; 2],
    pub zoom: f32,
}

impl Keyframe {
    fn timecode(&self) -> String {
        let s = self.at.round().max(0.0) as u32;
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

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
    pub snap_to_city: bool,
    /// A city picked from the search, kept highlighted in the list.
    pub selected: Option<usize>,
    /// The route's points, in order.
    pub route: Vec<[f64; 2]>,
    /// The next click on the canvas adds a route point instead of moving the marker.
    pub drawing_route: bool,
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
            snap_to_city: true,
            selected: Some(0),
            route: vec![[29.9480, 31.2020], [30.40, 30.90], [30.70, 30.60], [31.2480, 30.0519]],
            drawing_route: false,
            route_width: 2.0,
            route_dashed: true,
            route_arrow: true,
            route_color: 0,
            keyframes: vec![
                Keyframe { at: 0.0, center: [31.00, 29.00], zoom: 6.0 },
                Keyframe { at: 2.0, center: [31.10, 29.60], zoom: 6.2 },
                Keyframe { at: 4.0, center: [31.2480, 30.0519], zoom: 6.4 },
                Keyframe { at: 6.0, center: [30.60, 30.70], zoom: 6.8 },
            ],
            active_key: 2,
            status: String::new(),
        }
    }
}

/// Mercator northing in degrees, so latitude and longitude share one scale.
fn mercator(lat: f64) -> f64 {
    let r = lat.clamp(-85.0, 85.0).to_radians();
    (std::f64::consts::FRAC_PI_4 + r / 2.0).tan().ln().to_degrees()
}

fn inverse_mercator(y: f64) -> f64 {
    let r = y.to_radians();
    (2.0 * r.exp().atan() - std::f64::consts::FRAC_PI_2).to_degrees()
}

/// Where the map is looking: the canvas rect, the centre and the zoom, turned into pixels.
struct View {
    rect: Rect,
    center: [f64; 2],
    zoom: f32,
    projection: Projection,
}

impl View {
    fn new(rect: Rect, st: &MapState) -> Self {
        Self { rect, center: st.center, zoom: st.zoom, projection: st.projection }
    }

    /// Pixels per degree of longitude: the country fits the canvas at [`FIT_ZOOM`] and every
    /// zoom step doubles the scale.
    fn ppd(&self) -> f64 {
        (self.rect.width().max(1.0) as f64 / FIT_SPAN_DEG) * 2f64.powf((self.zoom - FIT_ZOOM) as f64)
    }

    fn y_of(&self, lat: f64) -> f64 {
        match self.projection {
            Projection::Mercator => mercator(lat),
            Projection::Equidistant => lat,
        }
    }

    fn to_screen(&self, lon: f64, lat: f64) -> egui::Pos2 {
        let ppd = self.ppd();
        let x = self.rect.center().x as f64 + (lon - self.center[0]) * ppd;
        let y = self.rect.center().y as f64 - (self.y_of(lat) - self.y_of(self.center[1])) * ppd;
        pos2(x as f32, y as f32)
    }

    fn to_lonlat(&self, p: egui::Pos2) -> [f64; 2] {
        let ppd = self.ppd();
        let lon = self.center[0] + (p.x as f64 - self.rect.center().x as f64) / ppd;
        let y = self.y_of(self.center[1]) - (p.y as f64 - self.rect.center().y as f64) / ppd;
        let lat = match self.projection {
            Projection::Mercator => inverse_mercator(y),
            Projection::Equidistant => y,
        };
        [lon, lat]
    }

    /// Kilometres one pixel covers, for the scale bar.
    fn km_per_px(&self) -> f64 {
        111.32 * self.center[1].to_radians().cos() / self.ppd()
    }
}

/// The colours one map theme draws with.
struct Palette {
    sea: Color32,
    land: Color32,
    coast: Color32,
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
            nile: Color32::from_rgb(0x5A, 0xA0, 0xDC),
            label: Color32::from_rgb(0xD6, 0xDE, 0xE8),
            chip: Color32::from_rgb(0x16, 0x1E, 0x2B),
        },
        MapTheme::Light => Palette {
            sea: Color32::from_rgb(0xC2, 0xD8, 0xEC),
            land: Color32::from_rgb(0xF0, 0xEA, 0xDA),
            coast: Color32::from_rgb(0x8C, 0x84, 0x70),
            nile: Color32::from_rgb(0x3D, 0x7F, 0xB0),
            label: Color32::from_rgb(0x2A, 0x2F, 0x38),
            chip: Color32::from_rgb(0xF4, 0xF6, 0xF8),
        },
        MapTheme::Schematic => Palette {
            sea: t.panel_bg,
            land: t.field_bg,
            coast: t.separator,
            nile: t.text_dim,
            label: t.text,
            chip: t.app_bg,
        },
    }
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
    let area: f32 = (0..pts.len()).map(|i| {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        a.x * b.y - b.x * a.y
    }).sum();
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

    for poly in [MAINLAND, SINAI] {
        let pts: Vec<egui::Pos2> = poly.iter().map(|&(lon, lat)| view.to_screen(lon, lat)).collect();
        fill_polygon(p, &pts, pal.land);
        if st.show_borders {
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
    }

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
    if rect.expand(40.0).contains(at) {
        p.circle_filled(pos2(at.x, at.y - 11.0), 6.5, t.accent);
        p.add(egui::Shape::convex_polygon(
            vec![pos2(at.x - 4.5, at.y - 8.0), pos2(at.x + 4.5, at.y - 8.0), pos2(at.x, at.y)],
            t.accent,
            Stroke::NONE,
        ));
        p.circle_filled(pos2(at.x, at.y - 11.0), 2.2, Color32::WHITE);
        if detail {
            chip(p, pos2(at.x, at.y + 9.0), Align2::CENTER_TOP, crate::i18n::t(&st.marker_name), pal.label, pal.chip, t.accent);
        }
    }

    if !detail {
        return;
    }
    chip(
        p,
        rect.left_top() + vec2(8.0, 8.0),
        Align2::LEFT_TOP,
        &tlf!("Zoom {level}", level = format!("{:.1}", st.zoom)),
        pal.label,
        pal.chip,
        pal.coast,
    );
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
    let y = rect.bottom() - 14.0;
    let x0 = rect.right() - 12.0 - len;
    let bar = Stroke::new(1.0, pal.label);
    p.line_segment([pos2(x0, y), pos2(x0 + len, y)], bar);
    p.line_segment([pos2(x0, y - 3.0), pos2(x0, y + 3.0)], bar);
    p.line_segment([pos2(x0 + len, y - 3.0), pos2(x0 + len, y + 3.0)], bar);
    p.text(pos2(x0 + len / 2.0, y - 4.0), Align2::CENTER_BOTTOM, tlf!("{km} km", km = format!("{km:.0}")), FontId::proportional(LABEL_SIZE), pal.label);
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
            self.active_key = i;
        }
    }

    /// Store the current view into the active keyframe.
    fn store_key(&mut self) {
        if let Some(k) = self.keyframes.get_mut(self.active_key) {
            k.center = self.center;
            k.zoom = self.zoom;
        }
    }
}

/// One section of the panel: the recessed card the design puts every group of controls in.
fn card(ui: &mut Ui, t: &Tokens, title: &str, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(t.field_bg)
        .stroke(Stroke::new(1.0, t.separator))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
            ui.label(RichText::new(title).size(11.0).strong().color(t.text_dim));
            add(ui);
        });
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
    let h = (w * 0.66).min(ui.available_height() * 0.52).max(CANVAS_MIN_H * 0.75);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
    {
        let st = &mut app.ui.map;
        let view = View::new(rect, st);
        if resp.dragged() {
            let d = resp.drag_delta();
            let ppd = view.ppd();
            st.center[0] = (st.center[0] - d.x as f64 / ppd).clamp(24.0, 38.0);
            st.center[1] = (st.center[1] + d.y as f64 / ppd).clamp(21.0, 32.5);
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

    // Zoom and locate, down the left edge as in the design.
    let size = vec2(26.0, 26.0);
    let x = rect.left() + 8.0;
    let mut y = rect.center().y - 44.0;
    for (id, label, tip) in [("map.zoom.in", "+", "Zoom in"), ("map.zoom.out", "−", "Zoom out"), ("map.locate", "⌖", "Centre on the marker")] {
        let r = Rect::from_min_size(pos2(x, y), size);
        let b = ui.put(r, egui::Button::new(RichText::new(label).size(13.0)).corner_radius(CornerRadius::same(4)).fill(t.field_bg));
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
                .desired_width(f32::INFINITY),
        )
    };
    app.auto.add_response("map.search", &resp, "Search a city or coordinates");

    let found = matching(&app.ui.map.query);
    if found.is_empty() {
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
        }
    }

    ui.horizontal(|ui| {
        ui.label(RichText::new(tl!("Coordinates")).size(10.5).color(t.text_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let m = app.ui.map.marker;
            ui.label(RichText::new(format!("{:.4}, {:.4}", m[1], m[0])).size(10.5).color(t.text));
        });
    });
}

/// The marker: where it is, what it is called, and whether it snaps to a city.
fn marker(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    card(ui, t, tl!("Marker"), |ui| {
        ui.label(RichText::new(tl!("Drag on the map to move it")).size(10.0).color(t.text_faint));
        ui.horizontal(|ui| {
            ui.label(RichText::new(tl!("Latitude")).size(10.5).color(t.text_dim));
            let r = ui.add(egui::DragValue::new(&mut app.ui.map.marker[1]).speed(0.001).range(-90.0..=90.0).max_decimals(4));
            app.auto.add_response("map.marker.latitude", &r, "Latitude");
            ui.label(RichText::new(tl!("Longitude")).size(10.5).color(t.text_dim));
            let r = ui.add(egui::DragValue::new(&mut app.ui.map.marker[0]).speed(0.001).range(-180.0..=180.0).max_decimals(4));
            app.auto.add_response("map.marker.longitude", &r, "Longitude");
        });
        ui.horizontal(|ui| {
            let snap = ui.checkbox(&mut app.ui.map.snap_to_city, tl!("Snap to the nearest city"));
            app.auto.add("map.marker.snap", snap.rect, "Snap to the nearest city");
            ui.label(RichText::new(tl!("Name")).size(10.5).color(t.text_dim));
            let r = ui.add(egui::TextEdit::singleline(&mut app.ui.map.marker_name).desired_width(90.0));
            app.auto.add_response("map.marker.name", &r, "Marker name");
        });
        ui.horizontal(|ui| {
            let remove = ui.add(egui::Button::new(RichText::new(tl!("Remove")).size(10.5)).min_size(vec2(0.0, 26.0)));
            app.auto.add("map.marker.remove", remove.rect, "Remove marker");
            if remove.clicked() {
                app.ui.map.marker_name.clear();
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
                let name = st.marker_name.clone();
                st.status = tlf!("Marker at {name}", name = if name.is_empty() { tl!("the centre").to_string() } else { name });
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
        ui.horizontal(|ui| {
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
        ui.horizontal(|ui| {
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
        ui.horizontal(|ui| {
            let d = ui.checkbox(&mut app.ui.map.route_dashed, tl!("Dashed"));
            app.auto.add("map.route.dashed", d.rect, "Dashed route");
            let a = ui.checkbox(&mut app.ui.map.route_arrow, tl!("Arrow"));
            app.auto.add("map.route.arrow", a.rect, "Route arrow");
        });
    });
}

/// The map's own style: projection, theme and layers. All three are drawn from the same geometry,
/// so the thumbnails are the real thing rather than pictures of it.
fn style(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    card(ui, t, tl!("Map style"), |ui| {
        ui.label(RichText::new(tl!("Embedded data, no internet")).size(10.0).color(t.text_faint));
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(tl!("Projection")).size(10.5).color(t.text_dim));
            for p in Projection::ALL {
                let r = chip_label(ui, app.ui.map.projection == p, crate::i18n::t(p.title()));
                app.auto.add(&format!("map.style.projection.{}", p.id()), r.rect, p.title());
                if r.clicked() {
                    app.ui.map.projection = p;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(tl!("Theme")).size(10.5).color(t.text_dim));
            let w = ui.available_width();
            let tw = ((w - 12.0) / 3.0).max(40.0);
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
        ui.horizontal_wrapped(|ui| {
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
        ui.horizontal(|ui| {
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
        ui.horizontal(|ui| {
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
        ui.horizontal(|ui| {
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

/// Reset, and the button that will put the map on the timeline.
fn footer(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    ui.horizontal(|ui| {
        let reset = ui.add(egui::Button::new(RichText::new(tl!("Reset")).size(11.0)).min_size(vec2(78.0, 34.0)));
        app.auto.add("map.reset", reset.rect, "Reset the map");
        if reset.clicked() {
            let status = tl!("Map reset").to_string();
            app.ui.map = MapState::default();
            app.ui.map.status = status;
        }
        let w = ui.available_width();
        let create = ui.add_enabled(
            false,
            egui::Button::new(RichText::new(tl!("Create map layer")).size(13.0).strong().color(Color32::WHITE))
                .fill(t.accent)
                .corner_radius(CornerRadius::same(6))
                .min_size(vec2(w, 34.0)),
        );
        app.auto.add("map.createLayer", create.rect, "Create map layer");
    });
    ui.label(
        RichText::new(tl!("The layer needs the map renderer, which is not built yet."))
            .size(10.0)
            .color(t.text_faint),
    );
}
