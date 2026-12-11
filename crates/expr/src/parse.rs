//! Turning an expression's text into a tree, and the error a bad one reports.

use std::fmt;

use crate::Ctx;
use crate::Value;
use crate::eval;

/// Why an expression did not parse or did not run.
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    /// What went wrong, in words a user can act on.
    pub message: String,
}

impl Error {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// A compiled expression, ready to run at any time.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    root: Expr,
}

impl Program {
    /// Parse `src`.
    ///
    /// # Errors
    /// The text is empty, ends early, or names something this language does not have.
    pub fn compile(src: &str) -> Result<Self, Error> {
        let tokens = lex(src)?;
        if tokens.is_empty() {
            return Err(Error::new("the expression is empty"));
        }
        let mut parser = Parser { tokens, at: 0, depth: 0 };
        let root = parser.ternary()?;
        match parser.peek() {
            None => Ok(Self { root }),
            Some(t) => Err(Error::new(format!("unexpected {} at the end", t.describe()))),
        }
    }

    /// Run this expression.
    ///
    /// # Errors
    /// A name or a function is given values it cannot work with.
    pub fn eval(&self, ctx: &Ctx<'_>) -> Result<Value, Error> {
        eval::eval(&self.root, ctx)
    }
}

/// The tree an expression's text becomes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Expr {
    Num(f64),
    Arr(Vec<Expr>),
    Name(String),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

/// The binary operators, in the order the parser builds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

impl BinOp {
    /// The operator as the user wrote it, for error messages.
    pub(crate) fn text(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::And => "&&",
            BinOp::Or => "||",
        }
    }
}

/// One piece of an expression's text.
#[derive(Clone, Debug, PartialEq)]
enum Token {
    Num(f64),
    Ident(String),
    /// An operator or bracket, kept as written.
    Op(&'static str),
}

impl Token {
    fn describe(&self) -> String {
        match self {
            Token::Num(n) => format!("the number {n}"),
            Token::Ident(name) => format!("'{name}'"),
            Token::Op(op) => format!("'{op}'"),
        }
    }
}

/// Every operator and bracket the lexer knows, longest first so `<=` wins over `<`.
const OPS: [&str; 20] = ["<=", ">=", "==", "!=", "&&", "||", "+", "-", "*", "/", "%", "(", ")", "[", "]", ",", "?", ":", "<", ">"];

fn lex(src: &str) -> Result<Vec<Token>, Error> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        if c.is_whitespace() {
            at += 1;
        } else if c.is_ascii_digit() || (c == '.' && chars.get(at + 1).is_some_and(char::is_ascii_digit)) {
            let (n, next) = number(&chars, at)?;
            out.push(Token::Num(n));
            at = next;
        } else if c.is_alphabetic() || c == '_' {
            let start = at;
            while at < chars.len() && (chars[at].is_alphanumeric() || chars[at] == '_') {
                at += 1;
            }
            out.push(Token::Ident(chars[start..at].iter().collect()));
        } else if c == '!' && chars.get(at + 1) == Some(&'=') {
            out.push(Token::Op("!="));
            at += 2;
        } else if c == '!' {
            out.push(Token::Op("!"));
            at += 1;
        } else if let Some(op) = OPS.iter().find(|op| starts_with(&chars, at, op)) {
            out.push(Token::Op(op));
            at += op.len();
        } else {
            return Err(Error::new(format!("unexpected character '{c}'")));
        }
    }
    Ok(out)
}

fn starts_with(chars: &[char], at: usize, op: &str) -> bool {
    op.chars().enumerate().all(|(i, c)| chars.get(at + i) == Some(&c))
}

/// Read a number at `at`, returning it and where it ends.
fn number(chars: &[char], at: usize) -> Result<(f64, usize), Error> {
    let mut end = at;
    while chars.get(end).is_some_and(|c| c.is_ascii_digit()) {
        end += 1;
    }
    if chars.get(end) == Some(&'.') {
        end += 1;
        while chars.get(end).is_some_and(|c| c.is_ascii_digit()) {
            end += 1;
        }
    }
    if matches!(chars.get(end), Some('e' | 'E')) {
        let mut exp = end + 1;
        if matches!(chars.get(exp), Some('+' | '-')) {
            exp += 1;
        }
        if chars.get(exp).is_some_and(char::is_ascii_digit) {
            end = exp;
            while chars.get(end).is_some_and(|c| c.is_ascii_digit()) {
                end += 1;
            }
        }
    }
    let text: String = chars[at..end].iter().collect();
    text.parse::<f64>().map(|n| (n, end)).map_err(|_| Error::new(format!("'{text}' is not a number")))
}

/// How deeply parentheses and calls may nest, so a hostile expression cannot exhaust the stack.
const MAX_DEPTH: u32 = 64;

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: u32,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn bump(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.at).cloned();
        if t.is_some() {
            self.at += 1;
        }
        t
    }

    /// Take the next token when it is `op`.
    fn eat(&mut self, op: &str) -> bool {
        match self.peek() {
            Some(Token::Op(o)) if *o == op => {
                self.at += 1;
                true
            }
            _ => false,
        }
    }

    /// `cond ? a : b`
    fn ternary(&mut self) -> Result<Expr, Error> {
        let cond = self.or()?;
        if !self.eat("?") {
            return Ok(cond);
        }
        let yes = self.ternary()?;
        if !self.eat(":") {
            return Err(Error::new("'?' needs a matching ':'"));
        }
        let no = self.ternary()?;
        Ok(Expr::Cond(Box::new(cond), Box::new(yes), Box::new(no)))
    }

    fn or(&mut self) -> Result<Expr, Error> {
        self.binary(&[BinOp::Or], Self::and)
    }

    fn and(&mut self) -> Result<Expr, Error> {
        self.binary(&[BinOp::And], Self::equality)
    }

    fn equality(&mut self) -> Result<Expr, Error> {
        self.binary(&[BinOp::Eq, BinOp::Ne], Self::comparison)
    }

    fn comparison(&mut self) -> Result<Expr, Error> {
        self.binary(&[BinOp::Lt, BinOp::Le, BinOp::Gt, BinOp::Ge], Self::additive)
    }

    fn additive(&mut self) -> Result<Expr, Error> {
        self.binary(&[BinOp::Add, BinOp::Sub], Self::multiplicative)
    }

    fn multiplicative(&mut self) -> Result<Expr, Error> {
        self.binary(&[BinOp::Mul, BinOp::Div, BinOp::Rem], Self::unary)
    }

    /// One precedence level: `next`, then any of `ops` with another `next`. Only this level's
    /// operators are taken, so `1 + 2 * 3` multiplies before it adds.
    fn binary(&mut self, ops: &[BinOp], next: fn(&mut Self) -> Result<Expr, Error>) -> Result<Expr, Error> {
        let mut lhs = next(self)?;
        while let Some(op) = self.take_binop(ops) {
            if self.peek().is_none() {
                return Err(Error::new(format!("expected a value after '{}'", op.text())));
            }
            let rhs = next(self)?;
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    /// The binary operator at the cursor when it is one of `ops`.
    fn take_binop(&mut self, ops: &[BinOp]) -> Option<BinOp> {
        let Some(Token::Op(o)) = self.peek().cloned() else { return None };
        let op = match o {
            "+" => BinOp::Add,
            "-" => BinOp::Sub,
            "*" => BinOp::Mul,
            "/" => BinOp::Div,
            "%" => BinOp::Rem,
            "<" => BinOp::Lt,
            "<=" => BinOp::Le,
            ">" => BinOp::Gt,
            ">=" => BinOp::Ge,
            "==" => BinOp::Eq,
            "!=" => BinOp::Ne,
            "&&" => BinOp::And,
            "||" => BinOp::Or,
            _ => return None,
        };
        if !ops.contains(&op) {
            return None;
        }
        self.at += 1;
        Some(op)
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        if self.eat("-") {
            return Ok(Expr::Neg(Box::new(self.nested()?)));
        }
        if self.eat("!") {
            return Ok(Expr::Not(Box::new(self.nested()?)));
        }
        self.nested()
    }

    /// Guard the recursion depth around one nested expression.
    fn nested(&mut self) -> Result<Expr, Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Error::new("the expression nests too deeply"));
        }
        let e = self.primary();
        self.depth -= 1;
        e
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        match self.bump() {
            None => Err(Error::new("expected a value")),
            Some(Token::Num(n)) => Ok(Expr::Num(n)),
            Some(Token::Ident(name)) if self.eat("(") => Ok(Expr::Call(name, self.args()?)),
            Some(Token::Ident(name)) => Ok(Expr::Name(name)),
            Some(Token::Op("(")) => {
                let e = self.ternary()?;
                if !self.eat(")") {
                    return Err(Error::new("missing ')'"));
                }
                Ok(e)
            }
            Some(Token::Op("[")) => Ok(Expr::Arr(self.list()?)),
            Some(t) => Err(Error::new(format!("expected a value, found {}", t.describe()))),
        }
    }

    /// The values of a call, after its `(`.
    fn args(&mut self) -> Result<Vec<Expr>, Error> {
        let mut out = Vec::new();
        if self.eat(")") {
            return Ok(out);
        }
        loop {
            out.push(self.ternary()?);
            if self.eat(",") {
                continue;
            }
            if self.eat(")") {
                return Ok(out);
            }
            return Err(Error::new("missing ')' after a function's values"));
        }
    }

    /// The values of a `[` list.
    fn list(&mut self) -> Result<Vec<Expr>, Error> {
        let mut out = Vec::new();
        if self.eat("]") {
            return Ok(out);
        }
        loop {
            out.push(self.ternary()?);
            if self.eat(",") {
                continue;
            }
            if self.eat("]") {
                return Ok(out);
            }
            return Err(Error::new("missing ']' in a list"));
        }
    }
}
