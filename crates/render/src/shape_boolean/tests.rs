use super::*;

/// A square outline, clockwise on screen.
fn square(x: f32, y: f32, w: f32) -> Vec<[f32; 2]> {
    vec![[x, y], [x + w, y], [x + w, y + w], [x, y + w]]
}

/// The total area of the loops, holes counted negative (a hole runs the other way round).
fn area(loops: &[Vec<[f32; 2]>]) -> f32 {
    let mut total = 0.0;
    for l in loops {
        let n = l.len();
        let mut a = 0.0;
        for i in 0..n {
            let p = l[i];
            let q = l[(i + 1) % n];
            a += p[0] * q[1] - q[0] * p[1];
        }
        total += a / 2.0;
    }
    total.abs()
}

#[test]
fn two_overlapping_squares_merge_the_four_ways() {
    // A covers 0..100, B covers 50..150: they share the 50×50 corner
    let a = square(0.0, 0.0, 100.0);
    let b = square(50.0, 50.0, 100.0);
    let add = merge(&a, &b, BoolOp::Add);
    assert!((area(&add) - 17_500.0).abs() < 1.0, "add: {} {add:?}", area(&add));
    let cut = merge(&a, &b, BoolOp::Subtract);
    assert!((area(&cut) - 7_500.0).abs() < 1.0, "subtract: {} {cut:?}", area(&cut));
    let both = merge(&a, &b, BoolOp::Intersect);
    assert!((area(&both) - 2_500.0).abs() < 1.0, "intersect: {} {both:?}", area(&both));
    let xor = merge(&a, &b, BoolOp::Exclude);
    assert!((area(&xor) - 15_000.0).abs() < 1.0, "exclude: {} {xor:?}", area(&xor));
    assert_eq!(add.len(), 1, "the union of two overlapping squares is one loop: {add:?}");
}

#[test]
fn separate_squares_stay_separate_and_share_nothing() {
    let a = square(0.0, 0.0, 100.0);
    let b = square(300.0, 0.0, 100.0);
    let add = merge(&a, &b, BoolOp::Add);
    assert_eq!(add.len(), 2, "two islands: {add:?}");
    assert!((area(&add) - 20_000.0).abs() < 1.0, "add: {}", area(&add));
    assert!(merge(&a, &b, BoolOp::Intersect).is_empty(), "nothing in common");
    let cut = merge(&a, &b, BoolOp::Subtract);
    assert!((area(&cut) - 10_000.0).abs() < 1.0, "subtract keeps A: {}", area(&cut));
    let xor = merge(&a, &b, BoolOp::Exclude);
    assert!((area(&xor) - 20_000.0).abs() < 1.0, "exclude keeps both: {}", area(&xor));
}

#[test]
fn a_shape_inside_another_is_cut_out_of_it() {
    let a = square(0.0, 0.0, 100.0);
    let b = square(25.0, 25.0, 50.0);
    let cut = merge(&a, &b, BoolOp::Subtract);
    assert_eq!(cut.len(), 2, "the square and its hole: {cut:?}");
    assert!((area(&cut) - 7_500.0).abs() < 1.0, "A minus B: {}", area(&cut));
    let add = merge(&a, &b, BoolOp::Add);
    assert!((area(&add) - 10_000.0).abs() < 1.0, "the union is just A: {}", area(&add));
    let both = merge(&a, &b, BoolOp::Intersect);
    assert!((area(&both) - 2_500.0).abs() < 1.0, "the intersection is just B: {}", area(&both));
}

#[test]
fn a_point_knows_whether_it_is_inside() {
    let s = square(0.0, 0.0, 100.0);
    assert!(inside_outline(&s, [50.0, 50.0]));
    assert!(!inside_outline(&s, [150.0, 50.0]));
    assert!(!inside_outline(&s, [-1.0, 50.0]));
}
