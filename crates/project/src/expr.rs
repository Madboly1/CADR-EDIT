//! Expressions on parameters: the value a row has when a formula is attached to it.
//!
//! The keyframed value stays the base. The expression sees it as `value` and the time as `time`,
//! and the result is what the row actually is at the playhead. A formula that does not parse or
//! does not run leaves the keyframed value in place and reports why, so a typo never breaks a
//! frame or an export.

use filmcraft_expr::Ctx;
use filmcraft_expr::Value;
use filmcraft_geom::Vec2;
use filmcraft_time::Tick;

use crate::keyframe::ParamValue;

/// The value `base` has at `t` under `src`, or `base` itself when the expression fails.
pub(crate) fn apply(base: ParamValue, src: &str, t: Tick) -> ParamValue {
    match compute(&base, src, t) {
        Ok(v) => v,
        Err(_) => base,
    }
}

/// The value `base` has at `t` under `src`.
///
/// # Errors
/// The expression fails, or this kind of row cannot carry one yet.
pub(crate) fn compute(base: &ParamValue, src: &str, t: Tick) -> Result<ParamValue, String> {
    let value = to_value(base).ok_or_else(|| "expressions do not work on this row yet".to_string())?;
    let ctx = Ctx { time: t.seconds(), value: &value, seed: seed(src, &value) };
    let out = filmcraft_expr::eval(src, &ctx).map_err(|e| e.message)?;
    from_value(base, &out)
}

/// Why `src` does not work on `base` at `t`, for the row to show under its line.
pub(crate) fn error(base: &ParamValue, src: &str, t: Tick) -> Option<String> {
    compute(base, src, t).err()
}

/// The rows an expression can drive: numbers, points and colours.
fn to_value(v: &ParamValue) -> Option<Value> {
    match v {
        ParamValue::Float(n) => Some(Value::Num(*n)),
        ParamValue::Vec2(p) => Some(Value::Arr(vec![p.x, p.y])),
        ParamValue::Color(c) => Some(Value::Arr(c.iter().map(|x| f64::from(*x)).collect())),
        _ => None,
    }
}

fn from_value(base: &ParamValue, v: &Value) -> Result<ParamValue, String> {
    match base {
        ParamValue::Float(_) => Ok(ParamValue::Float(v.num().map_err(|e| e.message)?)),
        ParamValue::Vec2(_) => {
            let c = v.components();
            if c.len() != 2 {
                return Err(format!("this row needs two numbers, the expression gave {}", c.len()));
            }
            Ok(ParamValue::Vec2(Vec2::new(c[0], c[1])))
        }
        ParamValue::Color(_) => {
            let c = v.components();
            if c.len() != 4 {
                return Err(format!("a colour needs four numbers, the expression gave {}", c.len()));
            }
            let ch = |n: f64| n.clamp(0.0, 1.0) as f32;
            Ok(ParamValue::Color([ch(c[0]), ch(c[1]), ch(c[2]), ch(c[3])]))
        }
        other => Err(format!("expressions do not work on this row yet ({other:?})")),
    }
}

/// A seed that keeps two rows with the same formula apart: the formula's text and the row's value.
fn seed(src: &str, value: &Value) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: u8| {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100_0000_01b3);
    };
    for b in src.as_bytes() {
        eat(*b);
    }
    for c in value.components() {
        for b in c.to_bits().to_le_bytes() {
            eat(b);
        }
    }
    h
}
