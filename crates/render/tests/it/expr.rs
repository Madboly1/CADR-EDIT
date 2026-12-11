//! Expressions on real renders: a formula moves the picture, and a broken one leaves the
//! keyframed value in place instead of breaking the frame.

use filmcraft_geom::{Affine, Vec2};
use filmcraft_project::EffectInstance;
use filmcraft_project::graphic::new_text_layer;
use filmcraft_render::graphic_clip::render_graphic_layers;
use filmcraft_render::image::Image;
use filmcraft_time::Tick;

/// One frame at 25 fps: what a shutter angle is measured against in these tests.
fn frame() -> Tick {
    Tick(filmcraft_time::TICKS_PER_SECOND / 25)
}

/// A text layer at the middle of a 600x300 canvas.
fn layer() -> EffectInstance {
    new_text_layer("Expr", Vec2::new(300.0, 100.0), 90.0)
}

fn with_expr(src: &str) -> EffectInstance {
    let mut e = layer();
    if let Some(p) = e.params.get_mut("position") {
        p.expr = Some(src.to_string());
    }
    e
}

fn draw(layer: EffectInstance, t: Tick) -> Image {
    let mut img = Image::new(600, 300);
    render_graphic_layers(&[layer], t, frame(), (600, 300), &Affine::IDENTITY, &mut img);
    img
}

/// Where the ink is: the box around every pixel that is not transparent.
fn ink_box(img: &Image) -> [usize; 4] {
    let mut b = [usize::MAX, usize::MAX, 0, 0];
    for y in 0..img.h {
        for x in 0..img.w {
            if img.get(x, y)[3] > 0.4 {
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
        }
    }
    b
}

#[test]
fn an_expression_on_position_moves_the_picture_over_time() {
    let layer = with_expr("value + [0, time * 100]");
    let start = ink_box(&draw(layer.clone(), Tick::ZERO));
    let after = ink_box(&draw(layer, Tick::from_seconds_f64(1.0)));
    let moved = f64::from(after[1] as u32) - f64::from(start[1] as u32);
    assert!((moved - 100.0).abs() < 4.0, "one second of time*100 moves the text down 100 px, it moved {moved}: {start:?} -> {after:?}");
    assert_eq!(after[0], start[0], "the move is straight down");
}

#[test]
fn a_broken_expression_renders_the_keyframed_value() {
    let broken = with_expr("time*10 +");
    let plain = layer();
    let t = Tick::from_seconds_f64(1.0);
    let (a, b) = (draw(broken, t), draw(plain, t));
    assert_eq!(ink_box(&a), ink_box(&b), "a typo never changes what is drawn");
}

#[test]
fn an_expression_that_names_nothing_renders_the_keyframed_value() {
    let unknown = with_expr("wiggle(2, 30) + nope");
    let plain = layer();
    let t = Tick::from_seconds_f64(2.0);
    assert_eq!(ink_box(&draw(unknown, t)), ink_box(&draw(plain, t)));
}

#[test]
fn wiggle_moves_the_picture_inside_its_amplitude() {
    let layer = with_expr("wiggle(1, 20)");
    let plain = ink_box(&draw(self::layer(), Tick::from_seconds_f64(1.0)));
    let mut seen = std::collections::HashSet::new();
    for step in 0..6 {
        let t = Tick::from_seconds_f64(1.0 + f64::from(step) * 0.2);
        let b = ink_box(&draw(layer.clone(), t));
        let dy = f64::from(b[1] as u32) - f64::from(plain[1] as u32);
        assert!(dy.abs() <= 24.0, "the wiggle stays near the amplitude, it moved {dy} px");
        seen.insert(b[1]);
    }
    assert!(seen.len() > 1, "the picture moves from frame to frame");
}
