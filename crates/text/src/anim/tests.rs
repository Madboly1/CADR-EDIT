use super::*;
use crate::layout::{ParagraphStyle, TextStyle, layout_uncached};

/// Amiri, so the Arabic cases shape with a real Arabic face: joined forms, marks, lam-alef.
fn arabic(size: f32) -> TextStyle {
    TextStyle { family: "Amiri".into(), size, ..Default::default() }
}

fn latin() -> TextStyle {
    TextStyle { size: 60.0, ..Default::default() }
}

/// The animator state of every glyph, grouped by the cluster it belongs to.
fn by_cluster(l: &Layout, anims: &[GlyphAnim]) -> Vec<(usize, Vec<GlyphAnim>)> {
    let mut out: Vec<(usize, Vec<GlyphAnim>)> = Vec::new();
    for (g, a) in l.glyphs.iter().zip(anims) {
        match out.iter_mut().find(|(c, _)| *c == g.cluster) {
            Some((_, v)) => v.push(*a),
            None => out.push((g.cluster, vec![*a])),
        }
    }
    out
}

#[test]
fn a_neutral_animator_leaves_the_layout_alone() {
    let text = "Night Drive";
    let l = layout_uncached(text, &latin(), &ParagraphStyle::default());
    assert!(glyph_anims(&l, text, &Animator::default()).is_empty());
    // a neutral look stays neutral whatever its range says
    let elsewhere = Animator { start: 20.0, end: 60.0, offset: 10.0, ..Default::default() };
    assert!(glyph_anims(&l, text, &elsewhere).is_empty());
}

#[test]
fn the_range_runs_from_the_first_unit_to_the_last() {
    let a = Animator::default();
    let amounts: Vec<f32> = (0..5).map(|i| amount(i, 5, &a)).collect();
    assert_eq!(amounts[0], 0.0, "the first unit is outside the range");
    assert_eq!(amounts[4], 1.0, "the last unit is inside it");
    assert!(amounts.windows(2).all(|w| w[1] > w[0]), "and it rises in between: {amounts:?}");
    // an empty range past the text selects everything
    let all = Animator { start: 0.0, end: 0.0, ..Default::default() };
    assert!((0..5).all(|i| amount(i, 5, &all) == 1.0));
    // the offset slides the range 50 % further on: the first unit is still outside it, and the
    // range now ends past the last unit, so even that one is only half way in
    let slid = Animator { offset: 50.0, ..Default::default() };
    assert_eq!(amount(0, 5, &slid), 0.0);
    assert!((amount(4, 5, &slid) - 0.5).abs() < 1e-6, "{}", amount(4, 5, &slid));
}

#[test]
fn every_glyph_of_a_cluster_takes_the_same_amount() {
    // a fatha over a lam-alef: the mark and the ligature are one cluster, so they move as one
    let text = "لَا تَحْزَنْ";
    let l = layout_uncached(text, &arabic(80.0), &ParagraphStyle::default());
    let a = Animator { start: 0.0, end: 100.0, position: (0.0, -30.0), opacity: 0.0, ..Default::default() };
    let anims = glyph_anims(&l, text, &a);
    assert_eq!(anims.len(), l.glyphs.len());
    let groups = by_cluster(&l, &anims);
    assert!(groups.iter().any(|(_, v)| v.len() > 1), "a mark rides on its base: {groups:?}");
    for (cluster, v) in &groups {
        assert!(v.iter().all(|x| *x == v[0]), "cluster {cluster} splits its glyphs: {v:?}");
    }
}

#[test]
fn a_word_is_one_unit() {
    let text = "لَا تَحْزَنْ";
    let l = layout_uncached(text, &arabic(80.0), &ParagraphStyle::default());
    let a = Animator { based: Based::Words, start: 100.0, end: 100.0, position: (0.0, -40.0), ..Default::default() };
    let anims = glyph_anims(&l, text, &a);
    let space = text.find(' ').unwrap();
    let (mut moved, mut still) = (0, 0);
    for (g, an) in l.glyphs.iter().zip(&anims) {
        if g.cluster >= space {
            assert_eq!((an.dy, an.alpha), (-40.0, 1.0), "the last word takes the animator");
            moved += 1;
        } else {
            assert!(an.identity(), "the first word stays put: {an:?}");
            still += 1;
        }
    }
    assert!(moved > 0 && still > 0, "both words have glyphs: {moved} {still}");
}

#[test]
fn a_line_is_one_unit() {
    let text = "one\ntwo\nthree\nfour";
    let l = layout_uncached(text, &latin(), &ParagraphStyle::default());
    assert_eq!(l.lines.len(), 4);
    let a = Animator { based: Based::Lines, start: 0.0, end: 50.0, opacity: 0.0, ..Default::default() };
    let anims = glyph_anims(&l, text, &a);
    let line_of = |cluster: usize| l.lines.iter().position(|ln| ln.range.contains(&cluster)).unwrap();
    let alpha_of = |line: usize| {
        let i = l.glyphs.iter().position(|g| line_of(g.cluster) == line).unwrap();
        anims[i].alpha
    };
    assert_eq!(alpha_of(0), 1.0, "the first line is outside the range");
    let mid = alpha_of(1);
    assert!(mid < 1.0 && mid > 0.0, "the second line is part way in: {mid}");
    assert_eq!(alpha_of(3), 0.0, "the last line is inside it");
}

#[test]
fn a_number_keeps_its_own_direction_inside_an_arabic_line() {
    let text = "الفيديو 25 إطارًا";
    let l = layout_uncached(text, &arabic(60.0), &ParagraphStyle::default());
    let digits: Vec<&crate::layout::Glyph> = l.glyphs.iter().filter(|g| text[g.cluster..].starts_with(|c: char| c.is_ascii_digit())).collect();
    assert!(digits.len() >= 2, "the digits shaped: {}", digits.len());
    for w in digits.windows(2) {
        assert!(w[0].x < w[1].x, "the digits run left to right inside the right-to-left line");
        assert!(w[0].cluster < w[1].cluster, "and in reading order");
    }
}

#[test]
fn an_arabic_reveal_counts_from_the_first_letter_read() {
    let text = "أ ب ج";
    let l = layout_uncached(text, &arabic(80.0), &ParagraphStyle::default());
    let a = Animator { start: 0.0, end: 100.0, opacity: 0.0, ..Default::default() };
    let anims = glyph_anims(&l, text, &a);
    let last_cluster = l.glyphs.iter().map(|g| g.cluster).max().unwrap();
    let alpha_at = |cluster: usize| anims[l.glyphs.iter().position(|g| g.cluster == cluster).unwrap()].alpha;
    let (first, last) = (alpha_at(0), alpha_at(last_cluster));
    assert!(first > last, "the line fades along reading order: first {first} last {last}");
    assert_eq!(first, 1.0, "the first letter read is untouched");
    assert_eq!(last, 0.0, "the last one is fully animated");
}

#[test]
fn values_that_are_not_real_numbers_leave_the_title_alone() {
    let text = "Night Drive";
    let l = layout_uncached(text, &latin(), &ParagraphStyle::default());
    let a = Animator { position: (f32::NAN, 0.0), ..Default::default() };
    assert!(glyph_anims(&l, text, &a).is_empty());
    let a = Animator { scale: f32::INFINITY, ..Default::default() };
    assert!(glyph_anims(&l, text, &a).is_empty());
}
