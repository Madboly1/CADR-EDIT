//! The offline map of Egypt: the embedded geometry, the projection and the view math.
//!
//! One copy of the map, shared by the Map panel that shows it and the map layer that renders it,
//! so the clip on the timeline is the same country the panel draws. Nothing here touches the
//! network: the coast, Sinai, the Nile and its two delta branches, Lake Nasser and the cities are
//! embedded, which is what makes the map look the same on every machine and cost no key.

use serde::{Deserialize, Serialize};

/// The zoom at which the whole country fits the view width: the design's 6.4.
pub const FIT_ZOOM: f32 = 6.4;
/// Degrees of longitude the view shows at [`FIT_ZOOM`].
pub const FIT_SPAN_DEG: f64 = 14.0;
/// Degrees of latitude (Mercator northings, 22°..31.6°N) the view shows at [`FIT_ZOOM`], so a
/// wide-short canvas fits the country by its height instead of cutting the south off.
pub const FIT_SPAN_LAT: f64 = 11.2;
pub const MIN_ZOOM: f32 = 4.0;
pub const MAX_ZOOM: f32 = 12.0;

/// Egypt west of Suez: (longitude, latitude), clockwise from Sallum on the Mediterranean.
pub const MAINLAND: &[(f64, f64)] = &[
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
pub const SINAI: &[(f64, f64)] = &[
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
pub const NILE: &[(f64, f64)] = &[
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
pub const LAKE_NASSER: &[(f64, f64)] = &[(32.90, 22.60), (32.95, 23.20), (32.88, 23.80), (32.90, 24.10)];

/// The delta: the Rosetta branch west, the Damietta branch east.
pub const NILE_BRANCHES: [&[(f64, f64)]; 2] = [
    &[(31.23, 31.05), (30.90, 31.30), (30.40, 31.45)],
    &[(31.23, 31.05), (31.50, 31.30), (31.80, 31.50)],
];

/// A city the search knows and the map labels. `name` is the English source the catalogs
/// translate, so an Arabic interface labels القاهرة.
pub struct City {
    pub name: &'static str,
    pub lon: f64,
    pub lat: f64,
}

pub const CITIES: &[City] = &[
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
    pub const ALL: [Projection; 2] = [Projection::Mercator, Projection::Equidistant];

    pub fn id(self) -> &'static str {
        match self {
            Projection::Mercator => "mercator",
            Projection::Equidistant => "equidistant",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == s)
    }

    pub fn title(self) -> &'static str {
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
    pub const ALL: [MapTheme; 3] = [MapTheme::Dark, MapTheme::Light, MapTheme::Schematic];

    pub fn id(self) -> &'static str {
        match self {
            MapTheme::Dark => "dark",
            MapTheme::Light => "light",
            MapTheme::Schematic => "schematic",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == s)
    }

    pub fn title(self) -> &'static str {
        match self {
            MapTheme::Dark => "Dark",
            MapTheme::Light => "Light",
            MapTheme::Schematic => "Schematic",
        }
    }
}

/// Mercator northing in degrees, so latitude and longitude share one scale.
pub fn mercator(lat: f64) -> f64 {
    let r = lat.clamp(-85.0, 85.0).to_radians();
    (std::f64::consts::FRAC_PI_4 + r / 2.0).tan().ln().to_degrees()
}

pub fn inverse_mercator(y: f64) -> f64 {
    let r = y.to_radians();
    (2.0 * r.exp().atan() - std::f64::consts::FRAC_PI_2).to_degrees()
}

/// One animation keyframe: where the map is looking at that moment of the clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    /// Seconds into the layer.
    pub at: f32,
    pub center: [f64; 2],
    pub zoom: f32,
}

impl Keyframe {
    pub fn timecode(&self) -> String {
        let s = self.at.round().max(0.0) as u32;
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// The map's view, turned into pixels: `width` × `height` is the canvas (or the sequence frame).
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub width: f32,
    pub height: f32,
    pub center: [f64; 2],
    pub zoom: f32,
    pub projection: Projection,
}

impl View {
    pub fn new(width: f32, height: f32, center: [f64; 2], zoom: f32, projection: Projection) -> Self {
        Self { width, height, center, zoom, projection }
    }

    /// The view of one keyframe, at this size.
    pub fn at_keyframe(k: &Keyframe, width: f32, height: f32, projection: Projection) -> Self {
        Self::new(width, height, k.center, k.zoom, projection)
    }

    /// Pixels per degree of longitude: the country fits the view at [`FIT_ZOOM`] - by whichever
    /// of width or height runs out first, so no canvas crops it - and every zoom step doubles the
    /// scale.
    pub fn ppd(&self) -> f64 {
        let by_width = self.width.max(1.0) as f64 / FIT_SPAN_DEG;
        let by_height = self.height.max(1.0) as f64 / FIT_SPAN_LAT;
        by_width.min(by_height) * 2f64.powf((self.zoom - FIT_ZOOM) as f64)
    }

    pub fn y_of(&self, lat: f64) -> f64 {
        match self.projection {
            Projection::Mercator => mercator(lat),
            Projection::Equidistant => lat,
        }
    }

    pub fn lat_of_y(&self, y: f64) -> f64 {
        match self.projection {
            Projection::Mercator => inverse_mercator(y),
            Projection::Equidistant => y,
        }
    }

    /// The middle of the view, in pixels.
    pub fn center_px(&self) -> [f64; 2] {
        [self.width as f64 / 2.0, self.height as f64 / 2.0]
    }

    /// Where (longitude, latitude) lands in the view, in pixels.
    pub fn to_px(&self, lon: f64, lat: f64) -> [f32; 2] {
        let ppd = self.ppd();
        let c = self.center_px();
        let x = c[0] + (lon - self.center[0]) * ppd;
        let y = c[1] - (self.y_of(lat) - self.y_of(self.center[1])) * ppd;
        [x as f32, y as f32]
    }

    /// The (longitude, latitude) under a pixel of the view.
    pub fn to_lonlat(&self, x: f32, y: f32) -> [f64; 2] {
        let ppd = self.ppd();
        let c = self.center_px();
        let lon = self.center[0] + (x as f64 - c[0]) / ppd;
        let lat = self.lat_of_y(self.y_of(self.center[1]) - (y as f64 - c[1]) / ppd);
        [lon, lat]
    }

    /// Kilometres one pixel covers, for the scale bar.
    pub fn km_per_px(&self) -> f64 {
        111.32 * self.center[1].to_radians().cos() / self.ppd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_centre_lands_in_the_middle_of_the_view() {
        let v = View::new(800.0, 400.0, [31.0, 29.0], FIT_ZOOM, Projection::Mercator);
        let p = v.to_px(31.0, 29.0);
        assert!((p[0] - 400.0).abs() < 0.01 && (p[1] - 200.0).abs() < 0.01, "{p:?}");
    }

    #[test]
    fn a_pixel_turns_back_into_its_longitude_and_latitude() {
        for projection in Projection::ALL {
            let v = View::new(1200.0, 700.0, [30.5, 27.5], 7.3, projection);
            for (lon, lat) in [(31.2480, 30.0519), (32.90, 24.10), (25.2, 31.5)] {
                let [x, y] = v.to_px(lon, lat);
                let [lo, la] = v.to_lonlat(x, y);
                assert!((lo - lon).abs() < 1e-6 && (la - lat).abs() < 1e-6, "{projection:?} {lon},{lat} -> {lo},{la}");
            }
        }
    }

    #[test]
    fn the_country_fits_the_view_at_fit_zoom() {
        for (w, h) in [(450.0f32, 200.0f32), (320.0, 90.0), (1280.0, 720.0)] {
            let v = View::new(w, h, [31.0, 27.0], FIT_ZOOM, Projection::Mercator);
            let ppd = v.ppd();
            assert!(11.9 * ppd <= w as f64 + 1e-6, "{w}x{h}: {ppd}");
            assert!((mercator(31.6) - mercator(22.0)) * ppd <= h as f64 + 1e-6, "{w}x{h}: {ppd}");
        }
    }

    #[test]
    fn zooming_in_doubles_the_scale() {
        let a = View::new(800.0, 400.0, [31.0, 29.0], 6.4, Projection::Mercator).ppd();
        let b = View::new(800.0, 400.0, [31.0, 29.0], 7.4, Projection::Mercator).ppd();
        assert!((b / a - 2.0).abs() < 1e-9);
    }

    #[test]
    fn every_theme_and_projection_round_trips_through_its_id() {
        for p in Projection::ALL {
            assert_eq!(Projection::from_id(p.id()), Some(p));
        }
        for t in MapTheme::ALL {
            assert_eq!(MapTheme::from_id(t.id()), Some(t));
        }
    }
}
