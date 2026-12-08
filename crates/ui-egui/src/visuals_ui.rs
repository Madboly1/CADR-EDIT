//! "Visuals (AI)": the dialog for `visual.analyze` (transcript → visual plan) plus the per-scene
//! type buttons from the user's CADR-Vision flow. Scene cards list what was said, the idea and
//! the reason; each card offers the visual types Gemini proposed for it.
//!
//! Privacy rules (same as the engine): the Analyze button is the one explicit click that sends
//! the selected audio to Google (the checkbox restates it and resets after every send). A type
//! button does not send anything by itself: it opens an editable box holding the exact text that
//! would leave, names the service it would go to, and waits for a separate send click. That text
//! is the scene's query or prompt, never anything from the project. Results are previews; putting
//! one in the project is always a separate button.
//!
//! Raster results (photos, footage, AI images) show their title, source and credit in this dialog
//! and appear on the timeline once added: the dialog draws vector previews only. Map frames are
//! off: no keyless tile source allows this use, so the MAP button stays disabled and says so.
//!
//! Automation ids: `visuals.dialog`, `visuals.understand`, `visuals.analyze`, `visuals.generate`,
//! `visuals.prev`, `visuals.next`, `visuals.preview`, `visuals.add`, `visuals.close`.

use std::collections::HashMap;

use egui::{Color32, RichText};
use filmcraft_engine::secret_store::GEMINI_API_KEY;
use filmcraft_engine::visual_plan::VisualItem;
use serde_json::{Value, json};

use crate::FilmcraftApp;
use crate::dock::PanelKind;

/// One fetched icon candidate (validated SVG from `visual.searchIcons`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IconHit {
    pub name: String,
    pub svg: String,
    pub shapes: usize,
}

/// One candidate of any other type: what the dialog shows and what adding it needs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hit {
    /// STOCK_IMAGE, STOCK_VIDEO or AI_IMAGE.
    pub kind: String,
    pub title: String,
    pub provider: String,
    /// The URL the bytes come from.
    pub url: String,
    /// The prompt an AI image was built from.
    pub prompt: String,
    /// The license, creator and source page the provider reported, shown and carried on add.
    pub license: String,
    pub license_url: String,
    pub creator: String,
    pub source_url: String,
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
    /// The type button waiting for its separate send click: (scene index, type).
    pub pending: Option<(usize, String)>,
    /// The editable text that would be sent for `pending`.
    pub draft: String,
    /// Stock and AI candidates, keyed by scene index and type.
    pub hits: HashMap<(usize, String), Vec<Hit>>,
    /// Pager position per scene and type.
    pub hit_page: HashMap<(usize, String), usize>,
    /// The icon strip while it slides to another page.
    pub slide: Option<Slide>,
}

/// One carousel slide: the pager position eases from `from` to `to`, the way the reference plugin's
/// carousel moves its cards.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Slide {
    pub from: f32,
    pub to: f32,
    /// `Context::input(|i| i.time)` when the arrow was pressed.
    pub started: f64,
}

/// How long one slide takes (the plugin's 560 ms transform transition).
const SLIDE_SECONDS: f64 = 0.56;

/// Show the flow in its own Visuals (AI) panel: the panel switches from its card to this, no window
/// involved. Reached from that panel's card and from the Text panel's Visuals button.
pub fn open(app: &mut FilmcraftApp) {
    app.ui.visuals.open = true;
    app.show_panel(PanelKind::AiVisuals);
    app.ui.focused = PanelKind::AiVisuals;
}

/// `mm:ss.s` for the card header.
fn fmt_time(seconds: f64) -> String {
    let m = (seconds / 60.0).floor() as u64;
    let s = seconds % 60.0;
    format!("{m:02}:{s:04.1}")
}

/// The 5 type buttons of the CADR-Vision flow, in his order.
const TYPE_BUTTONS: [(&str, &str); 5] = [("STOCK_VIDEO", "VIDEO"), ("STOCK_IMAGE", "IMAGE"), ("ICON", "ICON"), ("MAP", "MAP"), ("AI_IMAGE", "AI")];

/// The query or prompt a scene offers for one type.
fn scene_text(item: &VisualItem, kind: &str) -> (String, String) {
    let option = item.options.iter().find(|o| o.kind == kind);
    let query = option.map(|o| o.query.clone()).unwrap_or_default();
    let prompt = option.map(|o| o.prompt.clone()).unwrap_or_default();
    let fallback = if item.idea.is_empty() { item.said.clone() } else { item.idea.clone() };
    let query = if query.is_empty() { fallback.clone() } else { query };
    let prompt = if prompt.is_empty() { fallback } else { prompt };
    (query, prompt)
}

/// The service a type's text would go to, named before anything is sent.
fn provider_name(kind: &str) -> &'static str {
    match kind {
        "ICON" => "Iconify",
        "STOCK_VIDEO" | "STOCK_IMAGE" => "Wikimedia Commons / Openverse",
        "AI_IMAGE" => "Pollinations",
        _ => "",
    }
}

/// The credit line for a result: creator and license when the provider reported them.
fn credit_line(hit: &Hit) -> String {
    if hit.kind == "AI_IMAGE" {
        return tl!("AI-generated image (Pollinations, free, rate-limited)").to_string();
    }
    let mut parts: Vec<String> = Vec::new();
    if !hit.creator.is_empty() {
        parts.push(hit.creator.clone());
    }
    if !hit.license.is_empty() {
        parts.push(hit.license.clone());
    }
    if parts.is_empty() {
        return tl!("Credit unknown: check the source page before publishing").to_string();
    }
    parts.join(" · ")
}

/// The next page for a step, wrapped around the ends.
fn wrap_page(page: i64, len: usize) -> usize {
    let n = len as i64;
    (((page % n) + n) % n) as usize
}

/// Where the icon strip is: the pager position, still moving for `SLIDE_SECONDS` after an arrow.
fn carousel_pos(ctx: &egui::Context, slide: Option<Slide>, page: usize) -> f32 {
    let Some(s) = slide else { return page as f32 };
    let t = ((ctx.input(|input| input.time) - s.started) / SLIDE_SECONDS).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }
    // ease-out, the shape of the plugin's cubic-bezier(.16, 1, .3, 1)
    s.from + (s.to - s.from) * (1.0 - (1.0 - t).powi(5))
}

/// The icon's shapes, fitted into `rect` and dimmed by `alpha`.
fn draw_icon_in(painter: &egui::Painter, rect: egui::Rect, svg: &str, alpha: f32) {
    let Ok(doc) = filmcraft_text::svg::parse(svg) else { return };
    if doc.width <= 0.0 || doc.height <= 0.0 {
        return;
    }
    let scale = ((rect.width() - 16.0) / doc.width).min((rect.height() - 16.0) / doc.height);
    let origin = rect.center() - egui::vec2(doc.width, doc.height) * scale / 2.0;
    for (pts, color) in crate::image_to_svg_ui::flatten(&doc) {
        let line: Vec<egui::Pos2> = pts.iter().map(|p| origin + egui::vec2(p[0], p[1]) * scale).collect();
        painter.add(egui::Shape::line(line, egui::Stroke::new(1.5, color.gamma_multiply(alpha))));
    }
}

/// The icon strip: the chosen icon centred and full size, the one before it and the one after it
/// smaller and dimmed at the sides (the reference plugin's carousel). `pos` is the pager position,
/// fractional while it slides. Returns the centre card's response.
fn icon_carousel(ui: &mut egui::Ui, hits: &[IconHit], pos: f32) -> egui::Response {
    let width = ui.available_width().min(520.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 168.0), egui::Sense::hover());
    let card = egui::vec2(rect.width() * 0.72, rect.height());
    let painter = ui.painter().with_clip_rect(rect);
    let base = pos.round() as i64;
    let mut centre = rect;
    for k in -1..=1i64 {
        let idx = base + k;
        if idx < 0 || idx as usize >= hits.len() {
            continue;
        }
        let delta = (idx as f32 - pos).abs().min(1.0);
        let r =
            egui::Rect::from_center_size(egui::pos2(rect.center().x + (idx as f32 - pos) * 0.51 * rect.width(), rect.center().y), card * (1.0 - 0.22 * delta));
        let alpha = 1.0 - 0.66 * delta;
        painter.rect_filled(r, 6.0, Color32::from_gray(24).gamma_multiply(alpha));
        draw_icon_in(&painter, r, &hits[idx as usize].svg, alpha);
        if k == 0 {
            centre = r;
        }
    }
    ui.interact(centre, ui.scope_id().with("visuals-icon-centre"), egui::Sense::click())
}

/// Draw the flow inside the AI panel's body while it is open.
pub(crate) fn show_in_panel(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    if !app.ui.visuals.open {
        return;
    }
    let ctx = ui.ctx().clone();
    let t = app.tokens;
    let mut st = std::mem::take(&mut app.ui.visuals);
    let configured = app.session.secrets.is_configured(GEMINI_API_KEY);
    let mut analyze = false;
    let mut generate: Option<(usize, String)> = None;
    let mut page_step: Option<(usize, String, i64)> = None;
    let mut add: Option<(usize, String)> = None;
    // The send box is edited inside the scroll area, which borrows the scene list, so it lives in
    // locals here and is written back after the window closes.
    let mut pending = st.pending.clone();
    let mut draft = st.draft.clone();

    crate::rtl::row_centered(ui, |ui| {
        let back = ui.add(egui::Button::new(RichText::new(format!("\u{2039} {}", crate::i18n::t("AI actions"))).size(11.5)).frame(false));
        app.auto.add_response("visuals.close", &back, "AI actions");
        if back.clicked() {
            app.ui.visuals.open = false;
        }
        ui.label(RichText::new(crate::i18n::t("Visuals (AI)")).size(12.0).strong().color(t.text));
    });
    ui.add_space(4.0);
    {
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
        crate::rtl::row_centered(ui, |ui| {
            let can_analyze = configured && st.understood;
            let r = ui.add_enabled(can_analyze, egui::Button::new(tl!("Analyze selected audio")));
            app.auto.add_response("visuals.analyze", &r, tl!("Analyze selected audio"));
            analyze = r.clicked() && can_analyze;
            if st.audio_seconds > 0.0 {
                ui.label(RichText::new(tlf!("{n} scenes from {s} of audio", n = st.visuals.len(), s = fmt_time(st.audio_seconds))).color(Color32::GRAY));
            }
        });
        ui.add_space(6.0);

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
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
                    crate::rtl::row_centered(ui, |ui| {
                        for (kind, label) in TYPE_BUTTONS {
                            let has_option = item.options.iter().any(|o| o.kind == kind);
                            // Maps stay off until a keyless, compliant tile source exists.
                            let enabled = has_option && kind != "MAP";
                            let r = ui.add_enabled(enabled, egui::Button::new(label));
                            if r.clicked() && enabled {
                                // Nothing is sent here: the box below names the service and waits
                                // for its own send click.
                                let (query, prompt) = scene_text(item, kind);
                                pending = Some((i, kind.to_string()));
                                draft = if kind == "AI_IMAGE" { prompt } else { query };
                            }
                            if i == 0 {
                                app.auto.add_response("visuals.generate", &r, label);
                            }
                        }
                    });
                    if item.options.iter().any(|o| o.kind == "MAP") {
                        ui.label(RichText::new(tl!("Map frames are off: no free tile source allows this use yet.")).small().color(Color32::GRAY));
                    }

                    // The exact text that would leave, editable, with the service named.
                    if let Some((pi, pk)) = pending.clone().filter(|(pi, _)| *pi == i) {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(tlf!("This text goes to {p}. Edit it if you want, then send.", p = provider_name(&pk)))
                                .small()
                                .color(Color32::from_rgb(0xe0, 0xa0, 0x30)),
                        );
                        let r = ui.add(egui::TextEdit::multiline(&mut draft).desired_rows(2).desired_width(f32::INFINITY));
                        app.auto.add_response("visuals.sendText", &r, "Text that will be sent");
                        crate::rtl::row_centered(ui, |ui| {
                            let can_send = !draft.trim().is_empty();
                            let send = ui.add_enabled(can_send, egui::Button::new(tlf!("Send to {p}", p = provider_name(&pk))));
                            if i == 0 {
                                app.auto.add_response("visuals.send", &send, "Send");
                            }
                            if send.clicked() && can_send {
                                generate = Some((pi, pk.clone()));
                            }
                            let cancel = ui.button(tl!("Cancel"));
                            if cancel.clicked() {
                                pending = None;
                            }
                        });
                    }

                    // Icon results: an SVG preview per candidate, the one type that previews here.
                    if let Some(hits) = st.icons.get(&i) {
                        if hits.is_empty() {
                            ui.label(RichText::new(tl!("No icons matched. Regenerate or try another type.")).color(Color32::GRAY));
                        } else {
                            let page = st.page.get(&i).copied().unwrap_or(0).min(hits.len() - 1);
                            crate::rtl::row_centered(ui, |ui| {
                                let r = ui.button("◀");
                                if i == 0 {
                                    app.auto.add_response("visuals.prev", &r, "◀");
                                }
                                if r.clicked() {
                                    page_step = Some((i, "ICON".to_string(), -1));
                                }
                                ui.label(format!("{} / {}", page + 1, hits.len()));
                                let r = ui.button("▶");
                                if i == 0 {
                                    app.auto.add_response("visuals.next", &r, "▶");
                                }
                                if r.clicked() {
                                    page_step = Some((i, "ICON".to_string(), 1));
                                }
                                ui.label(RichText::new(&hits[page].name).color(Color32::GRAY));
                            });
                            let pos = carousel_pos(&ctx, st.slide, page);
                            let r = icon_carousel(ui, hits, pos);
                            if i == 0 {
                                app.auto.add_response("visuals.preview", &r, tl!("Preview"));
                            }
                            crate::rtl::row_centered(ui, |ui| {
                                let r = ui.button(tl!("Add as editable layers"));
                                if i == 0 {
                                    app.auto.add_response("visuals.add", &r, tl!("Add as editable layers"));
                                }
                                if r.clicked() {
                                    add = Some((i, "ICON".to_string()));
                                }
                                ui.label(RichText::new(tl!("Preview only, nothing is added yet.")).small().color(Color32::GRAY));
                            });
                        }
                    }

                    // Stock, map and AI results: title and source here, on the timeline once added.
                    for (kind, _) in TYPE_BUTTONS {
                        if kind == "ICON" {
                            continue;
                        }
                        let key = (i, kind.to_string());
                        let Some(hits) = st.hits.get(&key) else { continue };
                        if hits.is_empty() {
                            ui.label(RichText::new(tl!("Nothing found for this scene. Try another type.")).color(Color32::GRAY));
                            continue;
                        }
                        let page = st.hit_page.get(&key).copied().unwrap_or(0).min(hits.len() - 1);
                        let hit = &hits[page];
                        crate::rtl::row_centered(ui, |ui| {
                            let r = ui.button("◀");
                            if i == 0 {
                                app.auto.add_response("visuals.prev", &r, "◀");
                            }
                            if r.clicked() {
                                page_step = Some((i, kind.to_string(), -1));
                            }
                            ui.label(format!("{} / {}", page + 1, hits.len()));
                            let r = ui.button("▶");
                            if i == 0 {
                                app.auto.add_response("visuals.next", &r, "▶");
                            }
                            if r.clicked() {
                                page_step = Some((i, kind.to_string(), 1));
                            }
                        });
                        ui.label(RichText::new(&hit.title).strong());
                        ui.label(RichText::new(&hit.provider).small().color(Color32::GRAY));
                        if kind == "AI_IMAGE" && !hit.prompt.is_empty() {
                            ui.label(RichText::new(&hit.prompt).small().color(Color32::GRAY));
                        }
                        ui.label(RichText::new(tlf!("Credit: {c}", c = credit_line(hit))).small().color(Color32::GRAY));
                        if !hit.source_url.is_empty() {
                            ui.label(RichText::new(&hit.source_url).small().color(Color32::GRAY));
                        }
                        crate::rtl::row_centered(ui, |ui| {
                            let r = ui.button(tl!("Add to the timeline"));
                            if i == 0 {
                                app.auto.add_response("visuals.add", &r, tl!("Add to the timeline"));
                            }
                            if r.clicked() {
                                add = Some((i, kind.to_string()));
                            }
                            ui.label(RichText::new(tl!("Preview only, nothing is added yet.")).small().color(Color32::GRAY));
                        });
                    }
                });
                ui.add_space(4.0);
            }
        });

        if !st.status.is_empty() {
            let color = if st.error { Color32::from_rgb(0xe0, 0x60, 0x60) } else { Color32::GRAY };
            ui.label(RichText::new(&st.status).color(color));
        }
    }

    st.pending = pending;
    st.draft = draft;

    // Paging: an arrow moves one result on, and the icon strip slides to the new card.
    if let Some((i, kind, step)) = page_step {
        let now = ctx.input(|input| input.time);
        if kind == "ICON" {
            let len = st.icons.get(&i).map_or(0, Vec::len);
            if len > 0 {
                let from = st.page.get(&i).copied().unwrap_or(0).min(len - 1);
                let to = wrap_page(from as i64 + step, len);
                st.page.insert(i, to);
                st.slide = Some(Slide { from: from as f32, to: to as f32, started: now });
            }
        } else {
            let key = (i, kind);
            let len = st.hits.get(&key).map_or(0, Vec::len);
            if len > 0 {
                let from = st.hit_page.get(&key).copied().unwrap_or(0).min(len - 1);
                st.hit_page.insert(key, wrap_page(from as i64 + step, len));
            }
        }
    }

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
                st.slide = None;
                st.hits.clear();
                st.hit_page.clear();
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

    if let Some((i, kind)) = generate.clone().filter(|(i, _)| st.visuals.get(*i).is_some()) {
        let key = (i, kind.clone());
        let outcome = match kind.as_str() {
            "ICON" => app.session.execute("visual.searchIcons", json!({"query": st.draft, "limit": 4})).map(|v| {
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
                let n = hits.len();
                st.page.insert(i, 0);
                st.icons.insert(i, hits);
                st.slide = None;
                st.status = tlf!("{n} icons found. Nothing was added.", n = n).to_string();
                st.error = false;
            }),
            "STOCK_IMAGE" | "STOCK_VIDEO" => app.session.execute("visual.searchStock", json!({"type": kind, "query": st.draft, "limit": 4})).map(|v| {
                let hits: Vec<Hit> = v["results"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|r| Hit {
                                kind: kind.clone(),
                                title: r["title"].as_str().unwrap_or("").to_string(),
                                provider: r["provider"].as_str().unwrap_or("").to_string(),
                                url: r["url"].as_str().unwrap_or("").to_string(),
                                license: r["license"].as_str().unwrap_or("").to_string(),
                                license_url: r["licenseUrl"].as_str().unwrap_or("").to_string(),
                                creator: r["creator"].as_str().unwrap_or("").to_string(),
                                source_url: r["sourceUrl"].as_str().unwrap_or("").to_string(),
                                ..Default::default()
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let n = hits.len();
                st.hit_page.insert(key.clone(), 0);
                st.hits.insert(key.clone(), hits);
                st.status = tlf!("{n} results found. Nothing was added.", n = n).to_string();
                st.error = false;
            }),
            "AI_IMAGE" => app.session.execute("visual.generateAiImage", json!({"prompt": st.draft})).map(|v| {
                let hit = Hit {
                    kind: kind.clone(),
                    title: v["prompt"].as_str().unwrap_or("").to_string(),
                    provider: "Pollinations · free, rate-limited per IP".to_string(),
                    url: v["url"].as_str().unwrap_or("").to_string(),
                    prompt: v["prompt"].as_str().unwrap_or("").to_string(),
                    ..Default::default()
                };
                st.hit_page.insert(key.clone(), 0);
                st.hits.insert(key.clone(), vec![hit]);
                st.status = tl!("Prompt ready. Nothing was generated yet.").to_string();
                st.error = false;
            }),
            _ => Ok(()),
        };
        if let Err(e) = outcome {
            st.status = e.to_string();
            st.error = true;
        }
        st.pending = None;
    }

    if let Some((i, kind)) = add.clone() {
        let start = st.visuals.get(i).map_or(0.0, |v| v.start);
        let key = (i, kind.clone());
        let page = if kind == "ICON" { st.page.get(&i).copied().unwrap_or(0) } else { st.hit_page.get(&key).copied().unwrap_or(0) };
        let outcome: filmcraft_engine::Result<Value> = match kind.as_str() {
            "ICON" => {
                let svg = st.icons.get(&i).and_then(|h| h.get(page)).map(|h| h.svg.clone()).unwrap_or_default();
                // The icon lands where the scene sits, for as long as the scene lasts.
                let end = st.visuals.get(i).map_or(0.0, |v| v.end);
                let len = if end > start { end - start } else { 5.0 };
                let at = filmcraft_engine::time::Tick::from_seconds_f64(start);
                app.session.execute("graphics.addSvgLayers", json!({"svg": svg, "seconds": len, "time": at.0}))
            }
            _ => {
                let hit = st.hits.get(&key).and_then(|h| h.get(page)).cloned();
                match hit {
                    Some(hit) => {
                        let credit = credit_line(&hit);
                        app.session.execute("visual.fetchMedia", json!({"url": hit.url, "type": hit.kind, "title": hit.title, "credit": credit}))
                    }
                    None => Err(filmcraft_engine::EngineError::Other("pick a result first".into())),
                }
            }
        };
        match outcome {
            Ok(v) => match v["item"].as_u64() {
                Some(item) => {
                    // The scene's own window: the visual is cut to the length of what was said there.
                    let end = st.visuals.get(i).map_or(0.0, |v| v.end);
                    match app.session.execute("visual.placeOnTimeline", json!({"item": item, "start": start, "end": end})) {
                        Ok(placed) => {
                            let track = placed["track"].as_str().unwrap_or("").to_string();
                            st.status = if end > start {
                                tlf!("Added to {track} ({from} - {to})", track = track, from = fmt_time(start), to = fmt_time(end)).to_string()
                            } else {
                                tlf!("Added to {track}", track = track).to_string()
                            };
                            st.error = false;
                        }
                        Err(e) => {
                            st.status = format!("{}: {e}", tl!("Added to the project, but not to the timeline"));
                            st.error = true;
                        }
                    }
                }
                None => {
                    // Icons come back as a graphic clip already on the timeline, not as a project item.
                    let on_timeline = v["clip"].as_u64().is_some();
                    st.status = if on_timeline { tl!("Added to the timeline.").to_string() } else { tl!("Added to the project.").to_string() };
                    st.error = false;
                }
            },
            Err(e) => {
                st.status = e.to_string();
                st.error = true;
            }
        }
    }

    app.ui.visuals = st;
}
