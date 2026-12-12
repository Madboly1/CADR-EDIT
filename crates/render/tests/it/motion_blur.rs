//! Motion blur on real renders: a moving layer's edge smears across the shutter, a still layer
//! keeps the frame it had, and a wider shutter smears further. Blur is opt-in per layer.

use filmcraft_geom::{Affine, Vec2};
use filmcraft_project::EffectInstance;
use filmcraft_project::ParamValue;
use filmcraft_project::graphic::new_shape_layer;
use filmcraft_render::graphic_clip::render_graphic_layers;
use filmcraft_render::image::Image;
use filmcraft_time::Tick;

/// One frame at 25 fps: a shutter angle is a fraction of this.
fn frame() -> Tick {
    Tick(filmcraft_time::TICKS_PER_SECOND / 25)
}

fn set(e: &mut EffectInstance, id: &str, v: ParamValue) {
    if let Some(p) = e.params.get_mut(id) {
        p.value = v;
    }
}

/// A 120x120 square at the middle of a 600x300 canvas, optionally moving 500 px/s to the right.
fn square(moving: bool, blur: bool, shutter: f64, samples: f64) -> EffectInstance {
    let mut e = new_shape_layer(0, Vec2::new(300.0, 150.0), Vec2::new(120.0, 120.0), Vec::new());
    if moving && let Some(p) = e.params.get_mut("position") {
        p.expr = Some("value + [time * 500, 0]".to_string());
    }
    set(&mut e, "motion_blur", ParamValue::Bool(blur));
    set(&mut e, "shutter_angle", ParamValue::Float(shutter));
    set(&mut e, "blur_samples", ParamValue::Float(samples));
    e
}

fn draw(e: EffectInstance) -> Image {
    let mut img = Image::new(600, 300);
    render_graphic_layers(&[e], Tick::from_seconds_f64(0.4), frame(), (600, 300), &Affine::IDENTITY, &mut img);
    img
}

/// Columns that are neither empty nor solid: the width of a soft edge. A hard edge gives one or two
/// of them from antialiasing, a blurred one gives a band.
fn soft_columns(img: &Image) -> usize {
    (0..img.w)
        .filter(|&x| {
            (0..img.h).any(|y| {
                let a = img.get(x, y)[3];
                a > 0.02 && a < 0.98
            })
        })
        .count()
}

#[test]
fn a_moving_layer_smears_its_edge() {
    let sharp = soft_columns(&draw(square(true, false, 180.0, 4.0)));
    let blurred = soft_columns(&draw(square(true, true, 180.0, 4.0)));
    assert!(sharp <= 3, "an unblurred moving edge is a step, {sharp} soft columns");
    // 500 px/s at 25 fps is 20 px a frame, and a 180 degree shutter keeps the middle half of that
    assert!(blurred >= 8, "a blurred moving edge is a band, {blurred} soft columns");
}

#[test]
fn a_still_layer_is_the_same_frame_with_blur_on() {
    let off = draw(square(false, false, 180.0, 4.0));
    let on = draw(square(false, true, 180.0, 4.0));
    assert_eq!(off.px, on.px, "a layer that does not move has nothing to smear");
}

#[test]
fn a_wider_shutter_smears_further() {
    let narrow = soft_columns(&draw(square(true, true, 90.0, 4.0)));
    let wide = soft_columns(&draw(square(true, true, 360.0, 4.0)));
    assert!(wide > narrow, "a 360 degree shutter is open four times as long as a 90: {wide} vs {narrow}");
}

/// The cost of the blur, for the report: run by hand, never in the gate.
#[test]
#[ignore = "timing, run by hand"]
fn how_much_slower_is_a_blurred_layer() {
    for (name, blur, samples) in [("off", false, 4.0), ("on, 4 samples", true, 4.0), ("on, 8 samples", true, 8.0)] {
        let e = square(true, blur, 180.0, samples);
        let n = 40;
        let t0 = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(draw(e.clone()));
        }
        println!("{name}: {:.2} ms a frame", t0.elapsed().as_secs_f64() * 1000.0 / f64::from(n));
    }
}
