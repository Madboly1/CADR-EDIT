//! Whitelist SVG reader for vector graphics (stage 1: parse and validate only).
//!
//! Turns an SVG document into plain filled/stroked shapes made of move, line and cubic segments,
//! with every transform already applied. It is a reader for a small, safe subset, not a renderer:
//! it never runs scripts, never follows references and never touches the network or the disk.
//!
//! Accepted: `svg` (root), `g`, `path`, `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon`;
//! `title`, `desc`, `metadata` and `defs` are skipped. Presentation attributes (and a `style`
//! attribute with the same properties): `fill`, `stroke`, `stroke-width`, `opacity`,
//! `fill-opacity`, `stroke-opacity`, `fill-rule`, `transform`. Colours are hex, `rgb()`/`rgba()`
//! and a few names. Everything else is refused with a clear error rather than half-rendered:
//! scripts, `foreignObject`, images, `use`, external references (`href`), event attributes,
//! DOCTYPE/entities/CDATA, gradients, clipping, filters, text and animation.
//!
//! Original implementation for FilmCraft.

use crate::raster::{self, Path, Xform};
use std::fmt;

/// Largest accepted document (bytes).
pub const MAX_BYTES: usize = 2_000_000;
/// Deepest accepted element nesting.
pub const MAX_DEPTH: usize = 32;
/// Most elements in one document.
pub const MAX_ELEMENTS: usize = 5_000;
/// Most path segments in one document.
pub const MAX_SEGMENTS: usize = 200_000;
/// Coordinates beyond this magnitude are refused.
const MAX_COORD: f32 = 1.0e7;
/// Control-point distance for a quarter circle as a cubic.
const KAPPA: f32 = 0.552_284_8;

/// Why a document was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SvgError {
    /// The document is larger than [`MAX_BYTES`].
    TooLarge,
    /// The XML or a value in it could not be read.
    Malformed(String),
    /// Something that could run code or reach outside the document (never allowed).
    Forbidden(String),
    /// Valid SVG that this reader does not support.
    Unsupported(String),
    /// A size limit was exceeded.
    Limit(&'static str),
}

impl fmt::Display for SvgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SvgError::TooLarge => write!(f, "SVG is larger than {MAX_BYTES} bytes"),
            SvgError::Malformed(m) => write!(f, "malformed SVG: {m}"),
            SvgError::Forbidden(m) => write!(f, "forbidden in SVG: {m}"),
            SvgError::Unsupported(m) => write!(f, "unsupported SVG feature: {m}"),
            SvgError::Limit(m) => write!(f, "SVG limit exceeded: {m}"),
        }
    }
}

impl std::error::Error for SvgError {}

type Res<T> = Result<T, SvgError>;

fn malformed<T>(m: &str) -> Res<T> {
    Err(SvgError::Malformed(m.to_string()))
}

/// One path segment in absolute document coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    /// Control 1, control 2, end.
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// An 8-bit straight-alpha colour (opacity already folded into alpha).
pub type Rgba = [u8; 4];

/// One drawable shape.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgShape {
    pub segs: Vec<Seg>,
    pub fill: Option<Rgba>,
    pub stroke: Option<Rgba>,
    /// Stroke width in document units (transform scale applied).
    pub stroke_width: f32,
    pub even_odd: bool,
}

impl SvgShape {
    /// The outline as a flattened rasteriser path (curves flattened at `detail`, 1.0 = normal).
    pub fn to_path(&self, detail: f32) -> Path {
        let mut p = Path::new();
        p.detail = detail;
        for s in &self.segs {
            match *s {
                Seg::Move(x, y) => p.move_to(x, y),
                Seg::Line(x, y) => p.line_to(x, y),
                Seg::Cubic(a, b, c, d, x, y) => p.cubic_to(a, b, c, d, x, y),
                Seg::Close => p.close(),
            }
        }
        p.close();
        p
    }
}

/// A parsed document: its size (from `viewBox`, else `width`/`height`) and shapes in paint order.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgDoc {
    pub width: f32,
    pub height: f32,
    pub shapes: Vec<SvgShape>,
}

// ---------------------------------------------------------------------------------------------
// XML tokenising

struct Attr {
    name: String,
    value: String,
}

enum Tok {
    Open { name: String, attrs: Vec<Attr>, empty: bool },
    Close(String),
}

struct Lexer<'a> {
    s: &'a str,
    i: usize,
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')
}

fn decode_entities(v: &str) -> Res<String> {
    if !v.contains('&') {
        return Ok(v.to_string());
    }
    let mut out = String::with_capacity(v.len());
    let mut rest = v;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let Some(end) = rest.find(';') else { return malformed("unterminated entity") };
        let rep = match &rest[1..end] {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => return Err(SvgError::Forbidden("entity reference".into())),
        };
        out.push(rep);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

impl<'a> Lexer<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn skip_ws(&mut self) {
        let t = self.rest().trim_start();
        self.i = self.s.len() - t.len();
    }

    fn take_name(&mut self) -> Res<String> {
        let r = self.rest();
        let n = r.find(|c: char| !is_name_char(c)).unwrap_or(r.len());
        if n == 0 {
            return malformed("expected a name");
        }
        self.i += n;
        Ok(r[..n].to_string())
    }

    fn skip_past(&mut self, end: &str, what: &str) -> Res<()> {
        match self.rest().find(end) {
            Some(p) => {
                self.i += p + end.len();
                Ok(())
            }
            None => malformed(what),
        }
    }

    /// Next element tag, or `None` at the end of the document.
    fn next(&mut self) -> Res<Option<Tok>> {
        loop {
            let Some(p) = self.rest().find('<') else { return Ok(None) };
            self.i += p;
            let r = self.rest();
            if r.starts_with("<!--") {
                self.skip_past("-->", "unterminated comment")?;
            } else if r.starts_with("<?") {
                self.skip_past("?>", "unterminated processing instruction")?;
            } else if r.starts_with("<!") {
                return Err(SvgError::Forbidden("DOCTYPE, entity or CDATA section".into()));
            } else if r.starts_with("</") {
                self.i += 2;
                let name = self.take_name()?;
                self.skip_ws();
                if !self.rest().starts_with('>') {
                    return malformed("bad closing tag");
                }
                self.i += 1;
                return Ok(Some(Tok::Close(name)));
            } else {
                return self.open_tag().map(Some);
            }
        }
    }

    fn open_tag(&mut self) -> Res<Tok> {
        self.i += 1;
        let name = self.take_name()?;
        let mut attrs = Vec::new();
        loop {
            self.skip_ws();
            let r = self.rest();
            if r.starts_with("/>") {
                self.i += 2;
                return Ok(Tok::Open { name, attrs, empty: true });
            }
            if r.starts_with('>') {
                self.i += 1;
                return Ok(Tok::Open { name, attrs, empty: false });
            }
            if r.is_empty() {
                return malformed("unterminated tag");
            }
            attrs.push(self.attr()?);
        }
    }

    fn attr(&mut self) -> Res<Attr> {
        let name = self.take_name()?;
        self.skip_ws();
        if !self.rest().starts_with('=') {
            return malformed("attribute without a value");
        }
        self.i += 1;
        self.skip_ws();
        let q = match self.rest().chars().next() {
            Some(c @ ('"' | '\'')) => c,
            _ => return malformed("attribute value must be quoted"),
        };
        self.i += 1;
        let Some(end) = self.rest().find(q) else { return malformed("unterminated attribute value") };
        let raw = &self.rest()[..end];
        if raw.contains('<') {
            return malformed("'<' in attribute value");
        }
        let value = decode_entities(raw)?;
        self.i += end + 1;
        Ok(Attr { name, value })
    }
}

// ---------------------------------------------------------------------------------------------
// Numbers, lengths, colours, transforms

struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn new(s: &'a str) -> Self {
        Self { s: s.as_bytes(), i: 0 }
    }

    fn skip_sep(&mut self) {
        while self.i < self.s.len() && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',') {
            self.i += 1;
        }
    }

    fn at_end(&mut self) -> bool {
        self.skip_sep();
        self.i >= self.s.len()
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn digits(&mut self) -> usize {
        let st = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        self.i - st
    }

    fn exponent(&mut self) {
        if !matches!(self.peek(), Some(b'e' | b'E')) {
            return;
        }
        let save = self.i;
        self.i += 1;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.i += 1;
        }
        if self.digits() == 0 {
            self.i = save;
        }
    }

    fn num(&mut self) -> Option<f32> {
        self.skip_sep();
        let st = self.i;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.i += 1;
        }
        let mut n = self.digits();
        if self.peek() == Some(b'.') {
            self.i += 1;
            n += self.digits();
        }
        if n == 0 {
            self.i = st;
            return None;
        }
        self.exponent();
        let v: f32 = std::str::from_utf8(&self.s[st..self.i]).ok()?.parse().ok()?;
        v.is_finite().then_some(v)
    }

    fn flag(&mut self) -> Option<bool> {
        self.skip_sep();
        let c = self.peek()?;
        if c == b'0' || c == b'1' {
            self.i += 1;
            Some(c == b'1')
        } else {
            None
        }
    }

    fn pt(&mut self, ox: f32, oy: f32) -> Option<(f32, f32)> {
        let x = self.num()?;
        let y = self.num()?;
        Some((x + ox, y + oy))
    }
}

/// A plain number or a `px` length.
fn parse_len(s: &str) -> Option<f32> {
    let t = s.trim();
    let t = t.strip_suffix("px").unwrap_or(t);
    let v: f32 = t.trim().parse().ok()?;
    v.is_finite().then_some(v)
}

fn parse_unit(s: &str) -> Option<f32> {
    let t = s.trim();
    let v = match t.strip_suffix('%') {
        Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
        None => t.parse::<f32>().ok()?,
    };
    v.is_finite().then(|| v.clamp(0.0, 1.0))
}

fn hex_rgba(h: &str) -> Option<Rgba> {
    if !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let d = |i: usize| u8::from_str_radix(&h[i..i + 1], 16).ok().map(|v| v * 17);
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    match h.len() {
        3 => Some([d(0)?, d(1)?, d(2)?, 255]),
        4 => Some([d(0)?, d(1)?, d(2)?, d(3)?]),
        6 => Some([b(0)?, b(2)?, b(4)?, 255]),
        8 => Some([b(0)?, b(2)?, b(4)?, b(6)?]),
        _ => None,
    }
}

fn channel(s: &str) -> Option<u8> {
    let t = s.trim();
    let v = match t.strip_suffix('%') {
        Some(p) => p.trim().parse::<f32>().ok()? * 2.55,
        None => t.parse::<f32>().ok()?,
    };
    v.is_finite().then(|| v.round().clamp(0.0, 255.0) as u8)
}

fn func_rgba(body: &str) -> Option<Rgba> {
    let inner = body.strip_suffix(')')?;
    let parts: Vec<&str> = inner.split([',', ' ', '/']).filter(|p| !p.is_empty()).collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let a = match parts.get(3) {
        Some(p) => (parse_unit(p)? * 255.0).round() as u8,
        None => 255,
    };
    Some([channel(parts[0])?, channel(parts[1])?, channel(parts[2])?, a])
}

fn named_rgba(n: &str) -> Option<Rgba> {
    Some(match n {
        "black" | "currentcolor" => [0, 0, 0, 255],
        "white" => [255, 255, 255, 255],
        "red" => [255, 0, 0, 255],
        "green" => [0, 128, 0, 255],
        "blue" => [0, 0, 255, 255],
        "yellow" => [255, 255, 0, 255],
        "orange" => [255, 165, 0, 255],
        "purple" => [128, 0, 128, 255],
        "gray" | "grey" => [128, 128, 128, 255],
        "cyan" | "aqua" => [0, 255, 255, 255],
        "magenta" | "fuchsia" => [255, 0, 255, 255],
        "transparent" => [0, 0, 0, 0],
        _ => return None,
    })
}

/// `Ok(None)` means `none`; any reference such as `url(#grad)` is refused.
fn parse_paint(s: &str) -> Res<Option<Rgba>> {
    let t = s.trim().to_ascii_lowercase();
    if t == "none" {
        return Ok(None);
    }
    let c = if let Some(h) = t.strip_prefix('#') {
        hex_rgba(h)
    } else if let Some(b) = t.strip_prefix("rgba(").or_else(|| t.strip_prefix("rgb(")) {
        func_rgba(b)
    } else {
        named_rgba(&t)
    };
    match c {
        Some(c) => Ok(Some(c)),
        None if t.contains("url(") => Err(SvgError::Unsupported("paint server or reference (gradient, pattern)".into())),
        None => Err(SvgError::Unsupported(format!("colour value '{}'", t.chars().take(24).collect::<String>()))),
    }
}

fn rotate_about(deg: f32, cx: f32, cy: f32) -> Xform {
    let (s, c) = deg.to_radians().sin_cos();
    let r = [c, s, -s, c, 0.0, 0.0];
    let pre = [1.0, 0.0, 0.0, 1.0, cx, cy];
    let post = [1.0, 0.0, 0.0, 1.0, -cx, -cy];
    raster::compose(&pre, &raster::compose(&r, &post))
}

fn one_transform(name: &str, a: &[f32]) -> Option<Xform> {
    let n = a.len();
    Some(match (name, n) {
        ("matrix", 6) => [a[0], a[1], a[2], a[3], a[4], a[5]],
        ("translate", 1) => [1.0, 0.0, 0.0, 1.0, a[0], 0.0],
        ("translate", 2) => [1.0, 0.0, 0.0, 1.0, a[0], a[1]],
        ("scale", 1) => [a[0], 0.0, 0.0, a[0], 0.0, 0.0],
        ("scale", 2) => [a[0], 0.0, 0.0, a[1], 0.0, 0.0],
        ("rotate", 1) => rotate_about(a[0], 0.0, 0.0),
        ("rotate", 3) => rotate_about(a[0], a[1], a[2]),
        ("skewX", 1) => [1.0, 0.0, a[0].to_radians().tan(), 1.0, 0.0, 0.0],
        ("skewY", 1) => [1.0, a[0].to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
        _ => return None,
    })
}

fn parse_transform(s: &str) -> Res<Xform> {
    let mut m = raster::IDENTITY;
    let mut rest = s.trim();
    while !rest.is_empty() {
        let Some(open) = rest.find('(') else { return malformed("transform") };
        let Some(close) = rest.find(')') else { return malformed("transform") };
        if close < open {
            return malformed("transform");
        }
        let name = rest[..open].trim().trim_start_matches(',').trim();
        let mut rd = Reader::new(&rest[open + 1..close]);
        let mut args = Vec::new();
        while !rd.at_end() {
            match rd.num() {
                Some(v) => args.push(v),
                None => return malformed("transform number"),
            }
        }
        let Some(t) = one_transform(name, &args) else {
            return Err(SvgError::Unsupported(format!("transform '{}'", name.chars().take(16).collect::<String>())));
        };
        m = raster::compose(&m, &t);
        rest = rest[close + 1..].trim_start().trim_start_matches(',').trim_start();
    }
    Ok(m)
}

// ---------------------------------------------------------------------------------------------
// Style inheritance

#[derive(Clone, Debug)]
struct Style {
    xf: Xform,
    fill: Option<Rgba>,
    stroke: Option<Rgba>,
    stroke_width: f32,
    opacity: f32,
    fill_opacity: f32,
    stroke_opacity: f32,
    even_odd: bool,
}

impl Style {
    fn root() -> Self {
        Self {
            xf: raster::IDENTITY,
            fill: Some([0, 0, 0, 255]),
            stroke: None,
            stroke_width: 1.0,
            opacity: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            even_odd: false,
        }
    }

    /// Apply one presentation property (from an attribute or a `style` declaration).
    fn set(&mut self, name: &str, v: &str) -> Res<()> {
        match name {
            "fill" => self.fill = parse_paint(v)?,
            "stroke" => self.stroke = parse_paint(v)?,
            "stroke-width" => match parse_len(v) {
                Some(w) if w >= 0.0 => self.stroke_width = w,
                _ => return malformed("stroke-width"),
            },
            "opacity" => self.opacity *= parse_unit(v).ok_or_else(|| SvgError::Malformed("opacity".into()))?,
            "fill-opacity" => self.fill_opacity = parse_unit(v).ok_or_else(|| SvgError::Malformed("fill-opacity".into()))?,
            "stroke-opacity" => self.stroke_opacity = parse_unit(v).ok_or_else(|| SvgError::Malformed("stroke-opacity".into()))?,
            "fill-rule" => self.even_odd = v.trim() == "evenodd",
            "transform" => self.xf = raster::compose(&self.xf, &parse_transform(v)?),
            _ => {}
        }
        Ok(())
    }

    fn with_attrs(&self, attrs: &[Attr]) -> Res<Style> {
        let mut st = self.clone();
        st.opacity = self.opacity;
        let mut own_opacity = 1.0;
        for a in attrs {
            if a.name == "style" {
                for decl in a.value.split(';') {
                    if let Some((k, v)) = decl.split_once(':') {
                        st.set_checked(k.trim(), v, &mut own_opacity)?;
                    }
                }
            }
        }
        for a in attrs {
            if a.name != "style" {
                st.set_checked(&a.name, &a.value, &mut own_opacity)?;
            }
        }
        st.opacity *= own_opacity;
        Ok(st)
    }

    fn set_checked(&mut self, name: &str, v: &str, own_opacity: &mut f32) -> Res<()> {
        if name == "opacity" {
            *own_opacity *= parse_unit(v).ok_or_else(|| SvgError::Malformed("opacity".into()))?;
            return Ok(());
        }
        self.set(name, v)
    }

    fn rgba(c: Option<Rgba>, op: f32) -> Option<Rgba> {
        c.map(|c| [c[0], c[1], c[2], (f32::from(c[3]) * op).round().clamp(0.0, 255.0) as u8])
    }
}

// ---------------------------------------------------------------------------------------------
// Path data

struct PathState {
    segs: Vec<Seg>,
    cur: (f32, f32),
    start: (f32, f32),
    last_c: Option<(f32, f32)>,
    last_q: Option<(f32, f32)>,
}

impl PathState {
    fn new() -> Self {
        Self { segs: Vec::new(), cur: (0.0, 0.0), start: (0.0, 0.0), last_c: None, last_q: None }
    }

    fn mv(&mut self, p: (f32, f32)) {
        self.segs.push(Seg::Move(p.0, p.1));
        self.cur = p;
        self.start = p;
        self.last_c = None;
        self.last_q = None;
    }

    fn line(&mut self, p: (f32, f32)) {
        self.segs.push(Seg::Line(p.0, p.1));
        self.cur = p;
        self.last_c = None;
        self.last_q = None;
    }

    fn cubic(&mut self, a: (f32, f32), b: (f32, f32), p: (f32, f32)) {
        self.segs.push(Seg::Cubic(a.0, a.1, b.0, b.1, p.0, p.1));
        self.cur = p;
        self.last_c = Some(b);
        self.last_q = None;
    }

    fn quad(&mut self, q: (f32, f32), p: (f32, f32)) {
        let c = self.cur;
        let a = (c.0 + 2.0 / 3.0 * (q.0 - c.0), c.1 + 2.0 / 3.0 * (q.1 - c.1));
        let b = (p.0 + 2.0 / 3.0 * (q.0 - p.0), p.1 + 2.0 / 3.0 * (q.1 - p.1));
        self.cubic(a, b, p);
        self.last_c = None;
        self.last_q = Some(q);
    }

    fn close(&mut self) {
        self.segs.push(Seg::Close);
        self.cur = self.start;
        self.last_c = None;
        self.last_q = None;
    }

    fn reflect(&self, ctrl: Option<(f32, f32)>) -> (f32, f32) {
        match ctrl {
            Some(c) => (2.0 * self.cur.0 - c.0, 2.0 * self.cur.1 - c.1),
            None => self.cur,
        }
    }

    fn arc(&mut self, rd: &mut Reader, ox: f32, oy: f32) -> Option<()> {
        let rx = rd.num()?;
        let ry = rd.num()?;
        let rot = rd.num()?;
        let large = rd.flag()?;
        let sweep = rd.flag()?;
        let p = rd.pt(ox, oy)?;
        let from = self.cur;
        arc_to_cubics(from, (rx, ry), rot, (large, sweep), p, &mut self.segs);
        self.cur = p;
        self.last_c = None;
        self.last_q = None;
        Some(())
    }

    fn curve_cmd(&mut self, cmd: u8, rd: &mut Reader, ox: f32, oy: f32) -> Option<()> {
        match cmd {
            b'C' => {
                let (a, b, p) = (rd.pt(ox, oy)?, rd.pt(ox, oy)?, rd.pt(ox, oy)?);
                self.cubic(a, b, p);
            }
            b'S' => {
                let (b, p) = (rd.pt(ox, oy)?, rd.pt(ox, oy)?);
                let a = self.reflect(self.last_c);
                self.cubic(a, b, p);
            }
            b'Q' => {
                let (q, p) = (rd.pt(ox, oy)?, rd.pt(ox, oy)?);
                self.quad(q, p);
            }
            b'T' => {
                let p = rd.pt(ox, oy)?;
                let q = self.reflect(self.last_q);
                self.quad(q, p);
            }
            _ => return self.arc(rd, ox, oy),
        }
        Some(())
    }

    fn command(&mut self, cmd: u8, rd: &mut Reader) -> Option<()> {
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { self.cur } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            b'M' => {
                let p = rd.pt(ox, oy)?;
                self.mv(p);
            }
            b'L' => {
                let p = rd.pt(ox, oy)?;
                self.line(p);
            }
            b'H' => {
                let x = rd.num()? + ox;
                self.line((x, self.cur.1));
            }
            b'V' => {
                let y = rd.num()? + oy;
                self.line((self.cur.0, y));
            }
            b'C' | b'S' | b'Q' | b'T' | b'A' => return self.curve_cmd(cmd.to_ascii_uppercase(), rd, ox, oy),
            _ => return None,
        }
        Some(())
    }
}

fn arc_point(c: (f32, f32), r: (f32, f32), cs: (f32, f32), a: f32) -> (f32, f32) {
    let (sa, ca) = a.sin_cos();
    (c.0 + r.0 * ca * cs.0 - r.1 * sa * cs.1, c.1 + r.0 * ca * cs.1 + r.1 * sa * cs.0)
}

fn arc_deriv(r: (f32, f32), cs: (f32, f32), a: f32) -> (f32, f32) {
    let (sa, ca) = a.sin_cos();
    (-r.0 * sa * cs.0 - r.1 * ca * cs.1, -r.0 * sa * cs.1 + r.1 * ca * cs.0)
}

/// Elliptical arc (SVG endpoint form) to cubic segments of at most a quarter turn each.
fn arc_to_cubics(from: (f32, f32), r: (f32, f32), rot_deg: f32, flags: (bool, bool), to: (f32, f32), out: &mut Vec<Seg>) {
    let (mut rx, mut ry) = (r.0.abs(), r.1.abs());
    if from == to {
        return;
    }
    if rx == 0.0 || ry == 0.0 {
        out.push(Seg::Line(to.0, to.1));
        return;
    }
    let (sp, cp) = rot_deg.to_radians().sin_cos();
    let (dx, dy) = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
    let (x1p, y1p) = (cp * dx + sp * dy, -sp * dx + cp * dy);
    let lambda = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    if den <= 0.0 {
        out.push(Seg::Line(to.0, to.1));
        return;
    }
    let num = rx * rx * ry * ry - den;
    let sign = if flags.0 == flags.1 { -1.0 } else { 1.0 };
    let coef = sign * (num / den).max(0.0).sqrt();
    let (cxp, cyp) = (coef * rx * y1p / ry, -coef * ry * x1p / rx);
    let c = (cp * cxp - sp * cyp + (from.0 + to.0) / 2.0, sp * cxp + cp * cyp + (from.1 + to.1) / 2.0);
    let th1 = ((y1p - cyp) / ry).atan2((x1p - cxp) / rx);
    let th2 = ((-y1p - cyp) / ry).atan2((-x1p - cxp) / rx);
    let mut dth = th2 - th1;
    if !flags.1 && dth > 0.0 {
        dth -= std::f32::consts::TAU;
    } else if flags.1 && dth < 0.0 {
        dth += std::f32::consts::TAU;
    }
    let n = ((dth.abs() / std::f32::consts::FRAC_PI_2).ceil() as usize).clamp(1, 4);
    let delta = dth / n as f32;
    let t = 4.0 / 3.0 * (delta / 4.0).tan();
    let (rr, cs) = ((rx, ry), (cp, sp));
    for i in 0..n {
        let a1 = th1 + delta * i as f32;
        let a2 = a1 + delta;
        let (p1, p2) = (arc_point(c, rr, cs, a1), arc_point(c, rr, cs, a2));
        let (d1, d2) = (arc_deriv(rr, cs, a1), arc_deriv(rr, cs, a2));
        let end = if i + 1 == n { to } else { p2 };
        out.push(Seg::Cubic(p1.0 + t * d1.0, p1.1 + t * d1.1, p2.0 - t * d2.0, p2.1 - t * d2.1, end.0, end.1));
    }
}

fn parse_path_data(d: &str) -> Res<Vec<Seg>> {
    let mut st = PathState::new();
    let mut rd = Reader::new(d);
    let mut cmd: Option<u8> = None;
    let bad = || SvgError::Malformed("path data".into());
    loop {
        if rd.at_end() {
            break;
        }
        let c = rd.peek().ok_or_else(bad)?;
        if c.is_ascii_alphabetic() {
            rd.i += 1;
            cmd = Some(c);
            if c == b'z' || c == b'Z' {
                if st.segs.is_empty() {
                    return Err(bad());
                }
                st.close();
                continue;
            }
        } else if matches!(cmd, None | Some(b'z' | b'Z')) {
            return Err(bad());
        }
        let cur = cmd.ok_or_else(bad)?;
        if st.segs.is_empty() && !matches!(cur, b'M' | b'm') {
            return Err(bad());
        }
        st.command(cur, &mut rd).ok_or_else(bad)?;
        // Extra coordinate pairs after a moveto are implicit linetos.
        cmd = match cur {
            b'M' => Some(b'L'),
            b'm' => Some(b'l'),
            o => Some(o),
        };
        if st.segs.len() > MAX_SEGMENTS {
            return Err(SvgError::Limit("path segments"));
        }
    }
    Ok(st.segs)
}

// ---------------------------------------------------------------------------------------------
// Basic shapes

fn num_attr(attrs: &[Attr], name: &str, default: f32) -> Res<f32> {
    match attrs.iter().find(|a| a.name == name) {
        None => Ok(default),
        Some(a) => parse_len(&a.value).ok_or_else(|| SvgError::Unsupported(format!("value of '{name}' (only plain numbers and px)"))),
    }
}

fn ellipse_segs(cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<Seg> {
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    vec![
        Seg::Move(cx + rx, cy),
        Seg::Cubic(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry),
        Seg::Cubic(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy),
        Seg::Cubic(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry),
        Seg::Cubic(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy),
        Seg::Close,
    ]
}

fn rect_segs(x: f32, y: f32, w: f32, h: f32, rx: f32, ry: f32) -> Vec<Seg> {
    if rx <= 0.0 || ry <= 0.0 {
        return vec![Seg::Move(x, y), Seg::Line(x + w, y), Seg::Line(x + w, y + h), Seg::Line(x, y + h), Seg::Close];
    }
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    let (r, b) = (x + w, y + h);
    vec![
        Seg::Move(x + rx, y),
        Seg::Line(r - rx, y),
        Seg::Cubic(r - rx + kx, y, r, y + ry - ky, r, y + ry),
        Seg::Line(r, b - ry),
        Seg::Cubic(r, b - ry + ky, r - rx + kx, b, r - rx, b),
        Seg::Line(x + rx, b),
        Seg::Cubic(x + rx - kx, b, x, b - ry + ky, x, b - ry),
        Seg::Line(x, y + ry),
        Seg::Cubic(x, y + ry - ky, x + rx - kx, y, x + rx, y),
        Seg::Close,
    ]
}

fn rect_from(attrs: &[Attr]) -> Res<Vec<Seg>> {
    let (x, y) = (num_attr(attrs, "x", 0.0)?, num_attr(attrs, "y", 0.0)?);
    let (w, h) = (num_attr(attrs, "width", 0.0)?, num_attr(attrs, "height", 0.0)?);
    if w <= 0.0 || h <= 0.0 {
        return Ok(Vec::new());
    }
    let has = |n: &str| attrs.iter().any(|a| a.name == n);
    let mut rx = num_attr(attrs, "rx", 0.0)?.max(0.0);
    let mut ry = num_attr(attrs, "ry", 0.0)?.max(0.0);
    if has("rx") && !has("ry") {
        ry = rx;
    } else if has("ry") && !has("rx") {
        rx = ry;
    }
    Ok(rect_segs(x, y, w, h, rx.min(w / 2.0), ry.min(h / 2.0)))
}

fn ellipse_from(name: &str, attrs: &[Attr]) -> Res<Vec<Seg>> {
    let (cx, cy) = (num_attr(attrs, "cx", 0.0)?, num_attr(attrs, "cy", 0.0)?);
    let (rx, ry) = if name == "circle" {
        let r = num_attr(attrs, "r", 0.0)?;
        (r, r)
    } else {
        (num_attr(attrs, "rx", 0.0)?, num_attr(attrs, "ry", 0.0)?)
    };
    if rx <= 0.0 || ry <= 0.0 {
        return Ok(Vec::new());
    }
    Ok(ellipse_segs(cx, cy, rx, ry))
}

fn poly_from(attrs: &[Attr], close: bool) -> Res<Vec<Seg>> {
    let Some(a) = attrs.iter().find(|a| a.name == "points") else { return Ok(Vec::new()) };
    let mut rd = Reader::new(&a.value);
    let mut segs = Vec::new();
    while !rd.at_end() {
        let Some((x, y)) = rd.pt(0.0, 0.0) else { return malformed("points") };
        segs.push(if segs.is_empty() { Seg::Move(x, y) } else { Seg::Line(x, y) });
        if segs.len() > MAX_SEGMENTS {
            return Err(SvgError::Limit("polygon points"));
        }
    }
    if close && !segs.is_empty() {
        segs.push(Seg::Close);
    }
    Ok(segs)
}

fn shape_segs(name: &str, attrs: &[Attr]) -> Res<Vec<Seg>> {
    match name {
        "path" => match attrs.iter().find(|a| a.name == "d") {
            Some(a) => parse_path_data(&a.value),
            None => Ok(Vec::new()),
        },
        "rect" => rect_from(attrs),
        "circle" | "ellipse" => ellipse_from(name, attrs),
        "line" => {
            let (x1, y1) = (num_attr(attrs, "x1", 0.0)?, num_attr(attrs, "y1", 0.0)?);
            let (x2, y2) = (num_attr(attrs, "x2", 0.0)?, num_attr(attrs, "y2", 0.0)?);
            Ok(vec![Seg::Move(x1, y1), Seg::Line(x2, y2)])
        }
        "polyline" => poly_from(attrs, false),
        _ => poly_from(attrs, true),
    }
}

fn transform_segs(segs: &mut [Seg], m: &Xform) {
    for s in segs.iter_mut() {
        *s = match *s {
            Seg::Move(x, y) => {
                let p = raster::apply(m, x, y);
                Seg::Move(p.0, p.1)
            }
            Seg::Line(x, y) => {
                let p = raster::apply(m, x, y);
                Seg::Line(p.0, p.1)
            }
            Seg::Cubic(a, b, c, d, x, y) => {
                let (p, q, r) = (raster::apply(m, a, b), raster::apply(m, c, d), raster::apply(m, x, y));
                Seg::Cubic(p.0, p.1, q.0, q.1, r.0, r.1)
            }
            Seg::Close => Seg::Close,
        };
    }
}

fn finite_and_bounded(segs: &[Seg]) -> bool {
    segs.iter().all(|s| {
        let v: &[f32] = match s {
            Seg::Move(x, y) | Seg::Line(x, y) => &[*x, *y],
            Seg::Cubic(a, b, c, d, e, f) => &[*a, *b, *c, *d, *e, *f],
            Seg::Close => &[],
        };
        v.iter().all(|n| n.is_finite() && n.abs() <= MAX_COORD)
    })
}

// ---------------------------------------------------------------------------------------------
// Document walk

const FORBIDDEN_ELEMENTS: &[&str] = &[
    "script",
    "foreignobject",
    "image",
    "use",
    "iframe",
    "embed",
    "object",
    "style",
    "link",
    "audio",
    "video",
    "canvas",
    "animate",
    "animatetransform",
    "animatemotion",
    "set",
    "handler",
    "listener",
];
const SHAPE_ELEMENTS: &[&str] = &["path", "rect", "circle", "ellipse", "line", "polyline", "polygon"];
const SKIPPED_ELEMENTS: &[&str] = &["title", "desc", "metadata", "defs"];

fn check_attrs(attrs: &[Attr]) -> Res<()> {
    for a in attrs {
        let n = a.name.to_ascii_lowercase();
        if n.starts_with("on") || n.ends_with("href") || n == "src" {
            return Err(SvgError::Forbidden(format!("attribute '{}'", a.name.chars().take(24).collect::<String>())));
        }
    }
    Ok(())
}

fn local_name(n: &str) -> String {
    n.rsplit(':').next().unwrap_or(n).to_ascii_lowercase()
}

struct Walk {
    shapes: Vec<SvgShape>,
    stack: Vec<(String, Style)>,
    skip_depth: usize,
    elements: usize,
    segments: usize,
    root: Option<(f32, f32, Xform)>,
}

impl Walk {
    fn emit(&mut self, name: &str, attrs: &[Attr], st: &Style) -> Res<()> {
        let mut segs = shape_segs(name, attrs)?;
        if segs.is_empty() {
            return Ok(());
        }
        self.segments += segs.len();
        if self.segments > MAX_SEGMENTS {
            return Err(SvgError::Limit("path segments"));
        }
        transform_segs(&mut segs, &st.xf);
        if !finite_and_bounded(&segs) {
            return malformed("coordinate out of range");
        }
        let fill = Style::rgba(st.fill, st.opacity * st.fill_opacity);
        let stroke = Style::rgba(st.stroke, st.opacity * st.stroke_opacity);
        let stroke_width = st.stroke_width * raster::xform_scale(&st.xf);
        self.shapes.push(SvgShape { segs, fill, stroke, stroke_width, even_odd: st.even_odd });
        Ok(())
    }

    fn open_root(&mut self, attrs: &[Attr]) -> Res<Style> {
        let vb = attrs.iter().find(|a| a.name == "viewBox").map(|a| a.value.as_str());
        let (w, h, xf) = match vb {
            Some(v) => {
                let mut rd = Reader::new(v);
                let (Some(x), Some(y), Some(w), Some(h)) = (rd.num(), rd.num(), rd.num(), rd.num()) else { return malformed("viewBox") };
                (w, h, [1.0, 0.0, 0.0, 1.0, -x, -y])
            }
            None => (num_attr(attrs, "width", 0.0)?, num_attr(attrs, "height", 0.0)?, raster::IDENTITY),
        };
        if w <= 0.0 || h <= 0.0 || w > MAX_COORD || h > MAX_COORD {
            return malformed("size (needs a viewBox or width and height)");
        }
        self.root = Some((w, h, xf));
        let mut base = Style::root();
        base.xf = xf;
        base.with_attrs(&attrs.iter().filter(|a| a.name != "transform").map(|a| Attr { name: a.name.clone(), value: a.value.clone() }).collect::<Vec<_>>())
    }

    fn open(&mut self, raw: &str, attrs: Vec<Attr>, empty: bool) -> Res<()> {
        self.elements += 1;
        if self.elements > MAX_ELEMENTS {
            return Err(SvgError::Limit("elements"));
        }
        let name = local_name(raw);
        if FORBIDDEN_ELEMENTS.contains(&name.as_str()) {
            return Err(SvgError::Forbidden(format!("element <{name}>")));
        }
        check_attrs(&attrs)?;
        if self.skip_depth > 0 || SKIPPED_ELEMENTS.contains(&name.as_str()) {
            if !empty {
                self.skip_depth += 1;
                self.stack.push((name, Style::root()));
            }
            return Ok(());
        }
        let style = match (self.root.is_none(), name.as_str()) {
            (true, "svg") => self.open_root(&attrs)?,
            (true, _) => return malformed("the root element must be <svg>"),
            (false, "g") | (false, "svg") if name == "svg" => return Err(SvgError::Unsupported("nested <svg>".into())),
            (false, "g") => self.parent_style()?.with_attrs(&attrs)?,
            (false, n) if SHAPE_ELEMENTS.contains(&n) => {
                let st = self.parent_style()?.with_attrs(&attrs)?;
                self.emit(n, &attrs, &st)?;
                st
            }
            _ => return Err(SvgError::Unsupported(format!("element <{name}>"))),
        };
        if !empty {
            if self.stack.len() >= MAX_DEPTH {
                return Err(SvgError::Limit("nesting depth"));
            }
            self.stack.push((name, style));
        }
        Ok(())
    }

    fn parent_style(&self) -> Res<Style> {
        match self.stack.last() {
            Some((_, s)) => Ok(s.clone()),
            None => malformed("element outside the root"),
        }
    }

    fn close(&mut self, raw: &str) -> Res<()> {
        let name = local_name(raw);
        match self.stack.pop() {
            Some((open, _)) if open == name => {
                self.skip_depth = self.skip_depth.saturating_sub(usize::from(self.skip_depth > 0));
                Ok(())
            }
            _ => malformed("mismatched closing tag"),
        }
    }
}

/// Parse and validate an SVG document. Never panics; any problem is an [`SvgError`].
pub fn parse(src: &str) -> Res<SvgDoc> {
    if src.len() > MAX_BYTES {
        return Err(SvgError::TooLarge);
    }
    let mut lx = Lexer { s: src, i: 0 };
    let mut w = Walk { shapes: Vec::new(), stack: Vec::new(), skip_depth: 0, elements: 0, segments: 0, root: None };
    while let Some(tok) = lx.next()? {
        match tok {
            Tok::Open { name, attrs, empty } => w.open(&name, attrs, empty)?,
            Tok::Close(name) => w.close(&name)?,
        }
    }
    if !w.stack.is_empty() {
        return malformed("unclosed element");
    }
    let Some((width, height, _)) = w.root else { return malformed("no <svg> element") };
    Ok(SvgDoc { width, height, shapes: w.shapes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(body: &str) -> String {
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 50\">{body}</svg>")
    }

    fn ok(body: &str) -> SvgDoc {
        parse(&doc(body)).unwrap_or_else(|e| panic!("{e}"))
    }

    fn bounds(s: &SvgShape) -> (f32, f32, f32, f32) {
        s.to_path(1.0).bounds().unwrap_or((0.0, 0.0, 0.0, 0.0))
    }

    #[test]
    fn size_comes_from_view_box_and_origin_is_shifted() {
        let d = parse("<svg viewBox=\"10 20 200 100\"><rect x=\"10\" y=\"20\" width=\"5\" height=\"5\"/></svg>").unwrap();
        assert_eq!((d.width, d.height), (200.0, 100.0));
        assert_eq!(d.shapes[0].segs[0], Seg::Move(0.0, 0.0));
    }

    #[test]
    fn width_height_used_without_view_box() {
        let d = parse("<svg width=\"64px\" height=\"32\"><circle cx=\"1\" cy=\"1\" r=\"1\"/></svg>").unwrap();
        assert_eq!((d.width, d.height), (64.0, 32.0));
    }

    #[test]
    fn rect_is_a_closed_quad_with_default_black_fill() {
        let d = ok("<rect x=\"10\" y=\"5\" width=\"20\" height=\"10\"/>");
        let s = &d.shapes[0];
        assert_eq!(s.fill, Some([0, 0, 0, 255]));
        assert_eq!(s.stroke, None);
        assert_eq!(bounds(s), (10.0, 5.0, 30.0, 15.0));
        assert_eq!(*s.segs.last().unwrap(), Seg::Close);
    }

    #[test]
    fn rounded_rect_and_circle_bounds() {
        let d = ok("<rect width=\"40\" height=\"20\" rx=\"5\"/><circle cx=\"50\" cy=\"25\" r=\"10\"/><ellipse cx=\"20\" cy=\"20\" rx=\"8\" ry=\"4\"/>");
        let (a, b, c) = (bounds(&d.shapes[0]), bounds(&d.shapes[1]), bounds(&d.shapes[2]));
        assert!((a.2 - 40.0).abs() < 0.2 && (a.3 - 20.0).abs() < 0.2);
        assert!((b.0 - 40.0).abs() < 0.2 && (b.2 - 60.0).abs() < 0.2 && (b.1 - 15.0).abs() < 0.2 && (b.3 - 35.0).abs() < 0.2);
        assert!((c.0 - 12.0).abs() < 0.2 && (c.3 - 24.0).abs() < 0.2);
    }

    #[test]
    fn path_relative_implicit_and_close() {
        let d = ok("<path d=\"M10 10 l10 0 0 10 h-10 z\"/>");
        assert_eq!(d.shapes[0].segs, vec![Seg::Move(10.0, 10.0), Seg::Line(20.0, 10.0), Seg::Line(20.0, 20.0), Seg::Line(10.0, 20.0), Seg::Close]);
    }

    #[test]
    fn path_packed_numbers_and_exponents() {
        let d = ok("<path d=\"M1.5.5L-2-3 1e1,2E0\"/>");
        assert_eq!(d.shapes[0].segs, vec![Seg::Move(1.5, 0.5), Seg::Line(-2.0, -3.0), Seg::Line(10.0, 2.0)]);
    }

    #[test]
    fn path_curves_smooth_and_quadratic() {
        let d = ok("<path d=\"M0 0 C 10 0 10 10 20 10 S 30 20 40 10 Q 45 0 50 10 T 60 10\"/>");
        let s = &d.shapes[0].segs;
        // S reflects the previous second control point (10,10) about (20,10).
        assert_eq!(s[2], Seg::Cubic(30.0, 10.0, 30.0, 20.0, 40.0, 10.0));
        assert_eq!(s.len(), 5);
        assert!(matches!(s[4], Seg::Cubic(..)));
    }

    #[test]
    fn arc_ends_exactly_and_stays_on_the_circle() {
        let d = ok("<path d=\"M10 25 A 10 10 0 0 1 30 25\"/>");
        let s = &d.shapes[0].segs;
        assert_eq!(*s.last().unwrap(), Seg::Cubic(0.0, 0.0, 0.0, 0.0, 30.0, 25.0).with_ctrl_of(s.last().unwrap()));
        let b = bounds(&d.shapes[0]);
        // Half circle through the top (sweep 1 goes clockwise in y-down space): y spans 15..25.
        assert!((b.1 - 15.0).abs() < 0.2 && (b.3 - 25.0).abs() < 0.2, "{b:?}");
    }

    trait WithCtrl {
        fn with_ctrl_of(self, o: &Seg) -> Seg;
    }
    impl WithCtrl for Seg {
        fn with_ctrl_of(self, o: &Seg) -> Seg {
            match (self, o) {
                (Seg::Cubic(_, _, _, _, x, y), Seg::Cubic(a, b, c, d, _, _)) => Seg::Cubic(*a, *b, *c, *d, x, y),
                (s, _) => s,
            }
        }
    }

    #[test]
    fn transforms_nest_and_apply_to_points_and_stroke_width() {
        let d = ok("<g transform=\"translate(10 0)\"><g transform=\"scale(2)\"><rect width=\"5\" height=\"5\" stroke=\"red\" stroke-width=\"1\"/></g></g>");
        let s = &d.shapes[0];
        assert_eq!(s.segs[0], Seg::Move(10.0, 0.0));
        assert_eq!(s.segs[2], Seg::Line(20.0, 10.0));
        assert!((s.stroke_width - 2.0).abs() < 1e-5);
        assert_eq!(s.stroke, Some([255, 0, 0, 255]));
    }

    #[test]
    fn rotate_about_a_point() {
        let d = ok("<path d=\"M20 10 L20 10\" transform=\"rotate(90 10 10)\"/>");
        let Seg::Move(x, y) = d.shapes[0].segs[0] else { panic!() };
        assert!((x - 10.0).abs() < 1e-4 && (y - 20.0).abs() < 1e-4);
    }

    #[test]
    fn style_and_opacity_inherit_from_groups() {
        let d = ok(
            "<g fill=\"#f00\" opacity=\"0.5\" fill-opacity=\"0.5\"><rect width=\"1\" height=\"1\"/><rect width=\"1\" height=\"1\" style=\"fill:rgb(0,255,0);stroke:#00f;stroke-width:3\"/></g>",
        );
        assert_eq!(d.shapes[0].fill, Some([255, 0, 0, 64]));
        assert_eq!(d.shapes[1].fill, Some([0, 255, 0, 64]));
        assert_eq!(d.shapes[1].stroke, Some([0, 0, 255, 128]));
        assert_eq!(d.shapes[1].stroke_width, 3.0);
    }

    #[test]
    fn colour_forms() {
        assert_eq!(parse_paint("#abc").unwrap(), Some([170, 187, 204, 255]));
        assert_eq!(parse_paint("#11223344").unwrap(), Some([17, 34, 51, 68]));
        assert_eq!(parse_paint("rgb(100%, 0%, 50%)").unwrap(), Some([255, 0, 128, 255]));
        assert_eq!(parse_paint("rgba(1,2,3,0.5)").unwrap(), Some([1, 2, 3, 128]));
        assert_eq!(parse_paint("none").unwrap(), None);
        assert!(parse_paint("#12").is_err());
    }

    #[test]
    fn even_odd_rule_is_recorded() {
        let d = ok("<path fill-rule=\"evenodd\" d=\"M0 0 L1 0 L1 1 Z\"/>");
        assert!(d.shapes[0].even_odd);
    }

    #[test]
    fn polygon_polyline_line() {
        let d = ok("<polygon points=\"0,0 10,0 10,10\"/><polyline points=\"0 0 5 5\"/><line x1=\"1\" y1=\"2\" x2=\"3\" y2=\"4\"/>");
        assert_eq!(d.shapes[0].segs.len(), 4);
        assert_eq!(d.shapes[1].segs.len(), 2);
        assert_eq!(d.shapes[2].segs, vec![Seg::Move(1.0, 2.0), Seg::Line(3.0, 4.0)]);
    }

    #[test]
    fn title_desc_metadata_defs_are_skipped() {
        let d = ok(
            "<title>x</title><desc>y</desc><metadata><a:b xmlns:a=\"q\">z</a:b></metadata><defs><rect width=\"1\" height=\"1\"/></defs><rect width=\"2\" height=\"2\"/>",
        );
        assert_eq!(d.shapes.len(), 1);
    }

    #[test]
    fn xml_declaration_and_comments_are_fine() {
        let s = "<?xml version=\"1.0\"?><!-- c --><svg viewBox=\"0 0 1 1\"><!-- d --><rect width=\"1\" height=\"1\"/></svg>";
        assert_eq!(parse(s).unwrap().shapes.len(), 1);
    }

    #[test]
    fn rasterises_through_the_engine_path() {
        let d = ok("<circle cx=\"50\" cy=\"25\" r=\"20\"/>");
        let m = raster::fill(&d.shapes[0].to_path(1.0), 100, 50, 0.0, 0.0);
        assert!(m.get(50, 25) > 0.99);
        assert!(m.get(2, 2) < 0.01);
    }

    #[test]
    fn deterministic() {
        let s = doc("<path d=\"M0 0 A 20 10 30 1 0 40 10 Z\"/>");
        assert_eq!(parse(&s), parse(&s));
    }

    fn refused(body: &str) -> SvgError {
        parse(&doc(body)).expect_err("should be refused")
    }

    #[test]
    fn forbidden_elements() {
        for el in [
            "<script>alert(1)</script>",
            "<foreignObject><div/></foreignObject>",
            "<image width=\"1\" height=\"1\"/>",
            "<use x=\"1\"/>",
            "<style>rect{fill:red}</style>",
            "<animate attributeName=\"x\"/>",
            "<set attributeName=\"x\"/>",
            "<iframe/>",
            "<defs><script>x</script></defs>",
            "<g><svg:script xmlns:svg=\"q\"/></g>",
        ] {
            assert!(matches!(refused(el), SvgError::Forbidden(_)), "{el}");
        }
    }

    #[test]
    fn forbidden_attributes() {
        for el in [
            "<rect width=\"1\" height=\"1\" onclick=\"x\"/>",
            "<g onload=\"x\"><rect/></g>",
            "<rect width=\"1\" height=\"1\" href=\"http://example.com/a\"/>",
            "<rect width=\"1\" height=\"1\" xlink:href=\"file:///etc/passwd\"/>",
            "<path d=\"M0 0\" src=\"x\"/>",
        ] {
            assert!(matches!(refused(el), SvgError::Forbidden(_)), "{el}");
        }
        assert!(matches!(parse("<svg viewBox=\"0 0 1 1\" onload=\"x\"/>"), Err(SvgError::Forbidden(_))));
    }

    #[test]
    fn doctype_entities_and_cdata_are_refused() {
        let a = "<!DOCTYPE svg [<!ENTITY a \"b\">]><svg viewBox=\"0 0 1 1\"/>";
        assert!(matches!(parse(a), Err(SvgError::Forbidden(_))));
        let b = "<svg viewBox=\"0 0 1 1\"><![CDATA[x]]></svg>";
        assert!(matches!(parse(b), Err(SvgError::Forbidden(_))));
        let c = "<svg viewBox=\"0 0 1 1\"><rect width=\"&xxe;\" height=\"1\"/></svg>";
        assert!(matches!(parse(c), Err(SvgError::Forbidden(_))));
    }

    #[test]
    fn references_and_unsupported_features_are_refused_not_ignored() {
        assert!(matches!(refused("<rect width=\"1\" height=\"1\" fill=\"url(#g)\"/>"), SvgError::Unsupported(_)));
        assert!(matches!(refused("<linearGradient id=\"g\"/>"), SvgError::Unsupported(_)));
        assert!(matches!(refused("<text>hi</text>"), SvgError::Unsupported(_)));
        assert!(matches!(refused("<g><svg viewBox=\"0 0 1 1\"/></g>"), SvgError::Unsupported(_)));
        assert!(matches!(refused("<rect width=\"50%\" height=\"1\"/>"), SvgError::Unsupported(_)));
        assert!(matches!(refused("<rect width=\"1\" height=\"1\" transform=\"foo(1)\"/>"), SvgError::Unsupported(_)));
    }

    #[test]
    fn malformed_documents() {
        for s in [
            "",
            "<rect/>",
            "<svg viewBox=\"0 0 1 1\"><g></svg>",
            "<svg viewBox=\"0 0 1 1\"></g></svg>",
            "<svg viewBox=\"0 0 1 1\"",
            "<svg viewBox=0 0 1 1/>",
            "<svg viewBox=\"0 0 0 1\"/>",
            "<svg/>",
            "<svg viewBox=\"0 0 1 1\"><path d=\"L 1 1\"/></svg>",
            "<svg viewBox=\"0 0 1 1\"><path d=\"M 1\"/></svg>",
            "<svg viewBox=\"0 0 1 1\"><path d=\"M 0 0 Q 1\"/></svg>",
            "<svg viewBox=\"0 0 1 1\"><path d=\"M 0 0 X 1 1\"/></svg>",
            "<svg viewBox=\"0 0 1 1\"><path d=\"M 0 0 A 1 1 0 2 0 1 1\"/></svg>",
            "<svg viewBox=\"0 0 1 1\"><rect width=\"1e99\" height=\"1\"/></svg>",
            "<svg viewBox=\"0 0 1 1\"><path d=\"M 0 0 L 1e30 1\"/></svg>",
        ] {
            assert!(parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn limits() {
        let big = format!("<svg viewBox=\"0 0 1 1\">{}</svg>", " ".repeat(MAX_BYTES));
        assert_eq!(parse(&big), Err(SvgError::TooLarge));
        let deep = format!("<svg viewBox=\"0 0 1 1\">{}{}</svg>", "<g>".repeat(40), "</g>".repeat(40));
        assert_eq!(parse(&deep), Err(SvgError::Limit("nesting depth")));
        let many = format!("<svg viewBox=\"0 0 1 1\">{}</svg>", "<g/>".repeat(MAX_ELEMENTS + 1));
        assert_eq!(parse(&many), Err(SvgError::Limit("elements")));
        let pts = "1 1 ".repeat(MAX_SEGMENTS / 2 + 10);
        let path = format!("<svg viewBox=\"0 0 1 1\"><path d=\"M0 0 L {pts}\"/><path d=\"M0 0 L {pts}\"/></svg>");
        assert_eq!(parse(&path), Err(SvgError::Limit("path segments")));
    }

    #[test]
    fn garbage_never_panics() {
        let mut x: u32 = 12345;
        let alphabet = "<>/=\"' MmLlCcSsQqTtAaZzHhVv0123456789.-+eE,;:#%()&!?abgsvr ";
        let chars: Vec<char> = alphabet.chars().collect();
        for _ in 0..300 {
            let mut s = String::from("<svg viewBox=\"0 0 9 9\"><path d=\"");
            for _ in 0..60 {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                s.push(chars[(x >> 16) as usize % chars.len()]);
            }
            s.push_str("\"/></svg>");
            let _ = parse(&s);
            let _ = parse(&s[10..]);
        }
    }
}
