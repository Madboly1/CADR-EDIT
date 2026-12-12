//! Merge Paths on real renders: a shape with a merge combines its own outline with the shape above
//! it and draws the result, the way After Effects' Merge Paths item does.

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

fn set(e: &mut EffectInstance, id: &str, v: ParamValue) {
    if let Some(p) = e.params.get_mut(id) {
        p.value = v;
    }
}

/// A 200x200 square on a 600x300 canvas, moved sideways by `x` and drawn as a fill or an outline.
fn square(x: f32, merge: u32, fill: bool, stroke: bool) -> EffectInstance {
    let mut e = new_shape_layer(0, Vec2::new(300.0, 150.0), Vec2::new(200.0, 200.0), Vec::new());
    set(&mut e, "shape_pos", ParamValue::Vec2(Vec2::new(f64::from(x), 0.0)));
    set(&mut e, "merge", ParamValue::Choice(merge));
    set(&mut e, "fill", ParamValue::Bool(fill));
    set(&mut e, "stroke", ParamValue::Bool(stroke));
    set(&mut e, "stroke_width", ParamValue::Float(8.0));
    set(&mut e, "stroke_type", ParamValue::Choice(1));
    e
}

fn draw(layers: &[EffectInstance]) -> Image {
    let mut img = Image::new(600, 300);
    render_graphic_layers(layers, Tick::ZERO, frame(), (600, 300), &Affine::IDENTITY, &mut img);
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

fn alpha(img: &Image, x: usize, y: usize) -> f32 {
    img.get(x, y)[3]
}

// the two squares overlap between x 260 and x 340: 40000 + 40000 - 16000 = 64000
const ONE: usize = 40_000;
const UNION: usize = 64_000;

#[test]
fn merge_add_keeps_only_the_union() {
    // the lower square merges with the one above it, which is absorbed: nothing but the union
    let both = draw(&[square(-60.0, 1, true, false), square(60.0, 0, true, false)]);
    let n = ink(&both);
    assert!((n as f64 / UNION as f64 - 1.0).abs() < 0.04, "the union's pixels and nothing else: {n} vs {UNION}");
    assert!(alpha(&both, 200, 150) > 0.4, "the lower square's own part is filled");
    assert!(alpha(&both, 400, 150) > 0.4, "and so is the part only the upper square covers");
    assert!(alpha(&both, 320, 150) > 0.4, "the overlap is filled once, not punched out");
}

#[test]
fn merge_subtract_cuts_the_upper_square_out() {
    let cut = draw(&[square(-60.0, 2, true, false), square(60.0, 0, true, false)]);
    let n = ink(&cut);
    assert!((n as f64 / (ONE - 16_000) as f64 - 1.0).abs() < 0.05, "only what is left after the cut: {n}");
    assert!(alpha(&cut, 200, 150) > 0.4, "the part outside the upper square stays");
    assert!(alpha(&cut, 320, 150) < 0.1, "the overlap is gone");
    assert!(alpha(&cut, 400, 150) < 0.1, "and the upper square is not drawn on its own");
}

#[test]
fn merge_intersect_keeps_only_the_overlap() {
    let common = draw(&[square(-60.0, 3, true, false), square(60.0, 0, true, false)]);
    let n = ink(&common);
    assert!((n as f64 / 16_000.0 - 1.0).abs() < 0.06, "just the overlap: {n}");
    assert!(alpha(&common, 300, 150) > 0.4);
    assert!(alpha(&common, 200, 150) < 0.1);
    assert!(alpha(&common, 400, 150) < 0.1);
}

#[test]
fn the_stroke_follows_the_merged_edge() {
    // outline only, so the ink is the stroke: it runs around the union and not along the seam
    let stroke = draw(&[square(-60.0, 1, false, true), square(60.0, 0, false, false)]);
    assert!(alpha(&stroke, 140, 150) > 0.4, "the union's left edge is stroked");
    assert!(alpha(&stroke, 458, 150) > 0.4, "and so is the upper square's right edge, now the union's");
    assert!(alpha(&stroke, 340, 150) < 0.2, "the seam between the two is inside the union, so no stroke there");
    assert!(alpha(&stroke, 300, 150) < 0.2, "and the union is not filled");
}
