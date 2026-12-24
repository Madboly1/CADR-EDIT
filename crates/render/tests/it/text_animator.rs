//! Text animators on real renders: a range over the characters, words or lines, and the look the
//! units inside it take on. Arabic keeps its joined forms, because shaping happens once, in
//! layout, and the animator only moves the shaped glyphs afterwards.
//!
//! Set `FILMCRAFT_ANIM_DIR` to write the frames these tests draw (they are not committed).

use filmcraft_geom::{Affine, Vec2};
use filmcraft_project::graphic::new_text_layer;
use filmcraft_project::{EffectInstance, ParamValue};
use filmcraft_render::graphic_clip::render_graphic_layers;
use filmcraft_render::image::Image;
use filmcraft_time::Tick;

/// One frame at 25 fps: what a shutter angle is measured against in these tests.
fn frame() -> Tick {
    Tick(filmcraft_time::TICKS_PER_SECOND / 25)
}

fn set(e: &mut EffectInstance, k: &str, v: ParamValue) {
    e.params.get_mut(k).unwrap_or_else(|| panic!("{k}")).value = v;
}

/// An Amiri text layer on a 600×300 canvas.
fn arabic_layer(text: &str, size: f64) -> EffectInstance {
    let mut e = new_text_layer(text, Vec2::new(300.0, 170.0), size);
    set(&mut e, "font", ParamValue::Text("Amiri".into()));
    e
}

fn draw(layer: EffectInstance) -> Image {
    let mut img = Image::new(600, 300);
    render_graphic_layers(&[layer], Tick::ZERO, frame(), (600, 300), &Affine::IDENTITY, &mut img);
    img
}

fn ink(img: &Image) -> Vec<(usize, usize)> {
    (0..img.h).flat_map(|y| (0..img.w).map(move |x| (x, y))).filter(|&(x, y)| img.get(x, y)[3] > 0.4).collect()
}

fn ink_box(img: &Image) -> [usize; 4] {
    ink(img).into_iter().fold([usize::MAX, usize::MAX, 0, 0], |b, (x, y)| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)])
}

/// The ink box of the columns on one side of `x`.
fn side_box(img: &Image, x: usize, left: bool) -> [usize; 4] {
    ink(img)
        .into_iter()
        .filter(|&(px, _)| (px < x) == left)
        .fold([usize::MAX, usize::MAX, 0, 0], |b, (px, py)| [b[0].min(px), b[1].min(py), b[2].max(px), b[3].max(py)])
}

fn side_ink(img: &Image, x: usize, left: bool) -> usize {
    ink(img).iter().filter(|&&(px, _)| (px < x) == left).count()
}

/// Write a frame to look at, when `FILMCRAFT_ANIM_DIR` says where.
fn save(img: &Image, name: &str) {
    let Some(dir) = std::env::var_os("FILMCRAFT_ANIM_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    image::save_buffer(dir.join(format!("{name}.png")), &img.over_black_rgba8(), img.w as u32, img.h as u32, image::ColorType::Rgba8).unwrap();
}

#[test]
fn an_arabic_reveal_comes_in_from_the_right() {
    // joined Arabic with diacritics: the letters are shaped once, then the range fades them in
    let mut e = arabic_layer("الْحَمْدُ لِلَّهِ", 96.0);
    let base = draw(e.clone());
    save(&base, "arabic-plain");
    set(&mut e, "anim_opacity", ParamValue::Float(0.0));
    for end in [20.0, 50.0, 80.0] {
        set(&mut e, "anim_end", ParamValue::Float(end));
        save(&draw(e.clone()), &format!("arabic-reveal-{end:.0}"));
    }
    set(&mut e, "anim_end", ParamValue::Float(20.0));
    let half = draw(e.clone());
    save(&half, "arabic-reveal");

    let b = ink_box(&base);
    let h = ink_box(&half);
    let width = b[2].saturating_sub(b[0]);
    assert!(width > 100, "the line drew: {b:?}");
    assert_eq!(side_ink(&half, b[0] + width / 2, true), 0, "nothing has come in on the left yet");
    assert!(side_ink(&half, b[0] + width / 2, false) > 100, "the right end of the line is showing");
    assert!(h[0] > b[0] + width / 3, "the ink has moved in from the left: plain {b:?} revealed {h:?}");
    assert!(h[2] + 3 >= b[2], "the right end stays where it was: plain {b:?} revealed {h:?}");
}

#[test]
fn a_word_range_moves_whole_words_in_arabic() {
    let mut e = arabic_layer("مرحبا بك", 72.0);
    let base = draw(e.clone());
    set(&mut e, "anim_based", ParamValue::Choice(1));
    set(&mut e, "anim_start", ParamValue::Float(100.0));
    set(&mut e, "anim_end", ParamValue::Float(100.0));
    set(&mut e, "anim_position", ParamValue::Vec2(Vec2::new(0.0, -60.0)));
    let moved = draw(e.clone());
    save(&moved, "arabic-word-move");

    let b = ink_box(&base);
    let mid = (b[0] + b[2]) / 2;
    let (still, gone) = (side_box(&base, mid, false), side_box(&moved, mid, false));
    assert_eq!(still, gone, "the first word did not move: {still:?} {gone:?}");
    let (before, after) = (side_box(&base, mid, true), side_box(&moved, mid, true));
    assert!(after[1] + 50 <= before[1], "the second word moved up 60 px: {before:?} {after:?}");
    // the same shaped glyphs, moved: the ink is the same within antialiasing
    let (was, now) = (side_ink(&base, mid, true) as f32, side_ink(&moved, mid, true) as f32);
    assert!(was > 100.0, "the second word has ink: {was}");
    assert!((now / was - 1.0).abs() < 0.05, "the word keeps its shape: {was} → {now}");
}

#[test]
fn a_lam_alef_ligature_moves_as_one_piece() {
    // "لَا" is a lam-alef ligature carrying a fatha: one cluster, so it can neither split nor
    // re-shape when the animator moves it
    let mut e = arabic_layer("لَا", 96.0);
    let base = draw(e.clone());
    set(&mut e, "anim_start", ParamValue::Float(0.0));
    set(&mut e, "anim_end", ParamValue::Float(0.0));
    set(&mut e, "anim_position", ParamValue::Vec2(Vec2::new(40.0, -40.0)));
    let moved = draw(e.clone());
    save(&moved, "arabic-lam-alef");
    let (b, m) = (ink_box(&base), ink_box(&moved));
    assert_eq!(b[2] - b[0], m[2] - m[0], "the ligature keeps its width: {b:?} {m:?}");
    assert_eq!(b[3] - b[1], m[3] - m[1], "and its height: {b:?} {m:?}");
    assert!(m[0] >= b[0] + 30 && m[1] + 30 <= b[1], "it moved: {b:?} {m:?}");
    assert_eq!(ink(&base).len(), ink(&moved).len(), "every mark came along");
}

#[test]
fn a_mixed_arabic_and_number_line_does_not_change_when_the_range_excludes_everything() {
    // an empty range past the text selects no unit at all: the frame must be the plain one, so
    // the number and the Arabic around it are laid out and shaped exactly once
    let mut e = arabic_layer("الفيديو 25 إطارًا", 56.0);
    let base = draw(e.clone());
    save(&base, "arabic-numbers");
    set(&mut e, "anim_start", ParamValue::Float(200.0));
    set(&mut e, "anim_end", ParamValue::Float(200.0));
    set(&mut e, "anim_position", ParamValue::Vec2(Vec2::new(0.0, -30.0)));
    set(&mut e, "anim_opacity", ParamValue::Float(0.0));
    set(&mut e, "anim_scale", ParamValue::Float(200.0));
    let untouched = draw(e);
    assert_eq!(base.px, untouched.px, "a range that selects nothing draws the plain line");
    assert!(ink(&base).len() > 200, "the mixed line drew");
}

#[test]
fn an_english_position_range_moves_the_letters_along_the_line() {
    let mut e = new_text_layer("ANIMATE", Vec2::new(40.0, 200.0), 72.0);
    let base = draw(e.clone());
    set(&mut e, "anim_position", ParamValue::Vec2(Vec2::new(0.0, -60.0)));
    let moved = draw(e.clone());
    save(&moved, "english-position");
    // the top of the ink in a column: the first letter stays, the last rises 60 px
    let top = |img: &Image, x: usize| (0..img.h).find(|&y| img.get(x, y)[3] > 0.4).unwrap();
    let b = ink_box(&base);
    let (first, last) = (top(&base, b[0]), top(&base, b[2]));
    let (first_moved, last_moved) = (top(&moved, b[0]), top(&moved, b[2]));
    assert!(first_moved + 2 >= first, "the first letter stays: {first} → {first_moved}");
    assert!(last_moved + 45 <= last, "the last letter rises 60 px: {last} → {last_moved}");
    assert!(last_moved < first_moved, "the line slopes: {first_moved} {last_moved}");
}
