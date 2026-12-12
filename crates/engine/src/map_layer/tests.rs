//! The map layer, from the command to the pixels: the clip lands at the playhead, it draws the
//! country, the Nile, the route and the marker in the theme's colours, the four keyframes move
//! the view, and the whole thing comes back after a save and a reload.

use serde_json::json;

use crate::Session;
use filmcraft_project::ClipId;
use filmcraft_time::Tick;

fn session() -> Session {
    let mut s = Session::default();
    s.execute("file.newSequence", json!({"name": "Map", "fps": 24, "width": 1280, "height": 720, "video": 2, "audio": 1})).unwrap();
    s
}

/// The panel's default state, as the panel hands it over.
fn panel_state() -> serde_json::Value {
    json!({
        "center": [31.2480, 30.0519],
        "zoom": 6.4,
        "projection": "mercator",
        "marker": [31.2480, 30.0519],
        "markerName": "Cairo",
        "route": [[29.9480, 31.2020], [30.40, 30.90], [30.70, 30.60], [31.2480, 30.0519]],
        "routeWidth": 2.0,
        "routeDashed": true,
        "routeArrow": true,
        "routeColor": [0.949, 0.420, 0.227, 1.0],
        "keyframes": [
            {"at": 0.0, "center": [31.2480, 30.0519], "zoom": 6.4},
            {"at": 2.0, "center": [31.0320, 30.2679], "zoom": 6.5},
            {"at": 4.0, "center": [30.8160, 30.4840], "zoom": 6.7},
            {"at": 6.0, "center": [30.60, 30.70], "zoom": 6.8}
        ],
        "labels": [
            {"text": "Cairo", "at": [31.2480, 30.0519]},
            {"text": "Alexandria", "at": [29.9480, 31.2020]},
            {"text": "Port Said", "at": [32.3019, 31.2653]},
            {"text": "Ismailia", "at": [32.2715, 30.5965]},
            {"text": "Suez", "at": [32.5498, 29.9668]},
            {"text": "Luxor", "at": [32.6396, 25.6872]},
            {"text": "Aswan", "at": [32.8998, 24.0889]}
        ],
        "colors": {
            "sea": [0.027, 0.047, 0.078, 1.0],
            "land": [0.235, 0.286, 0.376, 1.0],
            "coast": [0.541, 0.612, 0.729, 1.0],
            "nile": [0.353, 0.627, 0.863, 1.0],
            "label": [0.839, 0.871, 0.910, 1.0],
            "chip": [0.086, 0.118, 0.169, 1.0]
        }
    })
}

fn frame(s: &Session, t: Tick) -> filmcraft_render::Image {
    let provider = s.media.full_res_provider(s.project.clone(), s.services.clone());
    let opts = filmcraft_render::RenderOptions { scale: 1.0, ..Default::default() };
    filmcraft_render::render_sequence(&s.project, s.state.active_sequence.unwrap(), t, opts, &provider)
}

/// How many pixels of `img` are within `tol` of `want` (RGB, alpha ignored), compared in the space
/// the exporter writes: the frame is premultiplied linear light, so counting its raw floats against
/// display values counts nothing. `to_rgba8` is the conversion the export itself uses.
fn count(img: &filmcraft_render::Image, want: [f32; 4], tol: f32) -> usize {
    let rgba = img.to_rgba8();
    let mut n = 0;
    for i in (0..rgba.len()).step_by(4) {
        let r = rgba[i] as f32 / 255.0;
        let g = rgba[i + 1] as f32 / 255.0;
        let b = rgba[i + 2] as f32 / 255.0;
        if (r - want[0]).abs() < tol && (g - want[1]).abs() < tol && (b - want[2]).abs() < tol {
            n += 1;
        }
    }
    n
}

fn mean_diff(a: &filmcraft_render::Image, b: &filmcraft_render::Image) -> f32 {
    assert_eq!((a.w, a.h), (b.w, b.h));
    let mut sum = 0.0f32;
    for i in 0..a.px.len() {
        sum += (a.px[i] - b.px[i]).abs();
    }
    sum / a.px.len().max(1) as f32
}

#[test]
fn create_map_layer_puts_the_map_on_the_timeline_at_the_playhead() {
    let mut s = session();
    s.execute("playhead.set", json!({"frame": 24})).unwrap();
    let start = s.playhead();
    let r = s.execute("map.createLayer", panel_state()).unwrap();
    let clip = ClipId(r["clip"].as_u64().unwrap());
    let q = s.active_sequence().unwrap();
    let (tid, it) = q.find_item(clip).unwrap();
    assert_eq!(it.start, start, "the clip starts at the playhead");
    assert_eq!(it.name, "Map · Cairo");
    let track = q.video_tracks.iter().position(|t| t.id == tid).unwrap();
    assert_eq!(track, 0, "on V1 when nothing is under the playhead");
    assert_eq!(it.duration, q.settings.frame_rate.snap_nearest(Tick::from_seconds_f64(6.0)), "as long as the last keyframe");
    assert!(r["layers"].as_u64().unwrap() >= 10, "the sea, the land, the water, the route, the marker and the labels");
    assert_eq!(s.state.selection, vec![clip], "the new clip is selected, so it cuts like any clip");
    // every layer is a graphic layer, not an effect on the clip
    let layers = filmcraft_project::graphic::layer_indices(&it.effects).len();
    assert_eq!(layers as u64, r["layers"].as_u64().unwrap());
}

#[test]
fn the_clip_draws_the_country_the_nile_the_route_and_the_marker() {
    let mut s = session();
    let r = s.execute("map.createLayer", panel_state()).unwrap();
    let clip = ClipId(r["clip"].as_u64().unwrap());
    let start = s.active_sequence().unwrap().find_item(clip).unwrap().1.start;
    let img = frame(&s, start);
    // What the frame actually holds, so a failure here names the colours on screen instead of only
    // saying that the expected ones are missing.
    {
        let rgba = img.to_rgba8();
        let mut hist: std::collections::BTreeMap<[u8; 3], usize> = Default::default();
        for i in (0..rgba.len()).step_by(4) {
            let key = [rgba[i], rgba[i + 1], rgba[i + 2]];
            *hist.entry(key).or_default() += 1;
        }
        let mut top: Vec<([u8; 3], usize)> = hist.into_iter().collect();
        top.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let mut head = String::new();
        for (c, n) in top.iter().take(6) {
            head.push_str(&format!("{c:?}:{n} "));
        }
        let msg = format!("frame {}x{} top {}: {head}", img.w, img.h, top.len());
        eprintln!("{msg}");
    }
    dump_frame(&img);
    let sea = count(&img, [0.027, 0.047, 0.078, 1.0], 0.02);
    let land = count(&img, [0.235, 0.286, 0.376, 1.0], 0.02);
    let coast = count(&img, [0.541, 0.612, 0.729, 1.0], 0.03);
    // Every other country is drawn over the sea in the quiet fill, so the frame's coverage is
    // the water, the lit country and the dim neighbours around it.
    let dim_land = count(&img, [0.106, 0.141, 0.192, 1.0], 0.02);
    let dim_border = count(&img, [0.169, 0.212, 0.275, 1.0], 0.02);
    let nile = count(&img, [0.353, 0.627, 0.863, 1.0], 0.03);
    let route = count(&img, [0.949, 0.420, 0.227, 1.0], 0.03);
    let frame_px = img.w * img.h;
    // The first keyframe is the design's framing: the delta, the Mediterranean above it, the
    // country running off the bottom. What matters is that the sea and the land are both there and
    // that the map covers the frame rather than sitting in a corner of it.
    assert!(sea > 100_000, "the sea is drawn behind the country: {sea}");
    assert!(land > 100_000, "Egypt fills a large part of the frame: {land}");
    assert!(nile > 200, "the Nile is drawn: {nile} water pixels");
    assert!(route > 200, "the route is drawn: {route} route pixels");
    assert!(dim_land > 20_000, "the rest of the world is drawn, quiet: {dim_land} dim land pixels");
    let covered = sea + land + coast + dim_land + dim_border;
    assert!(covered > frame_px * 8 / 10, "the map covers the frame: {covered} of {frame_px}");

    // Point the same view out to sea and the water has to fill the frame: the sea layer is really
    // there, not just a background that happens to be dark.
    let mut offshore = panel_state();
    offshore["center"] = json!([31.6, 31.7]);
    // No keyframes, or the clip would open on the first one and this would be the Cairo view again.
    offshore["keyframes"] = json!([]);
    let mut off = session();
    let r2 = off.execute("map.createLayer", offshore).unwrap();
    let clip2 = ClipId(r2["clip"].as_u64().unwrap());
    let start2 = off.active_sequence().unwrap().find_item(clip2).unwrap().1.start;
    let sea_frame = frame(&off, start2);
    let sea2 = count(&sea_frame, [0.027, 0.047, 0.078, 1.0], 0.02);
    assert!(sea2 > 100_000, "out to sea the water fills the frame: {sea2}");
}

#[test]
fn the_four_keyframes_move_the_view() {
    let mut s = session();
    let r = s.execute("map.createLayer", panel_state()).unwrap();
    let clip = ClipId(r["clip"].as_u64().unwrap());
    let start = s.active_sequence().unwrap().find_item(clip).unwrap().1.start;
    let first = frame(&s, start);
    let later = frame(&s, start + Tick::from_seconds_f64(4.0));
    assert!(mean_diff(&first, &later) > 0.01, "the view pans and zooms between keyframes");
    // the last keyframe is the end of the animation, not the end of the clip
    let end = frame(&s, start + Tick::from_seconds_f64(6.0));
    assert!(mean_diff(&later, &end) > 0.005, "the view keeps moving to the last keyframe");
}

#[test]
fn the_clip_survives_a_save_and_a_reload() {
    let dir = std::env::temp_dir().join(format!("fc-map-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("map.fcproj").to_string_lossy().to_string();

    let mut s = session();
    let r = s.execute("map.createLayer", panel_state()).unwrap();
    let clip = ClipId(r["clip"].as_u64().unwrap());
    let start = s.active_sequence().unwrap().find_item(clip).unwrap().1.start;
    let before = frame(&s, start + Tick::from_seconds_f64(2.0));
    s.execute("file.saveAs", json!({"path": path})).unwrap();

    let mut back = Session::default();
    back.execute("file.open", json!({"path": path})).unwrap();
    let q = back.active_sequence().unwrap();
    let (_, it) = q.find_item(clip).expect("the clip is in the reopened project");
    assert_eq!(it.name, "Map · Cairo");
    assert!(filmcraft_project::graphic::layer_indices(&it.effects).len() >= 10, "every layer came back");
    assert!(it.effects.iter().any(|e| e.params.get("position").is_some_and(|p| p.is_animated())), "the animation came back");
    let after = frame(&back, start + Tick::from_seconds_f64(2.0));
    // Byte equality on its own proves nothing: two blank frames are byte-identical. The reloaded
    // frame has to carry the same picture, so the colours the map is drawn in are counted on both
    // sides and have to agree on a non-trivial amount of them.
    let content = |img: &filmcraft_render::Image| {
        let mut n = count(img, [0.235, 0.286, 0.376, 1.0], 0.02);
        n += count(img, [0.353, 0.627, 0.863, 1.0], 0.03);
        n += count(img, [0.949, 0.420, 0.227, 1.0], 0.03);
        n
    };
    let drawn_before = content(&before);
    assert!(drawn_before > 20_000, "the saved clip draws the country: {drawn_before}");
    assert_eq!(content(&after), drawn_before, "the reloaded clip draws the same picture");
    assert!(mean_diff(&before, &after) < 1e-4, "the reloaded clip draws the same frame");
}

/// Print the frame as hex in chunks, so the run log carries the picture the clip actually renders.
/// 320x180 is enough to see a country, a river and a route, or the absence of them.
fn dump_frame(img: &filmcraft_render::Image) {
    let (w, h) = (320usize, 180usize);
    let rgba = img.to_rgba8();
    let mut hex = String::with_capacity(w * h * 6);
    for y in 0..h {
        for x in 0..w {
            let sx = x * img.w / w;
            let sy = y * img.h / h;
            let i = (sy * img.w + sx) * 4;
            for c in 0..3 {
                hex.push_str(&format!("{:02x}", rgba[i + c]));
            }
        }
    }
    let mut i = 0;
    while i < hex.len() {
        let end = (i + 50000).min(hex.len());
        println!("MAPFRAME {}", &hex[i..end]);
        i = end;
    }
}

/// The flight arc and the plane: the arc is drawn, the plane is a layer of its own, and it travels
/// the arc between the keyframes instead of sitting still.
#[test]
fn the_plane_rides_the_arc_from_the_first_keyframe_to_the_last() {
    let mut params = panel_state();
    params["arc"] = json!(true);
    params["arcProgress"] = json!(0.4);
    params["arcStop"] = json!(true);
    params["keyframes"] = json!([
        {"at": 0.0, "center": [31.2480, 30.0519], "zoom": 6.4, "arc": 0.0},
        {"at": 2.0, "center": [31.0320, 30.2679], "zoom": 6.5, "arc": 0.4},
        {"at": 4.0, "center": [30.8160, 30.4840], "zoom": 6.7, "arc": 0.8},
        {"at": 6.0, "center": [30.60, 30.70], "zoom": 6.8, "arc": 0.1}
    ]);
    let spec = super::Spec::parse(&params).unwrap();
    let layers = super::layers(&spec, (1280.0, 720.0), filmcraft_time::FrameRate::FPS_24);
    let name = |e: &filmcraft_project::effect::EffectInstance| match e.params.get("name").map(|p| p.value.clone()) {
        Some(filmcraft_project::ParamValue::Text(t)) => t.to_string(),
        _ => String::new(),
    };
    let names: Vec<String> = layers.iter().map(name).collect();
    // The arc is dashed like the route, so it lands as "Flight arc 1", "Flight arc 2", ...; what
    // matters is that the arc is drawn at all.
    assert!(names.iter().any(|n| n == "Flight arc" || n.starts_with("Flight arc ")), "the flight arc is drawn: {names:?}");
    let plane = layers.iter().find(|e| name(e) == "Plane").expect("the plane is a layer");
    let pos = plane.params.get("position").expect("the plane has a position");
    assert_eq!(pos.keyframes.len(), 4, "one place on the arc per keyframe");
    // the last keyframe is the destination because the layer stops at the end, whatever it stored
    let first = pos.keyframes.first().unwrap().value.clone();
    let last = pos.keyframes.last().unwrap().value.clone();
    assert_ne!(format!("{first:?}"), format!("{last:?}"), "the plane moved");
    let rot = plane.params.get("rotation").expect("the plane turns with the path");
    assert_eq!(rot.keyframes.len(), 4);
}

#[test]
fn the_layers_toggles_and_the_removed_marker_reach_the_clip() {
    let name = |e: &filmcraft_project::effect::EffectInstance| match e.params.get("name").map(|p| p.value.clone()) {
        Some(filmcraft_project::ParamValue::Text(t)) => t.to_string(),
        _ => String::new(),
    };
    let rate = filmcraft_time::FrameRate::FPS_24;
    let drawn = |params: serde_json::Value| -> Vec<String> {
        let spec = super::Spec::parse(&params).unwrap();
        super::layers(&spec, (1280.0, 720.0), rate).iter().map(name).collect()
    };
    let all = drawn(panel_state());
    let mut off = panel_state();
    off["water"] = json!(false);
    off["borders"] = json!(false);
    off["markerVisible"] = json!(false);
    let cut = drawn(off);
    assert!(all.iter().any(|n| n == "Nile"), "the water is drawn by default: {all:?}");
    assert!(all.iter().any(|n| n.starts_with("Marker")), "the marker is drawn by default: {all:?}");
    assert!(all.iter().any(|n| n.ends_with("coast")), "the coast line is drawn by default: {all:?}");
    assert!(!cut.iter().any(|n| n == "Nile" || n.contains("branch") || n.contains("Lake Nasser")), "no water when the toggle is off: {cut:?}");
    assert!(!cut.iter().any(|n| n.starts_with("Marker")), "no pin when the marker was removed: {cut:?}");
    assert!(!cut.iter().any(|n| n.ends_with("coast") || n.ends_with("glow")), "no border strokes when the toggle is off: {cut:?}");
    assert!(cut.iter().any(|n| n == "Sea"), "the sea stays as the backdrop: {cut:?}");
    assert!(cut.len() < all.len(), "turning layers off drops layers: {} vs {}", cut.len(), all.len());
}
