//! The Motion (AI) panel: the look comes from a style, a picture or a link; the scene comes from
//! the audio of the clip selected on the timeline; Gemini answers with a recipe, and Build sequence
//! lands that scene over the selection at its exact length.
//!
//! Nothing leaves the machine until the consent box is ticked for one send, and it clears again
//! after that send: the tick is per send, never a standing permission. Only the selection's audio
//! is uploaded, never the video.
//!
//! Automation ids: `motionai.key`, `motionai.scene`, `motionai.style`, `motionai.image`,
//! `motionai.link`, `motionai.useLink`, `motionai.clip`, `motionai.consent`, `motionai.send`,
//! `motionai.promptOnly`, `motionai.copy`, `motionai.prompt`, `motionai.reply`, `motionai.build`.

use egui::{Align, CornerRadius, Layout, RichText, Stroke, Ui, vec2};
use filmcraft_engine::secret_store::GEMINI_API_KEY;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::FilmcraftApp;
use crate::native_dialogs::FileDialog;
use crate::theme::Tokens;

/// The panel's own state: what the user picked and what came back, kept across frames and across
/// docked tabs.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MotionAiState {
    /// The style id the builder describes; empty until the engine's list is read.
    pub style: String,
    /// The scene in the user's own words, in any language.
    pub scene: String,
    /// A reference picture on disk, described before the send.
    pub image: String,
    /// The link that carries the look: a YouTube video, or a page the app reads.
    pub link: String,
    /// The tick that allows this one send; cleared after it.
    pub consent: bool,
    /// The exact clips whose audio produced the current reply, so Build cannot drift to a new selection.
    #[serde(skip)]
    pub source_clips: Vec<u64>,
    /// The prompt the builder produced.
    pub prompt: String,
    /// Gemini's reply, or one pasted in by hand.
    pub reply: String,
    /// The last thing the panel said.
    pub status: String,
    /// Whether that last thing was a failure.
    pub error: bool,
    /// The engine's style list: id, name, note.
    pub styles: Vec<(String, String, String)>,
}

/// The panel's inner margin.
const PAD: f32 = 12.0;
/// The height of a row's button, small enough for a column this narrow.
const BTN_H: f32 = 26.0;
/// Image files the reference picker offers.
const IMAGE_EXTS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "bmp"];

pub fn show(app: &mut FilmcraftApp, ui: &mut Ui, rect: egui::Rect) {
    let t = app.tokens;
    ui.painter().rect_filled(rect, t.radius, t.panel_bg);
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        egui::ScrollArea::vertical().id_salt("motion-ai-scroll").auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(PAD);
            crate::rtl::row_centered(ui, |ui| {
                ui.add_space(PAD);
                // The column sits on the panel's leading edge, which is the right one in Arabic.
                let dir = crate::rtl::pick(Layout::top_down(Align::Min), Layout::top_down(Align::Max));
                ui.with_layout(dir, |ui| {
                    ui.set_width((rect.width() - 2.0 * PAD).max(120.0));
                    body(app, ui);
                });
            });
            ui.add_space(PAD);
        });
    });
}

/// The selected clips, with the timeline span the scene will take.
fn selected_clip(app: &FilmcraftApp) -> Option<(String, f64, usize)> {
    let ids = &app.session.state.selection;
    let first = *ids.first()?;
    let q = app.session.active_sequence()?;
    let (_, item) = q.find_item(first)?;
    let (start, end) = ids.iter().filter_map(|id| q.find_item(*id).map(|(_, item)| (item.start, item.end()))).fold(
        None,
        |span: Option<(filmcraft_time::Tick, filmcraft_time::Tick)>, (a, b)| {
            Some(match span {
                Some((start, end)) => (start.min(a), end.max(b)),
                None => (a, b),
            })
        },
    )?;
    Some((item.name.clone(), (end - start).seconds(), ids.len()))
}

fn body(app: &mut FilmcraftApp, ui: &mut Ui) {
    let t = app.tokens;
    load_styles(app);
    title_row(app, ui, t);
    ui.add_space(4.0);
    ui.label(
        RichText::new(tl!(
            "The look comes from a style, a picture, or a link. The scene comes from the audio of the clip you select. Nothing is sent unless you tick the box."
        ))
        .size(10.5)
        .color(t.text_dim),
    );
    ui.add_space(8.0);

    ui.label(RichText::new(tl!("Scene")).size(11.0).color(t.text_dim));
    let scene = ui.add(
        egui::TextEdit::multiline(&mut app.ui.motion_ai.scene)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text(tl!("Describe the scene you want, in any language"))
            .text_color(t.text)
            .font(Tokens::ui(11.5)),
    );
    app.auto.add("motionai.scene", scene.rect, "Motion scene description");
    ui.add_space(8.0);

    look_rows(app, ui, t);
    ui.add_space(8.0);
    clip_row(app, ui, t);
    ui.add_space(8.0);
    warning_box(app, ui, t);
    let consent = ui.add(egui::Checkbox::new(
        &mut app.ui.motion_ai.consent,
        RichText::new(tl!("I understand the selected audio and optional reference picture go to Google")).size(10.5).color(t.text),
    ));
    app.auto.add("motionai.consent", consent.rect, "Consent to send this clip's audio");
    ui.add_space(6.0);
    action_buttons(app, ui, t);
    ui.add_space(6.0);
    ui.add(
        egui::Label::new(
            RichText::new(tl!("A long YouTube video costs more on your own key; a short clip or a single moment is better.")).size(9.5).color(t.text_dim),
        )
        .wrap(),
    );
    ui.add_space(10.0);
    prompt_section(app, ui, t);
    ui.add_space(10.0);
    reply_section(app, ui, t);
    ui.add_space(8.0);
    build_row(app, ui, t);
}

/// The panel's title and the API-key button, which only offers itself while there is no key.
fn title_row(app: &mut FilmcraftApp, ui: &mut Ui, t: Tokens) {
    let configured = app.session.secrets.is_configured(GEMINI_API_KEY);
    crate::rtl::row_centered(ui, |ui| {
        ui.label(RichText::new(tl!("Motion (AI)")).font(Tokens::semibold(14.0)).color(t.text));
        ui.with_layout(crate::rtl::pick(Layout::right_to_left(Align::Center), Layout::left_to_right(Align::Center)), |ui| {
            let label = if configured { tl!("API Key: Configured") } else { tl!("Set API Key…") };
            let resp = ui.add_enabled(
                !configured,
                egui::Button::new(RichText::new(label).size(10.0).color(t.text_dim))
                    .fill(t.field_bg)
                    .stroke(Stroke::new(1.0, t.separator))
                    .corner_radius(CornerRadius::same(4))
                    .min_size(vec2(0.0, 20.0)),
            );
            app.auto.add("motionai.key", resp.rect, "Gemini API Key");
            if !configured && resp.clicked() {
                let _ = crate::panels::settings::open(app, "mediaAnalysis");
            }
        });
    });
}

/// Reads the style list from the engine once, so the picker shows the names the builder knows.
fn load_styles(app: &mut FilmcraftApp) {
    if !app.ui.motion_ai.styles.is_empty() {
        return;
    }
    let Ok(v) = app.session.execute("motion.styles", json!({})) else { return };
    let Some(arr) = v["styles"].as_array() else { return };
    app.ui.motion_ai.styles = arr
        .iter()
        .filter_map(|s| Some((s["id"].as_str()?.to_string(), s["name"].as_str()?.to_string(), s["note"].as_str().unwrap_or("").to_string())))
        .collect();
    if app.ui.motion_ai.style.is_empty()
        && let Some((id, _, _)) = app.ui.motion_ai.styles.first()
    {
        app.ui.motion_ai.style = id.clone();
    }
}

/// The Look row: the style list, the reference picture, and the link, each optional and additive.
fn look_rows(app: &mut FilmcraftApp, ui: &mut Ui, t: Tokens) {
    crate::rtl::row_centered(ui, |ui| {
        ui.label(RichText::new(tl!("Look")).font(Tokens::semibold(11.5)).color(t.text));
        ui.label(RichText::new(tl!("pick one or more")).size(9.5).color(t.text_dim));
    });
    let styles = app.ui.motion_ai.styles.clone();
    let current = styles.iter().find(|(id, _, _)| *id == app.ui.motion_ai.style).map(|(_, name, _)| name.clone()).unwrap_or_else(|| tl!("Style").to_string());
    let combo = craft_ui::ComboBox::from_id_salt("motion-ai-style")
        .selected_text(RichText::new(tlf!("Style: {name}", name = current)).size(11.0))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for (id, name, note) in &styles {
                let resp = ui.selectable_value(&mut app.ui.motion_ai.style, id.clone(), RichText::new(name).size(11.0)).on_hover_text(note);
                app.auto.add(&format!("motionai.style.{id}"), resp.rect, name);
            }
        });
    // The style picker carries its own name for the accessibility tree: a combo box drawn without
    // one is announced as an unnamed control.
    combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), tl!("Motion style")));
    ui.add_space(4.0);
    crate::rtl::row_centered(ui, |ui| {
        let choose = ui.add(egui::Button::new(RichText::new(tl!("Choose image…")).size(10.5)).min_size(vec2(0.0, BTN_H)));
        app.auto.add("motionai.image", choose.rect, "Choose a reference image");
        if choose.clicked() {
            let _ = app.pick(FileDialog::open_file(tl!("Image"), &IMAGE_EXTS), |app, paths| {
                if let Some(path) = paths.into_iter().next() {
                    app.ui.motion_ai.image = path;
                }
                Ok(Value::Null)
            });
        }
        let image = if app.ui.motion_ai.image.is_empty() { tl!("No image").to_string() } else { file_name(&app.ui.motion_ai.image) };
        ui.label(RichText::new(image).size(10.0).color(t.text_dim));
    });
    ui.add_space(4.0);
    crate::rtl::row_centered(ui, |ui| {
        let link = ui.add(
            egui::TextEdit::singleline(&mut app.ui.motion_ai.link)
                .desired_width((ui.available_width() - 84.0).max(80.0))
                .hint_text(tl!("https://…"))
                .font(Tokens::ui(10.5)),
        );
        app.auto.add("motionai.link", link.rect, "Reference link");
        let use_link = ui.add(egui::Button::new(RichText::new(tl!("Use link")).size(10.5)).min_size(vec2(0.0, BTN_H)));
        app.auto.add("motionai.useLink", use_link.rect, "Use the link");
        if use_link.clicked() {
            let link = app.ui.motion_ai.link.trim().to_string();
            app.ui.motion_ai.error = !link.is_empty() && !link.starts_with("https://");
            app.ui.motion_ai.status = if link.is_empty() {
                tl!("Paste a link that starts with https://").to_string()
            } else if app.ui.motion_ai.error {
                tl!("The link must start with https://").to_string()
            } else if is_youtube(&link) {
                tl!("YouTube link. Gemini reads the video from the link; nothing is downloaded.").to_string()
            } else {
                tl!("The app reads this page first, and the text goes with the prompt.").to_string()
            };
        }
    });
    ui.label(
        RichText::new(tl!("YouTube links are read by Gemini itself. Other pages are read by the app first. If a link cannot be opened, nothing is sent."))
            .size(9.5)
            .color(t.text_dim),
    );
}

fn is_youtube(url: &str) -> bool {
    let host = url.trim_start_matches("https://").split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    matches!(host.as_str(), "youtu.be" | "youtube.com" | "www.youtube.com" | "m.youtube.com")
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
}

/// The clip whose audio is the scene's source, or a line saying how to pick one.
fn clip_row(app: &mut FilmcraftApp, ui: &mut Ui, t: Tokens) {
    let Some((name, secs, count)) = selected_clip(app) else {
        let resp = ui.add(
            egui::Label::new(RichText::new(tl!("Select a clip on the timeline; its audio is what the scene is built from.")).size(10.0).color(t.text_dim))
                .wrap(),
        );
        app.auto.add("motionai.clip", resp.rect, "No clip selected");
        return;
    };
    let selected = if count == 1 {
        tlf!("{name} · {secs} s selected", name = name, secs = format!("{secs:.1}"))
    } else {
        tlf!("{name} + {more} more · {secs} s total", name = name, more = count - 1, secs = format!("{secs:.1}"))
    };
    let resp = ui.add(egui::Label::new(RichText::new(selected).size(10.5).color(t.text)).wrap());
    app.auto.add("motionai.clip", resp.rect, "The selected clip");
}

/// What leaves the machine, in plain words, beside the box that allows it.
fn warning_box(app: &mut FilmcraftApp, ui: &mut Ui, t: Tokens) {
    let reference_note = if app.ui.motion_ai.image.is_empty() {
        String::new()
    } else {
        format!(" {}", tl!("The optional reference picture is also sent to Google (Gemini) so it can describe the image."))
    };
    let text = match selected_clip(app) {
        Some((_, secs, count)) => format!(
            "{}{}",
            tlf!(
                "Audio from {count} selected clip(s) ({secs} s total) goes to Google (Gemini) with your own key, together with the prompt text and the link. The video itself is never uploaded. On unpaid use Google may keep and review inputs.",
                count = count,
                secs = format!("{secs:.1}")
            ),
            reference_note
        ),
        None => format!(
            "{}{}",
            tl!(
                "Audio from the clip(s) you select goes to Google (Gemini) with your own key, together with the prompt text and the link. The video itself is never uploaded."
            ),
            reference_note
        ),
    };
    egui::Frame::new().fill(t.field_bg).stroke(Stroke::new(1.0, t.separator)).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::same(7)).show(
        ui,
        |ui| {
            ui.label(RichText::new(text).size(9.5).color(t.text_dim));
        },
    );
}

fn action_buttons(app: &mut FilmcraftApp, ui: &mut Ui, t: Tokens) {
    let can_send = app.ui.motion_ai.consent && selected_clip(app).is_some();
    crate::rtl::row_centered(ui, |ui| {
        let send = ui.add_enabled(
            can_send,
            egui::Button::new(RichText::new(tl!("Send this clip's audio")).size(10.5).color(if can_send { egui::Color32::WHITE } else { t.text_dim }))
                .fill(if can_send { t.accent } else { t.field_bg })
                .stroke(Stroke::new(1.0, if can_send { t.accent } else { t.separator }))
                .corner_radius(CornerRadius::same(4))
                .min_size(vec2(0.0, BTN_H)),
        );
        app.auto.add("motionai.send", send.rect, "Send this clip's audio");
        if send.clicked() {
            send_audio(app);
        }
        let prompt_only = ui.add(egui::Button::new(RichText::new(tl!("Build prompt only")).size(10.5)).min_size(vec2(0.0, BTN_H)));
        app.auto.add("motionai.promptOnly", prompt_only.rect, "Build the prompt without sending");
        if prompt_only.clicked() {
            build_prompt_only(app);
        }
    });
}

fn prompt_section(app: &mut FilmcraftApp, ui: &mut Ui, t: Tokens) {
    crate::rtl::row_centered(ui, |ui| {
        ui.label(RichText::new(tl!("Prompt")).size(10.5).color(t.text_dim));
        let copy = ui.add(egui::Button::new(RichText::new(tl!("Copy")).size(9.5)).min_size(vec2(0.0, 20.0)));
        app.auto.add("motionai.copy", copy.rect, "Copy the prompt");
        if copy.clicked() {
            ui.ctx().copy_text(app.ui.motion_ai.prompt.clone());
            app.ui.motion_ai.status = tl!("Prompt copied.").to_string();
            app.ui.motion_ai.error = false;
        }
    });
    let prompt = ui.add(
        egui::TextEdit::multiline(&mut app.ui.motion_ai.prompt)
            .desired_rows(4)
            .desired_width(f32::INFINITY)
            .hint_text(tl!("The prompt appears here."))
            .font(Tokens::mono(9.5))
            .text_color(t.text_dim),
    );
    app.auto.add("motionai.prompt", prompt.rect, "The prompt");
}

fn reply_section(app: &mut FilmcraftApp, ui: &mut Ui, t: Tokens) {
    ui.label(RichText::new(tl!("Gemini's reply")).size(10.5).color(t.text_dim));
    let reply = ui.add(
        egui::TextEdit::multiline(&mut app.ui.motion_ai.reply)
            .desired_rows(6)
            .desired_width(f32::INFINITY)
            .hint_text(tl!("Gemini's reply appears here; paste one here to build from it"))
            .font(Tokens::mono(9.5))
            .text_color(t.text),
    );
    app.auto.add("motionai.reply", reply.rect, "Gemini's reply");
}

fn build_row(app: &mut FilmcraftApp, ui: &mut Ui, t: Tokens) {
    let ready = !app.ui.motion_ai.reply.trim().is_empty();
    crate::rtl::row_centered(ui, |ui| {
        let build = ui.add_enabled(ready, egui::Button::new(RichText::new(tl!("Build sequence")).size(10.5)).min_size(vec2(0.0, BTN_H)));
        app.auto.add("motionai.build", build.rect, "Build the sequence");
        if build.clicked() {
            build_sequence(app);
        }
        if !app.ui.motion_ai.status.is_empty() {
            let color = if app.ui.motion_ai.error { t.danger } else { t.text_dim };
            ui.label(RichText::new(&app.ui.motion_ai.status).size(9.5).color(color));
        }
    });
}

/// The one send: the selection's audio, the prompt text and the link, and nothing else.
fn send_audio(app: &mut FilmcraftApp) {
    // Consume the one-send consent immediately, including when reference-image upload fails.
    app.ui.motion_ai.consent = false;
    let source_clips: Vec<u64> = app.session.state.selection.iter().map(|id| id.0).collect();
    app.ui.motion_ai.source_clips.clear();
    app.ui.motion_ai.reply.clear();
    let mut params = json!({"selectedClip": true, "confirmSend": true});
    let scene = app.ui.motion_ai.scene.trim().to_string();
    if !scene.is_empty() {
        params["description"] = json!(scene);
    }
    if !app.ui.motion_ai.style.is_empty() {
        params["style"] = json!(app.ui.motion_ai.style);
    }
    let link = app.ui.motion_ai.link.trim().to_string();
    if !link.is_empty() {
        params["link"] = json!(link);
    }
    // The reference picture is described first, so its description travels with the prompt instead
    // of the picture itself.
    if !app.ui.motion_ai.image.is_empty() {
        match app.session.execute("motion.describeReference", json!({"path": app.ui.motion_ai.image, "confirmSend": true})) {
            Ok(v) => params["reference"] = json!(v["description"].as_str().unwrap_or("")),
            Err(e) => {
                app.ui.motion_ai.error = true;
                app.ui.motion_ai.status = e.to_string();
                return;
            }
        }
    }
    match app.session.execute("motion.recipe", params) {
        Ok(v) => {
            app.ui.motion_ai.prompt = v["prompt"].as_str().unwrap_or("").to_string();
            app.ui.motion_ai.reply = v["reply"].as_str().unwrap_or("").to_string();
            app.ui.motion_ai.source_clips = source_clips;
            app.ui.motion_ai.error = false;
            app.ui.motion_ai.status = tl!("Gemini answered. Build the sequence when the recipe reads right.").to_string();
        }
        Err(e) => {
            app.ui.motion_ai.error = true;
            app.ui.motion_ai.status = e.to_string();
        }
    }
}

/// The prompt without sending anything: the text he can take to Gemini himself.
fn build_prompt_only(app: &mut FilmcraftApp) {
    let scene = app.ui.motion_ai.scene.trim().to_string();
    if scene.is_empty() {
        app.ui.motion_ai.error = true;
        app.ui.motion_ai.status = tl!("Describe the scene first.").to_string();
        return;
    }
    let mut params = json!({"description": scene});
    // The prompt has to describe the frame the scene will land in, not the builder's default:
    // a recipe authored portrait would be fitted into a landscape sequence and read wrong.
    if let Some(q) = app.session.active_sequence() {
        params["width"] = json!(q.settings.width);
        params["height"] = json!(q.settings.height);
        params["fps"] = json!(q.settings.frame_rate.as_f64());
    }
    if let Some((_, secs, _)) = selected_clip(app) {
        params["seconds"] = json!(secs);
    }
    if !app.ui.motion_ai.style.is_empty() {
        params["style"] = json!(app.ui.motion_ai.style);
    }
    let link = app.ui.motion_ai.link.trim().to_string();
    if !link.is_empty() {
        params["link"] = json!(link);
    }
    match app.session.execute("motion.prompt", params) {
        Ok(v) => {
            app.ui.motion_ai.prompt = v["prompt"].as_str().unwrap_or("").to_string();
            app.ui.motion_ai.error = false;
            app.ui.motion_ai.status = tl!("Prompt built. Copy it into Gemini, then paste the reply below.").to_string();
        }
        Err(e) => {
            app.ui.motion_ai.error = true;
            app.ui.motion_ai.status = e.to_string();
        }
    }
}

/// Builds the scene from the reply and lands it over the selection at its exact length.
fn build_sequence(app: &mut FilmcraftApp) {
    let reply = app.ui.motion_ai.reply.clone();
    let source_clips = app.ui.motion_ai.source_clips.clone();
    let has_selection = !source_clips.is_empty() || !app.session.state.selection.is_empty();
    let mut params = json!({"reply": reply});
    if !source_clips.is_empty() {
        params["clips"] = json!(source_clips);
    } else if has_selection {
        params["selectedClip"] = json!(true);
    }
    match app.session.execute("motion.fromRecipe", params) {
        Ok(v) => {
            // The engine answers in ticks; the line under the button is for a person, in seconds.
            let secs = v["seconds"].as_f64().or_else(|| v["duration"].as_f64().map(|t| t / filmcraft_time::TICKS_PER_SECOND as f64));
            app.ui.motion_ai.error = false;
            app.ui.motion_ai.status = match (has_selection, secs) {
                (true, Some(s)) => tlf!("Landed on the timeline over the selection · {secs} s", secs = format!("{s:.1}")),
                (true, None) => tl!("Landed on the timeline over the selection.").to_string(),
                (false, _) => tl!("Built on the timeline.").to_string(),
            };
        }
        Err(e) => {
            app.ui.motion_ai.error = true;
            app.ui.motion_ai.status = e.to_string();
        }
    }
}
