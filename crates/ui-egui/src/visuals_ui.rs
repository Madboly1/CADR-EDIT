//! "Visuals (AI)": the dialog for `visual.analyze` (transcript → visual plan) plus the per-scene
//! type buttons from the user's CADR-Vision flow. Scene cards list what was said, the idea and
//! the reason; each card offers the visual types Gemini proposed for it.
//!
//! Privacy rules (same as the engine): the Analyze button is the one explicit click that sends
//! the selected audio to Google (the checkbox restates it and resets after every send). Searching
//! a type sends only that scene's query text to a free, keyless service (Iconify, Wikimedia
//! Commons, Openverse, OpenStreetMap, Pollinations), never anything from the project. Results are
//! previews; putting one in the project is always a separate button.
//!
//! Raster results (photos, footage, maps, AI images) show their title and source in this dialog
//! and appear on the timeline once added: the dialog draws vector previews only.
//!
//! Automation ids: `visuals.dialog`, `visuals.understand`, `visuals.analyze`, `visuals.generate`,
//! `visuals.prev`, `visuals.next`, `visuals.preview`, `visuals.add`, `visuals.close`.

use std::collections::HashMap;

use egui::{Color32, RichText};
use filmcraft_engine::secret_store::GEMINI_API_KEY;
use filmcraft_engine::visual_plan::VisualItem;
use serde_json::{Value, json};

use crate::FilmcraftApp;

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
    /// STOCK_IMAGE, STOCK_VIDEO, MAP or AI_IMAGE.
    pub kind: String,
    pub title: String,
    pub provider: String,
    /// The URL the bytes come from (empty for a map, which is composed on add).
    pub url: String,
    /// The prompt an AI image was built from.
    pub prompt: String,
    /// Map position and framing.
    pub label: String,
    pub lat: f64,
    pub lon: f64,
    pub zoom: u32,
    pub style: String,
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
    /// Stock, map and AI candidates, keyed by scene index and type.
    pub hits: HashMap<(usize, String), Vec<Hit>>,
    /// Pager position per scene and type.
    pub hit_page: HashMap<(usize, String), usize>,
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

/// Draw the dialog while it is open.
pub(crate) fn show(app: &mut FilmcraftApp, ctx: &egui::Context) {
    if !app.ui.visuals.open {
        return;
    }
    let mut st = std::mem::take(&mut app.ui.visuals);
    let configured = app.session.secrets.is_configured(GEMINI_API_KEY);
    let (mut analyze, mut close) = (false, false);
    let mut generate: Option<(usize, String)> = None;
    let mut page_step: Option<(usize, String, i64)> = None;
    let mut add: Option<(usize, String)> = None;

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

        egui::ScrollArea::vertical().max_height(430.0).show(ui, |ui| {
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
                            let r = ui.add_enabled(has_option, egui::Button::new(label));
                            if r.clicked() {
                                generate = Some((i, kind.to_string()));
                            }
                            if i == 0 {
                                app.auto.add_response("visuals.generate", &r, label);
                            }
                        }
                    });

                    // Icon results: an SVG preview per candidate, the one type that previews here.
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
                        ui.horizontal(|ui| {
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
                        let heading = if hit.label.is_empty() { hit.title.clone() } else { hit.label.clone() };
                        ui.label(RichText::new(heading).strong());
                        ui.label(RichText::new(&hit.provider).small().color(Color32::GRAY));
                        if kind == "AI_IMAGE" && !hit.prompt.is_empty() {
                            ui.label(RichText::new(&hit.prompt).small().color(Color32::GRAY));
                        }
                        ui.horizontal(|ui| {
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

    if let Some((i, kind)) = generate.clone() {
        let scene = st.visuals.get(i).cloned();
        if let Some(item) = scene {
            let (query, prompt) = scene_text(&item, &kind);
            let key = (i, kind.clone());
            let outcome = match kind.as_str() {
                "ICON" => app.session.execute("visual.searchIcons", json!({"query": query, "limit": 4})).map(|v| {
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
                    st.status = tlf!("{n} icons found. Nothing was added.", n = n).to_string();
                    st.error = false;
                }),
                "STOCK_IMAGE" | "STOCK_VIDEO" => app.session.execute("visual.searchStock", json!({"type": kind, "query": query, "limit": 4})).map(|v| {
                    let hits: Vec<Hit> = v["results"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .map(|r| Hit {
                                    kind: kind.clone(),
                                    title: r["title"].as_str().unwrap_or("").to_string(),
                                    provider: r["provider"].as_str().unwrap_or("").to_string(),
                                    url: r["url"].as_str().unwrap_or("").to_string(),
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
                "MAP" => app.session.execute("visual.searchMap", json!({"query": query})).map(|v| {
                    let hit = Hit {
                        kind: kind.clone(),
                        title: v["label"].as_str().unwrap_or("").to_string(),
                        provider: "OpenStreetMap".to_string(),
                        label: v["label"].as_str().unwrap_or("").to_string(),
                        lat: v["lat"].as_f64().unwrap_or(0.0),
                        lon: v["lon"].as_f64().unwrap_or(0.0),
                        zoom: v["zoom"].as_u64().unwrap_or(10) as u32,
                        style: v["style"].as_str().unwrap_or("dark").to_string(),
                        ..Default::default()
                    };
                    st.hit_page.insert(key.clone(), 0);
                    st.hits.insert(key.clone(), vec![hit]);
                    st.status = tl!("Map frame ready. Nothing was added yet.").to_string();
                    st.error = false;
                }),
                "AI_IMAGE" => app.session.execute("visual.generateAiImage", json!({"prompt": prompt})).map(|v| {
                    let hit = Hit {
                        kind: kind.clone(),
                        title: v["prompt"].as_str().unwrap_or("").to_string(),
                        provider: "Pollinations (free)".to_string(),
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
        }
    }

    if let Some((i, kind)) = add.clone() {
        let start = st.visuals.get(i).map_or(0.0, |v| v.start);
        let key = (i, kind.clone());
        let page = if kind == "ICON" { st.page.get(&i).copied().unwrap_or(0) } else { st.hit_page.get(&key).copied().unwrap_or(0) };
        let outcome: filmcraft_engine::Result<Value> = match kind.as_str() {
            "ICON" => {
                let svg = st.icons.get(&i).and_then(|h| h.get(page)).map(|h| h.svg.clone()).unwrap_or_default();
                app.session.execute("graphics.addSvgLayers", json!({"svg": svg}))
            }
            "MAP" => {
                let hit = st.hits.get(&key).and_then(|h| h.get(page)).cloned();
                match hit {
                    Some(hit) => {
                        app.session.execute("visual.addMap", json!({"lat": hit.lat, "lon": hit.lon, "zoom": hit.zoom, "style": hit.style, "label": hit.label}))
                    }
                    None => Err(filmcraft_engine::EngineError::Other("pick a map result first".into())),
                }
            }
            _ => {
                let hit = st.hits.get(&key).and_then(|h| h.get(page)).cloned();
                match hit {
                    Some(hit) => app.session.execute("visual.fetchMedia", json!({"url": hit.url, "type": hit.kind, "title": hit.title})),
                    None => Err(filmcraft_engine::EngineError::Other("pick a result first".into())),
                }
            }
        };
        match outcome {
            Ok(v) => match v["item"].as_u64() {
                Some(item) => match app.session.execute("timeline.place", json!({"item": item, "seconds": start})) {
                    Ok(_) => {
                        st.status = tl!("Added to the timeline.").to_string();
                        st.error = false;
                    }
                    Err(e) => {
                        st.status = format!("{}: {e}", tl!("Added to the project, but not to the timeline"));
                        st.error = true;
                    }
                },
                None => {
                    st.status = tl!("Added to the project.").to_string();
                    st.error = false;
                }
            },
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
