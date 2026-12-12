//! Expressions for keyframed parameters: a small deterministic formula language.
//!
//! An expression is a short formula attached to a parameter. The keyframed value stays the base;
//! the expression sees it as `value` and returns the value the parameter actually has at the
//! playhead, so an expression can wiggle a keyframed move without replacing it.
//!
//! What an expression can see:
//!
//! - `time`: seconds at the playhead, relative to whatever the caller measures from (a clip's
//!   start for a layer's own parameters).
//! - `value`: the parameter's keyframed value at that time, a number or an array.
//! - `pi`, `e`.
//!
//! Numbers, arrays for point and colour rows (`[x, y]`), `+ - * / %`, comparisons, `&& || !`, a
//! ternary `a ? b : c`, parentheses, and these functions: `sin cos tan asin acos atan atan2 abs
//! floor ceil round sqrt sign exp log deg rad pow min max clamp linear ease wiggle random`.
//!
//! Arithmetic works component by component when either side is an array, so `value + [10, 0]`
//! moves a point and `value * 2` scales it. `wiggle(freq, amp)` and `random()` are pure functions
//! of the time and a seed the caller supplies, so a preview and an export of the same frame agree,
//! and two rows with the same formula do not move in lockstep.
//!
//! A malformed or failing expression returns an [`Error`]; the caller keeps the keyframed value
//! and shows the message, so a typo never breaks a frame.
//!
//! Expressions here are self-contained: they cannot read another layer or another property. That
//! needs the composition graph and is a separate step.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

use std::cell::RefCell;
use std::rc::Rc;

mod eval;
mod parse;
#[cfg(test)]
mod tests;

pub use parse::{Error, Program};

/// A value an expression computes: a number, or an array of numbers for a point or colour row.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Num(f64),
    Arr(Vec<f64>),
}

impl Value {
    /// The single number this value holds, for a one-dimensional row.
    ///
    /// # Errors
    /// An array of any length but one is not a single number.
    pub fn num(&self) -> Result<f64, Error> {
        match self {
            Value::Num(n) => Ok(*n),
            Value::Arr(v) if v.len() == 1 => Ok(v[0]),
            Value::Arr(v) => Err(Error::new(format!("this row needs one number, the expression gave {}", v.len()))),
        }
    }

    /// This value as a list of components: one for a number, one per element for an array.
    pub fn components(&self) -> Vec<f64> {
        match self {
            Value::Num(n) => vec![*n],
            Value::Arr(v) => v.clone(),
        }
    }
}

/// What an expression can see while it runs.
#[derive(Clone, Copy, Debug)]
pub struct Ctx<'a> {
    /// Seconds at the playhead, from the same origin the caller's ticks are measured from.
    pub time: f64,
    /// The parameter's keyframed value at that time.
    pub value: &'a Value,
    /// Seed for `wiggle` and `random`: two rows with the same formula move differently.
    pub seed: u64,
}

/// Evaluate `src` with `ctx`, reusing a parsed copy of recently used expressions.
///
/// # Errors
/// The expression does not parse, names something that does not exist, or is given values it
/// cannot work with.
pub fn eval(src: &str, ctx: &Ctx<'_>) -> Result<Value, Error> {
    let program = cached(src)?;
    program.eval(ctx)
}

/// How many parsed expressions a thread keeps. A project rarely has more than a handful, and the
/// cap keeps a long session from growing without bound.
const CACHE_LIMIT: usize = 64;

thread_local! {
    static CACHE: RefCell<Vec<(String, Rc<Program>)>> = const { RefCell::new(Vec::new()) };
}

fn cached(src: &str) -> Result<Rc<Program>, Error> {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((_, p)) = c.iter().find(|(s, _)| s == src) {
            return Ok(Rc::clone(p));
        }
        let program = Rc::new(Program::compile(src)?);
        if c.len() >= CACHE_LIMIT {
            c.remove(0);
        }
        c.push((src.to_string(), Rc::clone(&program)));
        Ok(program)
    })
}
