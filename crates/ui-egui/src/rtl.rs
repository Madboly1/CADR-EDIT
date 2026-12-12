//! Right-to-left scripts (Arabic, Hebrew) in the interface: fallback fonts and reading order.
//!
//! Fonts: like [`crate::cjk`], the craft-fonts faces for these scripts (`Arab`, `Hebr`) become the
//! last fallbacks of every UI font family. A build without them looks up one installed face per
//! script once (Noto Sans Arabic, SF Arabic, Segoe UI…) and reuses it across theme changes.
//!
//! Reading order: the egui 0.37 fork performs UAX #9 shaping, run ordering and bracket mirroring.
//! [`Lines`] lays out document text (captions) with one logical `LayoutJob` and
//! `TextDirection::Auto`, so the text engine produces visual order itself. Keeping the old
//! word-by-word reversal would reverse Arabic/Hebrew twice. Text being edited keeps egui's logical
//! order: `TextEdit` maps the caret by character index.

use std::sync::{Arc, OnceLock};

use egui::epaint::text::{LayoutJob, TextDirection, TextFormat};
use egui::{Align, Color32, FontData, FontDefinitions, FontId, Galley, Painter, Rect, Vec2, pos2};
use filmcraft_text::fonts::{CraftFont, Face};
use unicode_bidi::{BidiClass, BidiInfo, bidi_class};

/// A right-to-left script: its ISO 15924 code (as in the craft-fonts manifest), letters a face
/// must cover, and installed families to prefer, best first.
struct Script {
    code: &'static str,
    sample: &'static str,
    preferred: &'static [&'static str],
}

const SCRIPTS: &[Script] = &[
    Script {
        code: "Arab",
        sample: "ابتثجحخدذرزسشصضطظعغفقكلمنهويءآأؤإئةى،؟",
        preferred: &[
            "Noto Sans Arabic UI",
            "Noto Sans Arabic",
            "SF Arabic",
            "Geeza Pro",
            "Segoe UI",
            "Noto Naskh Arabic UI",
            "Noto Naskh Arabic",
            "Tahoma",
            "Arial",
            "DejaVu Sans",
        ],
    },
    Script {
        code: "Hebr",
        sample: "אבגדהוזחטיכךלמםנןסעפףצץקרשת",
        preferred: &["Noto Sans Hebrew", "SF Hebrew", "Arial Hebrew", "Segoe UI", "Arial", "Tahoma", "DejaVu Sans"],
    },
];

/// The craft-fonts faces for right-to-left scripts (empty unless built with `CRAFT_FONTS_DIR`).
pub(crate) fn craft_fonts() -> impl Iterator<Item = &'static CraftFont> {
    filmcraft_text::fonts::CRAFT_FONTS.iter().filter(|f| f.scripts.iter().any(|s| SCRIPTS.iter().any(|x| x.code == *s)))
}

/// Installed faces for the scripts craft-fonts does not cover, looked up once per process (native
/// builds only). A face that covers several scripts (Segoe UI) is added once.
fn system_fonts() -> &'static [(String, Arc<FontData>)] {
    static FONTS: OnceLock<Vec<(String, Arc<FontData>)>> = OnceLock::new();
    FONTS.get_or_init(|| {
        if cfg!(target_arch = "wasm32") {
            return Vec::new();
        }
        let missing: Vec<&Script> = SCRIPTS.iter().filter(|s| !craft_fonts().any(|f| f.scripts.contains(&s.code))).collect();
        if missing.is_empty() {
            return Vec::new();
        }
        filmcraft_text::fonts::scan_system();
        let faces: Vec<_> = filmcraft_text::fonts::all_faces().into_iter().filter(|f| f.info.origin == "system" && !f.info.italic).collect();
        let by_weight = |f: &&Arc<Face>| f.info.weight.abs_diff(400);
        let mut chosen: Vec<&Arc<Face>> = Vec::new();
        let mut out = Vec::new();
        for s in missing {
            if chosen.iter().any(|f| f.covers_text(s.sample)) {
                continue;
            }
            let covers = |f: &&Arc<Face>| f.covers_text(s.sample);
            let preferred =
                s.preferred.iter().find_map(|name| faces.iter().filter(|f| f.info.family.eq_ignore_ascii_case(name)).filter(covers).min_by_key(by_weight));
            let Some(face) = preferred.or_else(|| faces.iter().filter(covers).min_by_key(by_weight)) else {
                continue;
            };
            let Some(data) = face.data() else {
                continue;
            };
            let font = FontData::from_blob(Arc::new(data), face.info.index);
            out.push((format!("system-{}", s.code.to_lowercase()), Arc::new(font)));
            chosen.push(face);
        }
        out
    })
}

/// Append the right-to-left faces (craft-fonts, else installed ones) after the other fallbacks of
/// every font family. Their letters are in no other UI font, so their place among the fallbacks
/// does not matter, and Latin text keeps the interface fonts. Installed faces come last, after
/// the craft-fonts faces: one may be a broad face (DejaVu Sans, Segoe UI) that should not take
/// symbols the craft-fonts faces draw.
pub(crate) fn install(fonts: &mut FontDefinitions) {
    let mut names = Vec::new();
    for f in craft_fonts() {
        let name = format!("craft:{} {}", f.family, f.style);
        fonts.font_data.insert(name.clone(), Arc::new(FontData::from_static(f.bytes)));
        names.push(name);
    }
    for (name, font) in system_fonts() {
        fonts.font_data.insert(name.clone(), font.clone());
        names.push(name.clone());
    }
    for stack in fonts.families.values_mut() {
        for name in &names {
            if !stack.contains(name) {
                stack.push(name.clone());
            }
        }
    }
}

/// Whether `name` is an installed right-to-left face added by [`install`].
#[cfg(test)]
pub(crate) fn is_system_face(name: &str) -> bool {
    system_fonts().iter().any(|(n, _)| n == name)
}

/// Whether `text` has a right-to-left letter (Arabic, Hebrew…), the only text [`Lines`] reorders.
pub(crate) fn has_rtl(text: &str) -> bool {
    text.chars().any(|c| matches!(bidi_class(c), BidiClass::R | BidiClass::AL))
}

/// Document text laid out for display in reading order by the fork's bidi pass.
pub(crate) struct Lines {
    rows: Vec<Arc<Galley>>,
    /// The text starts right to left (its first strong letter is Arabic or Hebrew): lines align right.
    pub rtl: bool,
    pub size: Vec2,
}

impl Lines {
    /// Lay out `text` in `font`, wrapped at `wrap_width` (`f32::INFINITY`: only at `\n`). Text
    /// without right-to-left letters is laid out as egui always does, in one galley.
    pub fn new(painter: &Painter, text: &str, font: FontId, color: Color32, wrap_width: f32) -> Self {
        // The egui fork performs UAX #9 paragraph direction, bidi runs, visual ordering and
        // bracket mirroring itself (`TextDirection::Auto`). Reversing words here as well would
        // reverse them twice; document text keeps one logical section and one layout job.
        let rtl = has_rtl(text) && BidiInfo::new(text, None).paragraphs.first().is_some_and(|p| p.level.is_rtl());
        let mut job = LayoutJob::default();
        job.wrap.max_width = wrap_width;
        job.direction = TextDirection::Auto;
        job.halign = if rtl { Align::RIGHT } else { Align::LEFT };
        job.halign_min_is_start = true;
        job.append(text, 0.0, TextFormat::simple(font, color));
        let galley = painter.layout_job(job);
        let size = galley.size();
        Self { rows: vec![galley], rtl, size }
    }

    /// Paint the lines down from the top of `rect`: from its left edge, or from its right edge when
    /// [`Self::rtl`].
    pub fn paint(&self, painter: &Painter, rect: Rect, color: Color32) {
        let mut y = rect.min.y;
        for g in &self.rows {
            let x = if self.rtl { rect.max.x - g.size().x } else { rect.min.x };
            painter.galley(pos2(x, y), g.clone(), color);
            y += g.size().y;
        }
    }
}

/// Paint one line of document text vertically centred in `rect`, in reading order: from the left
/// edge, or from the right edge when it reads right to left, so a clipped line still shows its start.
pub(crate) fn paint_line(painter: &Painter, rect: Rect, text: &str, font: FontId, color: Color32) {
    let lines = Lines::new(painter, text, font, color, f32::INFINITY);
    let top = rect.center().y - lines.size.y / 2.0;
    lines.paint(painter, Rect::from_min_max(pos2(rect.min.x, top), pos2(rect.max.x, top + lines.size.y)), color);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Diagnostic helper: glyph characters in visual order, with control characters filtered out.
    fn drawn_chars(row: &egui::epaint::text::Row) -> Vec<char> {
        row.visual_order().map(|i| row.glyphs[i].chr).filter(|c| !c.is_control()).collect()
    }

    /// A right-to-left paragraph sets both RTL flags and draws the second logical word first.
    #[test]
    fn rtl_paragraph_is_flagged_and_visually_ordered() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let painter = Painter::new(ctx.clone(), egui::LayerId::background(), Rect::EVERYTHING);
        let lines = Lines::new(&painter, "كلمة أخرى", FontId::proportional(13.0), Color32::WHITE, f32::INFINITY);
        assert!(lines.rtl);
        let row = lines.rows.first().and_then(|g| g.rows.first()).expect("one row");
        assert!(row.rtl_paragraph);
        let order: String = drawn_chars(row).into_iter().collect();
        // Glyphs retain logical characters; the visual iterator walks them left to right.
        // Both Arabic words therefore appear reversed in this diagnostic string.
        assert_eq!(order, "ىرخأ ةملك", "the second logical word must draw first");
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    }

    /// Paragraph direction follows the first strong character; an embedded RTL phrase must not flip the line.
    #[test]
    fn ltr_paragraph_with_an_rtl_phrase_keeps_its_direction() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let painter = Painter::new(ctx.clone(), egui::LayerId::background(), Rect::EVERYTHING);
        let lines = Lines::new(&painter, "Lesson كلمة أخرى end", FontId::proportional(13.0), Color32::WHITE, f32::INFINITY);
        assert!(!lines.rtl);
        assert!(has_rtl("Lesson كلمة"));
        let row = lines.rows.first().and_then(|g| g.rows.first()).expect("one row");
        assert!(!row.rtl_paragraph);
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    }

    /// Bidi classification remains total for Latin, punctuation and Arabic input.
    #[test]
    fn hostile_ranges_do_not_panic() {
        assert!(!has_rtl("Lesson 3: (draft)"));
        assert!(has_rtl("كلمة"));
    }

    /// With an Arabic face installed, captions lay out with real glyphs in reading order: in
    /// "كلمة أخرى" the whole second word draws left of the first, its last letter leftmost.
    #[test]
    fn lines_draw_arabic_in_reading_order() {
        let ctx = egui::Context::default();
        let mut fonts = FontDefinitions::default();
        install(&mut fonts);
        if !craft_fonts().any(|f| f.scripts.contains(&"Arab")) && !system_fonts().iter().any(|(name, _)| name == "system-arab") {
            eprintln!("SKIPPED: no craft-fonts or installed Arabic font");
            return;
        }
        ctx.set_fonts(fonts);
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let painter = Painter::new(ctx.clone(), egui::LayerId::background(), Rect::EVERYTHING);
        let font = FontId::proportional(13.0);
        let lines = Lines::new(&painter, "كلمة أخرى", font.clone(), Color32::WHITE, f32::INFINITY);
        assert!(lines.rtl);
        let row = lines.rows.first().and_then(|g| g.rows.first()).expect("one row");
        let drawn: Vec<_> = row.visual_order().map(|i| &row.glyphs[i]).filter(|g| !g.uv_rect.is_nothing()).collect();
        assert!(!drawn.is_empty(), "Arabic text must draw some glyphs");
        let xs = |word: &str| drawn.iter().filter(|g| word.contains(g.chr)).map(|g| g.pos.x).collect::<Vec<f32>>();
        let (first, second) = (xs("كلمة"), xs("أخرى"));
        assert!(!first.is_empty() && !second.is_empty());
        assert!(second.iter().fold(f32::MIN, |a, &b| a.max(b)) < first.iter().fold(f32::MAX, |a, &b| a.min(b)));
        let missing = painter.layout_no_wrap("\u{fffd}".into(), font, Color32::WHITE);
        let missing_uv = missing.rows.first().and_then(|r| r.glyphs.first()).map(|g| g.uv_rect);
        assert!(drawn.iter().all(|g| Some(g.uv_rect) != missing_uv), "an Arabic letter drew as a missing glyph");
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    }
}

/// Whether the panel being drawn is in a right-to-left language (the language set by
/// `i18n::with_language` around the panel). Only Arabic is right-to-left today.
pub(crate) fn panel_is_rtl() -> bool {
    matches!(crate::i18n::current(), crate::i18n::Language::Ar)
}

/// `r` mirrored inside `frame` when the panel is right-to-left, else unchanged. Painted layouts
/// place things from `frame.min.x`; this puts them from `frame.max.x` instead, keeping each
/// item's size.
pub(crate) fn mirror(frame: Rect, r: Rect) -> Rect {
    if !panel_is_rtl() {
        return r;
    }
    Rect::from_min_max(pos2(frame.min.x + frame.max.x - r.max.x, r.min.y), pos2(frame.min.x + frame.max.x - r.min.x, r.max.y))
}

/// The value for this panel's direction: `ltr` normally, `rtl` in a right-to-left panel. Panels
/// call this instead of branching on the direction themselves, so their own complexity stays put.
pub(crate) fn pick<T>(ltr: T, rtl: T) -> T {
    if panel_is_rtl() { rtl } else { ltr }
}

/// A row of items: left to right normally, right to left in a right-to-left panel.
pub(crate) fn row<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    if panel_is_rtl() { ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), f) } else { ui.horizontal_top(f) }
}

/// A row of items that takes only its content's height: `ui.horizontal` normally, right to left in
/// a right-to-left panel. RTL starts with a finite one-widget-high allocation: unlike a bare
/// scope_builder, it cannot inherit the panel's full remaining height, and content can grow it.
pub(crate) fn row_centered<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    if panel_is_rtl() {
        let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), f)
    } else {
        ui.horizontal(f)
    }
}

/// A row whose items wrap onto further lines: `ui.horizontal_wrapped` normally, right to left in a
/// right-to-left panel, so a wrapped run of words starts from the right. Its initial allocation is
/// bounded to one widget row; additional wrapped content grows the row instead of consuming the panel.
pub(crate) fn row_wrapped<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    if panel_is_rtl() {
        let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Min).with_main_wrap(true), f)
    } else {
        ui.horizontal_wrapped(f)
    }
}

/// The anchor to draw text at: left and right swap in a right-to-left panel.
pub(crate) fn anchor(a: egui::Align2) -> egui::Align2 {
    if !panel_is_rtl() {
        return a;
    }
    let x = match a.x() {
        Align::Min => Align::Max,
        Align::Max => Align::Min,
        Align::Center => Align::Center,
    };
    egui::Align2([x, a.y()])
}

/// The coordinates of a panel's header column: `x` is measured from the column's inner edge, the
/// side that faces the content. That is its left edge in English and its right edge in Arabic, so a
/// column built from these lands on the right side with its controls in the same order, and every
/// offset in it reads the same in both directions.
#[derive(Clone, Copy)]
pub(crate) struct Column {
    edge: f32,
    rtl: bool,
}

impl Column {
    /// The column at `rect`'s header edge.
    pub(crate) fn new(rect: Rect) -> Self {
        let rtl = panel_is_rtl();
        Self { edge: if rtl { rect.max.x } else { rect.min.x }, rtl }
    }

    /// The column whose band is `band`, already on its side of the panel.
    pub(crate) fn at(band: Rect) -> Self {
        let rtl = panel_is_rtl();
        Self { edge: if rtl { band.max.x } else { band.min.x }, rtl }
    }

    /// The screen x of the local offset `a`.
    pub(crate) fn x(&self, a: f32) -> f32 {
        if self.rtl { self.edge - a } else { self.edge + a }
    }

    /// The screen rect of the local span `a..b`, spanning `y0..y1`.
    pub(crate) fn rect(&self, a: f32, b: f32, y0: f32, y1: f32) -> Rect {
        let (x0, x1) = if self.rtl { (self.edge - b, self.edge - a) } else { (self.edge + a, self.edge + b) };
        Rect::from_min_max(pos2(x0, y0), pos2(x1, y1))
    }
}

#[cfg(test)]
mod mirror_tests {
    use super::*;
    use crate::i18n::{Language, with_language};

    #[test]
    fn mirroring_only_happens_in_a_right_to_left_panel() {
        let frame = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 20.0));
        let r = Rect::from_min_max(pos2(10.0, 2.0), pos2(30.0, 18.0));
        assert_eq!(mirror(frame, r), r);
        let m = with_language(Language::Ar, || mirror(frame, r));
        assert_eq!((m.min.x, m.max.x, m.min.y, m.max.y), (70.0, 90.0, 2.0, 18.0));
        assert_eq!(with_language(Language::Ar, || mirror(frame, mirror(frame, r))), r);
    }

    #[test]
    fn anchors_swap_sides() {
        assert_eq!(anchor(egui::Align2::LEFT_CENTER), egui::Align2::LEFT_CENTER);
        assert_eq!(with_language(Language::Ar, || anchor(egui::Align2::LEFT_CENTER)), egui::Align2::RIGHT_CENTER);
        assert_eq!(with_language(Language::Ar, || anchor(egui::Align2::CENTER_TOP)), egui::Align2::CENTER_TOP);
    }

    /// RTL rows must consume their measured content, not the panel's remaining height.
    #[test]
    fn rtl_rows_keep_a_bounded_height_inside_tall_panels() {
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(900.0, 1400.0));
        let mut centered = None;
        let mut wrapped = None;
        let mut following = None;
        ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            ui.vertical(|ui| {
                let row = with_language(Language::Ar, || {
                    row_centered(ui, |row| {
                        row.label("Opacity");
                    })
                });
                centered = Some(row.response.rect);
                let row = with_language(Language::Ar, || {
                    row_wrapped(ui, |row| {
                        row.label("Opacity");
                        row.label("100%");
                    })
                });
                wrapped = Some(row.response.rect);
                following = Some(ui.label("Following row").rect);
            });
        })
        .textures_delta
        .clear();

        let centered = centered.expect("centered RTL row was allocated");
        let wrapped = wrapped.expect("wrapped RTL row was allocated");
        let following = following.expect("following row was allocated");
        assert!(centered.is_finite() && wrapped.is_finite() && following.is_finite());
        assert!(centered.height() < 100.0, "centered RTL row inherited panel height: {centered:?}");
        assert!(wrapped.height() < 100.0, "wrapped RTL row inherited panel height: {wrapped:?}");
        assert!(following.min.y < screen.max.y, "following content was pushed outside the panel: {following:?}");
    }
}
