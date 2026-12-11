//! What an expression means, and what it says when it cannot mean anything.

use crate::Ctx;
use crate::Value;
use crate::eval;

fn at(time: f64, value: Value) -> Ctx<'static> {
    // Leaked once per test on purpose: the context borrows the base value, and the tests are short.
    let base: &'static Value = Box::leak(Box::new(value));
    Ctx { time, value: base, seed: 7 }
}

fn run(src: &str, time: f64, value: Value) -> Result<Value, String> {
    eval(src, &at(time, value)).map_err(|e| e.message)
}

fn num(src: &str) -> f64 {
    match run(src, 0.0, Value::Num(0.0)) {
        Ok(Value::Num(n)) => n,
        other => panic!("{src} gave {other:?}"),
    }
}

#[test]
fn arithmetic_follows_the_usual_precedence() {
    assert_eq!(num("1 + 2 * 3"), 7.0);
    assert_eq!(num("(1 + 2) * 3"), 9.0);
    assert_eq!(num("10 - 4 - 3"), 3.0);
    assert_eq!(num("-2 * 3"), -6.0);
    assert_eq!(num("7 % 4"), 3.0);
    assert_eq!(num("1e3 / 4"), 250.0);
}

#[test]
fn time_and_value_are_what_the_caller_supplies() {
    assert_eq!(run("time * 2", 3.0, Value::Num(0.0)), Ok(Value::Num(6.0)));
    assert_eq!(run("value + 5", 0.0, Value::Num(10.0)), Ok(Value::Num(15.0)));
}

#[test]
fn a_point_row_works_component_by_component() {
    let p = Value::Arr(vec![100.0, 200.0]);
    assert_eq!(run("value + [10, 0]", 0.0, p.clone()), Ok(Value::Arr(vec![110.0, 200.0])));
    assert_eq!(run("value * 2", 0.0, p.clone()), Ok(Value::Arr(vec![200.0, 400.0])));
    assert_eq!(run("[0, value]", 0.0, Value::Num(7.0)), Ok(Value::Arr(vec![0.0, 7.0])));
    assert!(run("value + [1, 2, 3]", 0.0, p).is_err(), "lists of different lengths do not add");
}

#[test]
fn comparisons_and_the_ternary_choose_between_values() {
    assert_eq!(num("time > 1 ? 10 : 20"), 20.0);
    assert_eq!(run("time > 1 ? 10 : 20", 2.0, Value::Num(0.0)), Ok(Value::Num(10.0)));
    assert_eq!(num("1 < 2 && 2 < 3"), 1.0);
    assert_eq!(num("1 > 2 || 2 < 3"), 1.0);
    assert_eq!(num("!(1 == 1)"), 0.0);
}

#[test]
fn the_function_library_computes_what_it_says() {
    assert_eq!(num("sin(0)"), 0.0);
    assert_eq!(num("abs(-4)"), 4.0);
    assert_eq!(num("floor(2.7)"), 2.0);
    assert_eq!(num("round(2.5)"), 3.0);
    assert_eq!(num("clamp(5, 0, 3)"), 3.0);
    assert_eq!(num("pow(2, 10)"), 1024.0);
    assert_eq!(num("min(3, 4)"), 3.0);
    assert_eq!(num("max(3, 4)"), 4.0);
    assert_eq!(num("linear(0.5, 0, 1, 0, 100)"), 50.0);
    assert_eq!(num("linear(-5, 0, 1, 0, 100)"), 0.0, "before the range holds the first value");
    assert_eq!(num("ease(0.5, 0, 1, 0, 100)"), 50.0);
    assert_eq!(run("linear(0.25, 0, 1, [0, 10], [100, 20])", 0.0, Value::Num(0.0)), Ok(Value::Arr(vec![25.0, 12.5])));
    assert_eq!(num("round(rad(180))"), 3.0);
}

#[test]
fn wiggle_is_the_value_plus_bounded_noise() {
    let base = Value::Arr(vec![100.0, 200.0]);
    let a = run("wiggle(2, 30)", 1.5, base.clone()).expect("wiggle runs");
    let b = run("wiggle(2, 30)", 1.5, base.clone()).expect("wiggle runs again");
    assert_eq!(a, b, "the same time and seed give the same wiggle, so preview and export agree");
    let Value::Arr(v) = a else { panic!("a point row wiggles to a point") };
    assert!((v[0] - 100.0).abs() <= 30.0 && (v[1] - 200.0).abs() <= 30.0, "the noise stays inside the amplitude: {v:?}");
    assert_ne!(v[0], v[1], "the two components do not move together");
    let later = run("wiggle(2, 30)", 1.6, base).expect("wiggle runs");
    assert_ne!(later, Value::Arr(v), "it moves with time");
}

#[test]
fn two_rows_with_the_same_formula_do_not_move_together() {
    let base = Value::Num(0.0);
    let one = Ctx { time: 1.0, value: &base, seed: 1 };
    let two = Ctx { time: 1.0, value: &base, seed: 2 };
    let a = eval("wiggle(1, 10)", &one).expect("wiggle runs");
    let b = eval("wiggle(1, 10)", &two).expect("wiggle runs");
    assert_ne!(a, b, "the seed is what keeps two rows apart");
}

#[test]
fn random_is_stable_for_a_given_time() {
    assert_eq!(run("random()", 2.0, Value::Num(0.0)), run("random()", 2.0, Value::Num(0.0)));
    assert_eq!(run("random(5)", 2.0, Value::Num(0.0)), run("random(5)", 9.0, Value::Num(0.0)));
    assert_ne!(run("random(5)", 2.0, Value::Num(0.0)), run("random(6)", 2.0, Value::Num(0.0)));
    let Value::Num(n) = run("random(5)", 0.0, Value::Num(0.0)).expect("random runs") else { panic!("random is a number") };
    assert!((0.0..1.0).contains(&n), "random stays in 0..1: {n}");
}

#[test]
fn a_broken_expression_says_what_is_wrong() {
    assert_eq!(run("time*10 +", 0.0, Value::Num(0.0)), Err("expected a value after '+'".into()));
    assert_eq!(run("", 0.0, Value::Num(0.0)), Err("the expression is empty".into()));
    assert_eq!(run("wiggle(1)", 0.0, Value::Num(0.0)), Err("wiggle takes 2 values, not 1".into()));
    assert_eq!(run("nope(1)", 0.0, Value::Num(0.0)), Err("unknown name 'nope'".into()));
    assert_eq!(run("1 + nope", 0.0, Value::Num(0.0)), Err("unknown name 'nope'".into()));
    assert_eq!(run("(1 + 2", 0.0, Value::Num(0.0)), Err("missing ')'".into()));
    assert_eq!(run("1 $ 2", 0.0, Value::Num(0.0)), Err("unexpected character '$'".into()));
    assert_eq!(run("1 2", 0.0, Value::Num(0.0)), Err("unexpected the number 2 at the end".into()));
    let deep = format!("{}1{}", "(".repeat(200), ")".repeat(200));
    assert_eq!(run(&deep, 0.0, Value::Num(0.0)), Err("the expression nests too deeply".into()));
}

#[test]
fn a_value_that_is_not_one_number_says_so() {
    let two = Value::Arr(vec![1.0, 2.0]);
    assert!(two.num().is_err());
    assert_eq!(Value::Num(3.0).num(), Ok(3.0));
    assert_eq!(Value::Arr(vec![3.0]).num(), Ok(3.0));
}
