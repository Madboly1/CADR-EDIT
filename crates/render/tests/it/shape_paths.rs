//! Shape outlines on real renders: a star, Trim Paths cutting the outline by length, dashes
//! leaving gaps, and a round cap reaching past the end of a stroke.

use filmcraft_geom::{Affine, Vec2};
use filmcraft_project::EffectInstance;
use filmcraft_project::ParamValue;
use filmcraft_project::graphic::new_shape_layer;
use filmcraft_render::graphic_clip::render_graphic_layers;
use filmcraft_render::image::Image;
use filmcraft_time::Tick;

/// One frame at 25 fps: what a shutter angle is measured against in these tests.
fn frame() -> Tick {
    Tick(filmcraft_time::TICKS_PER_SECOND / 25)
}

fn shape(kind: u32, size: Vec2) -> EffectInstance {
    new_shape_layer(kind, Vec2::new(300.0, 150.0), size, Vec::new())
}

fn set(e: &mut EffectInstance, id: &str, v: ParamValue) {
    if let Some(p) = e.params.get_mut(id) {
        p.value = v;
    }
}

fn draw(e: EffectInstance) -> Image {
    let mut img = Image::new(600, 300);
    render_graphic_layers(&[e], Tick::ZERO, frame(), (600, 300), &Affine::IDENTITY, &mut img);
    img
}

fn ink(img: &Image) -> usize {
    let mut n = 0;
    for y in 0..img.h {
        for x in 0..img.w {
            if img.get(x, y)[3] > 0.4 {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn a_star_covers_less_than_the_polygon_around_it() {
    let mut star = shape(4, Vec2::new(400.0, 400.0));
    set(&mut star, "star_points", ParamValue::Float(5.0));
    set(&mut star, "star_outer", ParamValue::Float(140.0));
    set(&mut star, "star_inner", ParamValue::Float(60.0));
    let mut poly = shape(4, Vec2::new(400.0, 400.0));
    set(&mut poly, "star_type", ParamValue::Choice(1));
    set(&mut poly, "star_points", ParamValue::Float(5.0));
    set(&mut poly, "star_outer", ParamValue::Float(140.0));
    let (s, p) = (ink(&draw(star)), ink(&draw(poly)));
    assert!(s > 0 && p > 0);
    assert!(s < p, "a five-point star is smaller than the pentagon around it: {s} vs {p}");
    assert!(s as f64 > p as f64 * 0.4, "and it is not a sliver: {s} vs {p}");
}

/// A rectangle drawn as an outline only, so the ink is the stroke.
fn outline_rect(trim: (f64, f64, f64), dash: (f64, f64), cap: u32) -> EffectInstance {
    let mut e = shape(0, Vec2::new(400.0, 200.0));
    set(&mut e, "fill", ParamValue::Bool(false));
    set(&mut e, "stroke", ParamValue::Bool(true));
    set(&mut e, "stroke_width", ParamValue::Float(10.0));
    set(&mut e, "stroke_type", ParamValue::Choice(1));
    set(&mut e, "trim_start", ParamValue::Float(trim.0));
    set(&mut e, "trim_end", ParamValue::Float(trim.1));
    set(&mut e, "trim_offset", ParamValue::Float(trim.2));
    set(&mut e, "dash_len", ParamValue::Float(dash.0));
    set(&mut e, "dash_gap", ParamValue::Float(dash.1));
    set(&mut e, "stroke_cap", ParamValue::Choice(cap));
    e
}

#[test]
fn trim_paths_cuts_the_outline_by_length() {
    let full = ink(&draw(outline_rect((0.0, 100.0, 0.0), (0.0, 0.0), 0)));
    let half = ink(&draw(outline_rect((0.0, 50.0, 0.0), (0.0, 0.0), 0)));
    let quarter = ink(&draw(outline_rect((0.0, 25.0, 0.0), (0.0, 0.0), 0)));
    assert!(full > 0);
    assert!((half as f64 / full as f64 - 0.5).abs() < 0.08, "half the length is half the ink: {half} of {full}");
    assert!((quarter as f64 / full as f64 - 0.25).abs() < 0.08, "a quarter is a quarter: {quarter} of {full}");
}

#[test]
fn a_trimmed_stroke_ends_where_the_trim_says() {
    // the outline starts at the top-left and travels clockwise, so the first half is the top edge
    // and the right edge: the left edge and the bottom edge are not drawn
    let img = draw(outline_rect((0.0, 50.0, 0.0), (0.0, 0.0), 0));
    let in_box =
        |x0: usize, y0: usize, x1: usize, y1: usize| (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| img.get(x, y)[3] > 0.4).count();
    let (left, bottom, top, right) = (in_box(85, 100, 115, 200), in_box(200, 235, 300, 265), in_box(300, 35, 400, 65), in_box(485, 100, 515, 200));
    assert!(top > 0, "the top edge is drawn: {top}");
    assert!(right > 0, "and so is the right edge: {right}");
    assert_eq!((left, bottom), (0, 0), "the trimmed half stops before the left and bottom edges");
}

#[test]
fn dashes_leave_gaps_in_the_stroke() {
    let solid = ink(&draw(outline_rect((0.0, 100.0, 0.0), (0.0, 0.0), 0)));
    let dashed = ink(&draw(outline_rect((0.0, 100.0, 0.0), (20.0, 20.0), 0)));
    assert!(dashed > 0, "a dashed stroke still draws");
    assert!((dashed as f64) < solid as f64 * 0.75, "half of it is a gap: {dashed} of {solid}");
}

#[test]
fn a_round_cap_reaches_past_a_butt_cap() {
    let butt = ink(&draw(outline_rect((0.0, 25.0, 0.0), (0.0, 0.0), 0)));
    let round = ink(&draw(outline_rect((0.0, 25.0, 0.0), (0.0, 0.0), 1)));
    assert!(round > butt, "the round cap adds its half disc: {round} vs {butt}");
}
