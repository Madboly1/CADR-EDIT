//! Running a parsed expression: values, operators and the function library.

use crate::Ctx;
use crate::Error;
use crate::Value;
use crate::parse::{BinOp, Expr};

pub(crate) fn eval(e: &Expr, ctx: &Ctx<'_>) -> Result<Value, Error> {
    match e {
        Expr::Num(n) => Ok(Value::Num(*n)),
        Expr::Arr(items) => Ok(Value::Arr(items.iter().map(|i| eval(i, ctx)?.num()).collect::<Result<Vec<_>, _>>()?)),
        Expr::Name(name) => named(name, ctx),
        Expr::Neg(x) => Ok(map(&eval(x, ctx)?, |n| -n)),
        Expr::Not(x) => Ok(Value::Num(if truthy(&eval(x, ctx)?) { 0.0 } else { 1.0 })),
        Expr::Bin(op, a, b) => binary(*op, a, b, ctx),
        Expr::Cond(c, yes, no) => {
            if truthy(&eval(c, ctx)?) {
                eval(yes, ctx)
            } else {
                eval(no, ctx)
            }
        }
        Expr::Call(name, args) => call(name, args, ctx),
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Num(n) => *n != 0.0,
        Value::Arr(a) => a.iter().any(|n| *n != 0.0),
    }
}

fn named(name: &str, ctx: &Ctx<'_>) -> Result<Value, Error> {
    match name {
        "time" => Ok(Value::Num(ctx.time)),
        "value" => Ok(ctx.value.clone()),
        "pi" => Ok(Value::Num(std::f64::consts::PI)),
        "e" => Ok(Value::Num(std::f64::consts::E)),
        _ => Err(Error::new(format!("unknown name '{name}'"))),
    }
}

fn binary(op: BinOp, a: &Expr, b: &Expr, ctx: &Ctx<'_>) -> Result<Value, Error> {
    match op {
        BinOp::And => return Ok(Value::Num(if truthy(&eval(a, ctx)?) && truthy(&eval(b, ctx)?) { 1.0 } else { 0.0 })),
        BinOp::Or => return Ok(Value::Num(if truthy(&eval(a, ctx)?) || truthy(&eval(b, ctx)?) { 1.0 } else { 0.0 })),
        _ => {}
    }
    let (x, y) = (eval(a, ctx)?, eval(b, ctx)?);
    let text = op.text();
    match op {
        BinOp::Add => zip(&x, &y, text, |p, q| p + q),
        BinOp::Sub => zip(&x, &y, text, |p, q| p - q),
        BinOp::Mul => zip(&x, &y, text, |p, q| p * q),
        BinOp::Div => zip(&x, &y, text, |p, q| p / q),
        BinOp::Rem => zip(&x, &y, text, |p, q| p % q),
        BinOp::Lt => compare(&x, &y, |p, q| p < q),
        BinOp::Le => compare(&x, &y, |p, q| p <= q),
        BinOp::Gt => compare(&x, &y, |p, q| p > q),
        BinOp::Ge => compare(&x, &y, |p, q| p >= q),
        BinOp::Eq => compare(&x, &y, |p, q| p == q),
        BinOp::Ne => compare(&x, &y, |p, q| p != q),
        BinOp::And | BinOp::Or => Ok(Value::Num(0.0)),
    }
}

/// A comparison of two single numbers, as 1 or 0.
fn compare(x: &Value, y: &Value, f: impl Fn(f64, f64) -> bool) -> Result<Value, Error> {
    Ok(Value::Num(if f(x.num()?, y.num()?) { 1.0 } else { 0.0 }))
}

/// Apply `f` component by component: a number pairs with every component of an array, and two
/// arrays must be the same length.
fn zip(x: &Value, y: &Value, op: &str, f: impl Fn(f64, f64) -> f64) -> Result<Value, Error> {
    match (x, y) {
        (Value::Num(a), Value::Num(b)) => Ok(Value::Num(f(*a, *b))),
        (Value::Num(a), Value::Arr(b)) => Ok(Value::Arr(b.iter().map(|v| f(*a, *v)).collect())),
        (Value::Arr(a), Value::Num(b)) => Ok(Value::Arr(a.iter().map(|v| f(*v, *b)).collect())),
        (Value::Arr(a), Value::Arr(b)) if a.len() == b.len() => Ok(Value::Arr(a.iter().zip(b).map(|(p, q)| f(*p, *q)).collect())),
        (Value::Arr(a), Value::Arr(b)) => Err(Error::new(format!("'{op}' needs two lists of the same length, not {} and {}", a.len(), b.len()))),
    }
}

/// Apply `f` to every component of a value.
fn map(x: &Value, f: impl Fn(f64) -> f64) -> Value {
    match x {
        Value::Num(n) => Value::Num(f(*n)),
        Value::Arr(a) => Value::Arr(a.iter().map(|v| f(*v)).collect()),
    }
}

fn call(name: &str, args: &[Expr], ctx: &Ctx<'_>) -> Result<Value, Error> {
    if let Some(f) = unary_fn(name) {
        let x = one(name, args, ctx)?;
        return Ok(map(&x, f));
    }
    match name {
        "wiggle" => wiggle(args, ctx),
        "random" => random(args, ctx),
        "linear" => between(name, args, ctx, false),
        "ease" => between(name, args, ctx, true),
        "clamp" => clamp(args, ctx),
        "pow" | "atan2" | "min" | "max" => pair(name, args, ctx),
        _ => Err(Error::new(format!("unknown name '{name}'"))),
    }
}

/// The functions that take one number and give one back.
fn unary_fn(name: &str) -> Option<fn(f64) -> f64> {
    let f: fn(f64) -> f64 = match name {
        "sin" => f64::sin,
        "cos" => f64::cos,
        "tan" => f64::tan,
        "asin" => f64::asin,
        "acos" => f64::acos,
        "atan" => f64::atan,
        "abs" => f64::abs,
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        "round" => f64::round,
        "sqrt" => f64::sqrt,
        "sign" => f64::signum,
        "exp" => f64::exp,
        "log" => f64::ln,
        "deg" => f64::to_degrees,
        "rad" => f64::to_radians,
        _ => return None,
    };
    Some(f)
}

fn arity(name: &str, got: usize, want: &str) -> Error {
    Error::new(format!("{name} takes {want} value{}, not {got}", if want == "1" { "" } else { "s" }))
}

/// One argument, evaluated.
fn one(name: &str, args: &[Expr], ctx: &Ctx<'_>) -> Result<Value, Error> {
    if args.len() != 1 {
        return Err(arity(name, args.len(), "1"));
    }
    eval(&args[0], ctx)
}

/// Two arguments, evaluated to numbers.
fn pair(name: &str, args: &[Expr], ctx: &Ctx<'_>) -> Result<Value, Error> {
    if args.len() != 2 {
        return Err(arity(name, args.len(), "2"));
    }
    let (a, b) = (eval(&args[0], ctx)?, eval(&args[1], ctx)?);
    let f: fn(f64, f64) -> f64 = match name {
        "pow" => f64::powf,
        "atan2" => f64::atan2,
        "min" => f64::min,
        _ => f64::max,
    };
    zip(&a, &b, name, f)
}

fn clamp(args: &[Expr], ctx: &Ctx<'_>) -> Result<Value, Error> {
    if args.len() != 3 {
        return Err(arity("clamp", args.len(), "3"));
    }
    let v = eval(&args[0], ctx)?;
    let lo = eval(&args[1], ctx)?;
    let hi = eval(&args[2], ctx)?;
    let floor = zip(&v, &lo, "clamp", f64::max)?;
    zip(&floor, &hi, "clamp", f64::min)
}

/// `linear(t, t0, t1, v0, v1)`, and `ease` with the smooth version of the same ramp.
fn between(name: &str, args: &[Expr], ctx: &Ctx<'_>, smooth: bool) -> Result<Value, Error> {
    if args.len() != 5 {
        return Err(arity(name, args.len(), "5"));
    }
    let t = eval(&args[0], ctx)?.num()?;
    let t0 = eval(&args[1], ctx)?.num()?;
    let t1 = eval(&args[2], ctx)?.num()?;
    let (v0, v1) = (eval(&args[3], ctx)?, eval(&args[4], ctx)?);
    let mut u = if (t1 - t0).abs() <= f64::EPSILON { if t < t0 { 0.0 } else { 1.0 } } else { (t - t0) / (t1 - t0) };
    u = u.clamp(0.0, 1.0);
    if smooth {
        u = u * u * (3.0 - 2.0 * u);
    }
    zip(&v0, &v1, name, |a, b| a + (b - a) * u)
}

/// `wiggle(freq, amp)`: the keyframed value plus a smooth noise that changes `freq` times a second.
fn wiggle(args: &[Expr], ctx: &Ctx<'_>) -> Result<Value, Error> {
    if args.len() != 2 {
        return Err(arity("wiggle", args.len(), "2"));
    }
    let freq = eval(&args[0], ctx)?.num()?;
    let amp = eval(&args[1], ctx)?.num()?;
    let x = ctx.time * freq;
    let base = ctx.value.clone();
    Ok(match base {
        Value::Num(v) => Value::Num(v + amp * noise(ctx.seed, x)),
        Value::Arr(vs) => {
            Value::Arr(vs.iter().enumerate().map(|(i, v)| v + amp * noise(ctx.seed ^ (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15), x)).collect())
        }
    })
}

/// `random()` changes with the time; `random(x)` is fixed for a given `x`.
fn random(args: &[Expr], ctx: &Ctx<'_>) -> Result<Value, Error> {
    match args.len() {
        0 => Ok(Value::Num(hash01(ctx.seed, (ctx.time * 1000.0).floor() as i64))),
        1 => {
            let x = eval(&args[0], ctx)?.num()?;
            Ok(Value::Num(hash01(ctx.seed ^ x.to_bits(), 0)))
        }
        n => Err(arity("random", n, "0 or 1")),
    }
}

/// A stable pseudo-random number in 0..1 from a seed and an index.
fn hash01(seed: u64, i: i64) -> f64 {
    let mut z = seed ^ (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

/// Smooth noise in -1..1, interpolating between whole steps of `x`.
fn noise(seed: u64, x: f64) -> f64 {
    let step = x.floor();
    let t = x - step;
    let a = hash01(seed, step as i64) * 2.0 - 1.0;
    let b = hash01(seed, step as i64 + 1) * 2.0 - 1.0;
    let s = t * t * (3.0 - 2.0 * t);
    a + (b - a) * s
}
