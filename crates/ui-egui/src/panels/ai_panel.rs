//! The AI panel: the editor's AI actions gathered in one place, as four cards.
//!
//! Every card runs the action the editor already has, through the same code: the captions and
//! silence cards call the helpers in [`text_ai`], the motion card shares [`motion_presets`]'
//! settings and its apply path, and Visuals (AI) opens the same dialog. Nothing is duplicated
//! and the Text panel keeps working the way it did.
//!
//! Automation ids: `ai.card.<captions|visuals|silence|motion>`, `ai.captions.generate`,
//! `ai.captions.language.<code>`, `ai.captions.wordByWord`, `ai.captions.removeFillers`,
//! `ai.captions.key`, `ai.visuals.open`, `ai.visuals.key`, `ai.silence.preset.<key>`,
//! `ai.silence.detect`, `ai.silence.clear`, `ai.silence.apply`, `ai.motion.kind.<kind>`,
//! `ai.motion.duration`, `ai.motion.easing.<name>`, `ai.motion.direction.<dir>`, `ai.motion.apply`.

use egui::{Align, CornerRadius, Layout, Rect, RichText, Stroke, StrokeKind, Ui, pos2, vec2};
use filmcraft_engine::secret_store::GEMINI_API_KEY;

use crate::FilmcraftApp;
use crate::panels::motion_presets;
use crate::panels::text_ai;
use crate::theme::Tokens;

/// Gap between cards.
const GAP: f32 = 10.0;
/// The panel's inner margin.
const PAD: f32 = 12.0;
/// A card's primary button height, as in the Text panel's big buttons.
const BTN_H: f32 = 36.0;
/// Below this width the cards stack in one scrolling column instead of a 2×2 grid.
const TWO_COLUMNS: f32 = 620.0;
/// A card's height in the one-column layout.
const CARD_H: f32 = 260.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Card {
    Captions,
    Visuals,
    Silence,
    Motion,
}

impl Card {
    const ALL: [Card; 4] = [Card::Captions, Card::Visuals, Card::Silence, Card::Motion];

    fn id(self) -> &'static str {
        match self {
            Card::Captions => "captions",
            Card::Visuals => "visuals",
            Card::Silence => "silence",
            Card::Motion => "motion",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Card::Captions => "Captions",
            Card::Visuals => "Visuals (AI)",
            Card::Silence => "Silence Cut",
            Card::Motion => "Motion Presets",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Card::Captions => "Turns the sequence audio into editable captions.",
            Card::Visuals => "Reads the audio and proposes B-roll, icons and image moments.",
            Card::Silence => "Detects the quiet parts and cuts them out of the selected clips.",
            Card::Motion => "Applies to the clips selected in the timeline.",
        }
    }

    fn action(self) -> &'static str {
        match self {
            Card::Captions => "Generate Captions",
            Card::Visuals => "Visuals (AI)…",
            Card::Silence => "Apply Cut",
            Card::Motion => "Apply to Selected Clips",
        }
    }

    /// The automation id of the card's primary button, after `ai.<card>.`.
    fn action_id(self) -> &'static str {
        match self {
            Card::Captions => "generate",
            Card::Visuals => "open",
            Card::Silence => "apply",
            Card::Motion => "apply",
        }
    }

    /// The cards that act through Gemini, and so need a key.
    fn needs_key(self) -> bool {
        matches!(self, Card::Captions | Card::Visuals)
    }
}

pub fn show(app: &mut FilmcraftApp, ui: &mut Ui, rect: Rect) {
    // The Visuals (AI) flow is part of this panel, not a window of its own: the card switches the
    // panel to the flow and its back row brings the cards back.
    if app.ui.visuals.open {
        // Same inset as the cards get, so the flow's back row does not sit flush against the
        // panel edge and clip its own glyphs.
        let body = rect.shrink(PAD);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt("ai-panel-visuals"));
        crate::visuals_ui::show_in_panel(app, &mut inner);
        return;
    }
    let t = app.tokens;
    let body = rect.shrink(PAD);
    if body.width() >= TWO_COLUMNS {
        let cw = (body.width() - GAP) / 2.0;
        let ch = (body.height() - GAP) / 2.0;
        for (i, card) in Card::ALL.into_iter().enumerate() {
            let at = body.min + vec2((i % 2) as f32 * (cw + GAP), (i / 2) as f32 * (ch + GAP));
            draw_card(app, ui, Rect::from_min_size(at, vec2(cw, ch)), card, &t);
        }
    } else {
        egui::ScrollArea::vertical().id_salt("ai-panel-scroll").auto_shrink([false, false]).show(ui, |ui| {
            for card in Card::ALL {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), CARD_H), egui::Sense::hover());
                draw_card(app, ui, r, card, &t);
                ui.add_space(GAP);
            }
        });
    }
}

/// One card: frame, header with its Gemini key state, the card's own controls, and the primary
/// action pinned to the bottom so every card reads the same way.
fn draw_card(app: &mut FilmcraftApp, ui: &mut Ui, r: Rect, card: Card, t: &Tokens) {
    ui.painter().rect_filled(r, CornerRadius::same(4), t.app_bg);
    ui.painter().rect_stroke(r, 4.0, Stroke::new(1.0, t.separator), StrokeKind::Inside);
    app.auto.add(&format!("ai.card.{}", card.id()), r, card.title());

    let inner = r.shrink(10.0);
    let button = Rect::from_min_max(pos2(inner.min.x, inner.max.y - BTN_H), inner.max);
    let content = Rect::from_min_max(inner.min, pos2(inner.max.x, (button.min.y - 6.0).max(inner.min.y)));

    let mut body = ui.new_child(egui::UiBuilder::new().max_rect(content).id_salt(("ai-card-body", card.id())));
    body.spacing_mut().item_spacing = vec2(6.0, 6.0);
    egui::ScrollArea::vertical().id_salt(("ai-card-scroll", card.id())).auto_shrink([false, false]).show(&mut body, |ui| {
        crate::rtl::row_centered(ui, |ui| {
            ui.label(RichText::new(crate::i18n::t(card.title())).size(12.0).strong().color(t.text));
            if card.needs_key() {
                ui.with_layout(crate::rtl::pick(Layout::right_to_left(Align::Center), Layout::left_to_right(Align::Center)), |ui| key_chip(app, ui, card, t));
            }
        });
        ui.add(egui::Label::new(RichText::new(crate::i18n::t(card.about())).size(11.0).color(t.text_dim)).wrap());
        match card {
            Card::Captions => captions_card(app, ui, t),
            Card::Visuals => {}
            Card::Silence => silence_card(app, ui, t),
            Card::Motion => motion_card(app, ui, t),
        }
    });

    let mut foot = ui.new_child(egui::UiBuilder::new().max_rect(button).id_salt(("ai-card-foot", card.id())));
    let resp = text_ai::big_button(&mut foot, crate::i18n::t(card.action()), t.accent, action_enabled(app, card), t.field_bg);
    app.auto.add(&format!("ai.{}.{}", card.id(), card.action_id()), resp.rect, card.action());
    if resp.clicked() {
        run_action(app, card);
    }
}

/// The Gemini key state of a card: set, or a way straight to the settings page that sets it.
fn key_chip(app: &mut FilmcraftApp, ui: &mut Ui, card: Card, t: &Tokens) {
    let configured = app.session.secrets.is_configured(GEMINI_API_KEY);
    let label = if configured { tl!("API Key: Configured") } else { tl!("Set API Key…") };
    let resp = ui.add_enabled(
        !configured,
        egui::Button::new(RichText::new(label).size(10.5).color(t.text_dim))
            .fill(t.field_bg)
            .stroke(Stroke::new(1.0, t.separator))
            .corner_radius(CornerRadius::same(4))
            .min_size(vec2(0.0, 20.0)),
    );
    app.auto.add(&format!("ai.{}.key", card.id()), resp.rect, "Gemini API Key");
    if !configured && resp.clicked() {
        let _ = crate::panels::settings::open(app, "mediaAnalysis");
    }
}

/// A chip that reads as chosen without relying on colour alone: the selected one is bold as well as
/// filled, so it stays obvious with any highlight colour the user picks (#395).
fn chip(ui: &mut Ui, on: bool, label: impl Into<String>) -> egui::Response {
    let text = egui::RichText::new(label.into());
    ui.selectable_label(on, if on { text.strong() } else { text })
}

fn captions_card(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    ui.label(RichText::new(tl!("Language")).size(11.0).color(t.text_dim));
    crate::rtl::row_wrapped(ui, |ui| {
        for &(code, label) in text_ai::SOURCE_LANGUAGES {
            let selected = app.ui.text_ai.language == code;
            let chip = chip(ui, selected, crate::i18n::t(label));
            app.auto.add(&format!("ai.captions.language.{code}"), chip.rect, label);
            if chip.clicked() {
                app.ui.text_ai.language = code.to_string();
            }
        }
    });
    let wb = ui.checkbox(&mut app.ui.text_ai.word_by_word, tl!("Word-by-word captions"));
    app.auto.add("ai.captions.wordByWord", wb.rect, "Word-by-word captions");
    let rf = ui.checkbox(&mut app.ui.text_ai.remove_fillers, tl!("Remove filler words"));
    app.auto.add("ai.captions.removeFillers", rf.rect, "Remove filler words");
    if wb.changed() || rf.changed() {
        app.ui.text_ai.rebuild_srt(&app.session.prefs.media_analysis.custom_fillers);
    }
}

fn silence_card(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    crate::rtl::row_wrapped(ui, |ui| {
        for (key, label, min_s, threshold, padding) in text_ai::SILENCE_PRESETS {
            let on = (app.ui.text_ai.min_silence_s - min_s).abs() < f64::EPSILON && (app.ui.text_ai.threshold_db - threshold).abs() < f64::EPSILON;
            let chip = chip(ui, on, crate::i18n::t(label));
            app.auto.add(&format!("ai.silence.preset.{key}"), chip.rect, label);
            if chip.clicked() {
                app.ui.text_ai.min_silence_s = min_s;
                app.ui.text_ai.threshold_db = threshold;
                app.ui.text_ai.padding_s = padding;
            }
        }
    });
    crate::rtl::row_centered(ui, |ui| {
        let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
        let detect = ui.add(egui::Button::new(tl!("Detect Silences")).min_size(vec2(w, 26.0)));
        app.auto.add("ai.silence.detect", detect.rect, "Detect Silences");
        if detect.clicked() {
            text_ai::detect_silences(app);
        }
        let clear = ui.add_enabled(!app.ui.text_ai.silence_ranges.is_empty(), egui::Button::new(tl!("Clear Preview")).min_size(vec2(w, 26.0)));
        app.auto.add("ai.silence.clear", clear.rect, "Clear Silence Preview");
        if clear.clicked() {
            text_ai::clear_silence_preview(app);
        }
    });
    if !app.ui.text_ai.silence_status.is_empty() {
        let color = if app.ui.text_ai.silence_error { t.danger } else { t.text_dim };
        ui.add(egui::Label::new(RichText::new(&app.ui.text_ai.silence_status).size(10.5).color(color)).wrap());
    }
}

fn motion_card(app: &mut FilmcraftApp, ui: &mut Ui, t: &Tokens) {
    crate::rtl::row_wrapped(ui, |ui| {
        for (id, label) in motion_presets::KINDS {
            let on = app.ui.motion_kind == *id;
            let chip = chip(ui, on, crate::i18n::t(label));
            app.auto.add(&format!("ai.motion.kind.{id}"), chip.rect, label);
            if chip.clicked() {
                app.ui.motion_kind = (*id).to_string();
                app.ui.motion_dir = None;
            }
        }
    });
    let length = ui.add(egui::Slider::new(&mut app.ui.motion_secs, 0.1..=5.0).suffix(" s").step_by(0.1).text(crate::i18n::t("Length")));
    app.auto.add("ai.motion.duration", length.rect, "Motion preset length");
    let kind = app.ui.motion_kind.clone();
    let dirs = motion_presets::directions(&kind);
    crate::rtl::row_wrapped(ui, |ui| {
        ui.label(RichText::new(tl!("Easing")).size(11.0).color(t.text_dim));
        for (name, label) in motion_presets::EASINGS {
            let on = app.ui.motion_easing == *name;
            let chip = chip(ui, on, crate::i18n::t(label));
            app.auto.add(&format!("ai.motion.easing.{name}"), chip.rect, label);
            if chip.clicked() {
                app.ui.motion_easing = (*name).to_string();
            }
        }
    });
    crate::rtl::row_wrapped(ui, |ui| {
        ui.label(RichText::new(tl!("Direction")).size(11.0).color(t.text_dim));
        let current = app.ui.motion_dir.clone().filter(|d| dirs.contains(&d.as_str()));
        for (id, label) in motion_presets::DIRECTIONS {
            if !dirs.contains(id) {
                continue;
            }
            let on = current.as_deref() == Some(*id);
            let chip = chip(ui, on, *label);
            app.auto.add(&format!("ai.motion.direction.{id}"), chip.rect, label);
            if chip.clicked() {
                app.ui.motion_dir = Some((*id).to_string());
            }
        }
    });
}

fn action_enabled(app: &FilmcraftApp, card: Card) -> bool {
    match card {
        Card::Captions | Card::Visuals => app.session.secrets.is_configured(GEMINI_API_KEY),
        Card::Silence => app.ui.text_ai.silence_ranges.iter().any(|r| r.included),
        Card::Motion => app.session.state.active_sequence.is_some(),
    }
}

fn run_action(app: &mut FilmcraftApp, card: Card) {
    match card {
        Card::Captions => {
            text_ai::generate_captions(app);
            app.ui.status = app.ui.text_ai.gemini_status.clone();
            // the SRT the run made is edited in the Text panel's Captions tab: open it there
            if !app.ui.text_ai.gemini_error {
                app.ui.text_ai.gemini_open = true;
            }
        }
        Card::Visuals => crate::visuals_ui::open(app),
        Card::Silence => {
            text_ai::apply_silence_cut(app);
            app.ui.status = app.ui.text_ai.silence_status.clone();
        }
        Card::Motion => motion_presets::apply_selected(app),
    }
}
