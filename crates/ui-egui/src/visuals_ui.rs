//! "Visuals (AI)": the dialog for `visual.analyze` (transcript → visual plan) plus the per-scene
//! type buttons from the user's CADR-Vision flow. Scene cards list what was said, the idea and
//! the reason; each card offers the visual types Gemini proposed for it.
//!
//! Privacy rules (same as the engine): the Analyze button is the one explicit click that sends
//! the selected audio to Google (the checkbox restates it and resets after every send). Fetching
//! an icon sends only that scene's query text to the free Iconify API (no key, no project data).
//! Results are previews; adding layers is always a separate button.
//!
//! Automation ids: `visuals.dialog`, `visuals.understand`, `visuals.analyze`, `visuals.generate`,
//! `visuals.prev`, `visuals.next`, `visuals.preview`, `visuals.add`, `visuals.close`.

use std::collections::HashMap;

use egui::{Color32, RichText};
use filmcraft_engine::secret_store::GEMINI_API_KEY;
use filmcraft_engine::visual_plan::VisualItem;
use serde_json::json;

use crate::FilmcraftApp;

/// One fetched icon candidate (validated SVG from `visual.searchIcons`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IconHit {
    pub name: String,
    pub svg: String,
    pub shapes: usize,
}

/// Transient state of the dialog (not saved with the project).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VisualsState {
    pub open: bool,
    /// "I understand the selected audio goes to Google" for the next Analyze click.
    pub understood: bool,
    pub status: String,
    pub error: bool,
    /// Model + audio length from the last analysis.
    pub model: String,
    pub audio_seconds: f64,
    /// The validated scene cards.
    pub visuals: Vec<VisualItem>,
    /// Icon candidates per scene index, after that scene's ICON button was pressed.
    pub icons: HashMap<usize, Vec<IconHit>>,
    /// Pager position per scene index.
    pub page: HashMap<usize, usize>,
}

/// Open the dialog (from the Text panel, next to Generate Captions).
pub fn open(app: &mut FilmcraftApp) {
    app.ui.visuals.open = true;
}

/// `mm:ss.s` for the card header.
fn fmt_time(seconds: f64) -> String {
    let m = (seconds / 60.0).floor() as u64;
    let s = seconds % 60.0;
    format!("{m:02}:{s:04.1}")
}

/// The 5 type buttons of the CADR-Vision flow, in his order.
const TYPE_BUTTONS: [(&str, &str); 5] = [("STOCK_VIDEO", "VIDEO"), ("STOCK_IMAGE", "IMAGE"), ("ICON", "ICON"), ("MAP", "MAP"), ("AI_IMAGE", "AI")];

/// Draw the dialog while it is open.
pub(crate) fn show(app: &mut FilmcraftApp, ctx: &egui::Context) {
    if !app.ui.visuals.open {
        return;
    }
    let mut st = std::mem::take(&mut app.ui.visuals);
    let configured = app.session.secrets.is_configured(GEMINI_API_KEY);
    let (mut analyze, mut close) = (false, false);
    let mut generate: Option<(usize, String)> = None;
    let mut page_step: Option<(usize, i64)> = None;
    let mut add_icon: Option<usize> = None;

    let title = tl!("Visuals (AI)");
    egui::Window::new(title).id(egui::Id::unique("visuals-dialog")).collapsible(false).resizable(true).default_width(460.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_max_width(520.0);
        ui.label(
            RichText::new(tl!("Analyzing sends the selected audio to Google (Gemini) with your own key. On unpaid use Google may keep and review inputs. Do not use private or client material."))
                .color(Color32::from_rgb(0xe0, 0xa0, 0x30)),
        );
        ui.add_space(4.0);
        let r = ui.checkbox(&mut st.understood, tl!("I understand the selected audio goes to Google"));
        app.auto.add_response("visuals.understand", &r, tl!("I understand the selected audio goes to Google"));
        if !configured {
            ui.label(tl!("Add your Gemini key first: Settings ▸ Media Analysis & Transcription."));
        }
        ui.horizontal(|ui| {
            let can_analyze = configured && st.understood;
            let r = ui.add_enabled(can_analyze, egui::Button::new(tl!("Analyze selected audio")));
            app.auto.add_response("visuals.analyze", &r, tl!("Analyze selected audio"));
            analyze = r.clicked() && can_analyze;
            if st.audio_seconds > 0.0 {
                ui.label(RichText::new(tlf!("{n} scenes from {s} of audio", n = st.visuals.len(), s = fmt_time(st.audio_seconds))).color(Color32::GRAY));
            }
        });
        ui.add_space(6.0);

        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            for (i, item) in st.visuals.iter().enumerate() {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_max_width(490.0);
                    ui.label(RichText::new(format!("{} – {}", fmt_time(item.start), fmt_time(item.end))).strong());
                    if !item.said.is_empty() {
                        ui.label(RichText::new(&item.said).italics());
                    }
                    if !item.idea.is_empty() {
                        ui.label(&item.idea);
                    }
                    if !item.reason.is_empty() {
                        ui.label(RichText::new(&item.reason).small().color(Color32::GRAY));
                    }
                    ui.horizontal(|ui| {
                        for (kind, label) in TYPE_BUTTONS {
                            let has_option = item.options.iter().any(|o| o.kind == kind);
                            // Stage 2 wires ICON; the other types arrive in the next stage.
                            let wired = kind == "ICON";
                            let r = ui.add_enabled(has_option && wired, egui::Button::new(label));
                            if r.clicked() {
                                generate = Some((i, kind.to_string()));
                            }
                            if i == 0 {
                                app.auto.add_response("visuals.generate", &r, label);
                            }
                        }
                    });
                    if let Some(hits) = st.icons.get(&i) {
                        if hits.is_empty() {
                            ui.label(RichText::new(tl!("No icons matched. Regenerate or try another type.")).color(Color32::GRAY));
                        } else {
                            let page = st.page.get(&i).copied().unwrap_or(0).min(hits.len() - 1);
                            ui.horizontal(|ui| {
                                let r = ui.button("◀");
                                if i == 0 {
                                    app.auto.add_response("visuals.prev", &r, "◀");
                                }
                                if r.clicked() {
                                    page_step = Some((i, -1));
                                }
                                ui.label(format!("{} / {}", page + 1, hits.len()));
                                let r = ui.button("▶");
                                if i == 0 {
                                    app.auto.add_response("visuals.next", &r, "▶");
                                }
                                if r.clicked() {
                                    page_step = Some((i, 1));
                                }
                                ui.label(RichText::new(&hits[page].name).color(Color32::GRAY));
                            });
                            let r = crate::image_to_svg_ui::draw_preview(ui, &hits[page].svg);
                            if i == 0 {
                                app.auto.add_response("visuals.preview", &r, tl!("Preview"));
                            }
                            ui.horizontal(|ui| {
                                let r = ui.button(tl!("Add as editable layers"));
                                if i == 0 {
                                    app.auto.add_response("visuals.add", &r, tl!("Add as editable layers"));
                                }
                                if r.clicked() {
                                    add_icon = Some(i);
                                }
                                ui.label(RichText::new(tl!("Preview only, nothing is added yet.")).small().color(Color32::GRAY));
                            });
                        }
                    }
                });
                ui.add_space(4.0);
            }
        });

        if !st.status.is_empty() {
            let color = if st.error { Color32::from_rgb(0xe0, 0x60, 0x60) } else { Color32::GRAY };
            ui.label(RichText::new(&st.status).color(color));
        }
        let r = ui.button(tl!("Close"));
        app.auto.add_response("visuals.close", &r, tl!("Close"));
        close = r.clicked();
    });

    if analyze {
        st.status.clear();
        st.error = false;
        match app.session.execute("visual.analyze", json!({"confirmSend": true})) {
            Ok(v) => {
                st.model = v["model"].as_str().unwrap_or("").to_string();
                st.audio_seconds = v["audioSeconds"].as_f64().unwrap_or(0.0);
                st.visuals = serde_json::from_value(v["visuals"].clone()).unwrap_or_default();
                st.icons.clear();
                st.page.clear();
                st.status = tlf!("{n} visual opportunities found. Nothing was added.", n = st.visuals.len()).to_string();
            }
            Err(e) => {
                st.status = e.to_string();
                st.error = true;
            }
        }
        // consent was for this one analysis
        st.understood = false;
    }
    if let Some((i, kind)) = generate
        && kind == "ICON"
        && let Some(option) = st.visuals.get(i).and_then(|v| v.options.iter().find(|o| o.kind == "ICON"))
    {
        let query = option.query.clone();
        match app.session.execute("visual.searchIcons", json!({"query": query, "limit": 4})) {
            Ok(v) => {
                let hits: Vec<IconHit> = v["results"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|r| IconHit {
                                name: r["name"].as_str().unwrap_or("").to_string(),
                                svg: r["svg"].as_str().unwrap_or("").to_string(),
                                shapes: r["shapes"].as_u64().unwrap_or(0) as usize,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                st.page.insert(i, 0);
                st.icons.insert(i, hits);
                st.error = false;
            }
            Err(e) => {
                st.status = e.to_string();
                st.error = true;
            }
        }
    }
    if let Some((i, step)) = page_step
        && let Some(hits) = st.icons.get(&i)
        && !hits.is_empty()
    {
        let page = st.page.get(&i).copied().unwrap_or(0) as i64;
        let n = hits.len() as i64;
        st.page.insert(i, ((page + step).rem_euclid(n)) as usize);
    }
    if let Some(i) = add_icon
        && let Some(hits) = st.icons.get(&i)
    {
        let page = st.page.get(&i).copied().unwrap_or(0).min(hits.len() - 1);
        match app.session.execute("graphics.addSvgLayers", json!({"svg": hits[page].svg.clone()})) {
            Ok(v) => {
                st.status = tlf!("Added {n} editable layers.", n = v["layers"].as_u64().unwrap_or(0)).to_string();
                st.error = false;
            }
            Err(e) => {
                st.status = e.to_string();
                st.error = true;
            }
        }
    }
    if close {
        st.open = false;
    }
    app.ui.visuals = st;
}
