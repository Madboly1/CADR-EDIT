//! "Image to editable shapes (AI)": the dialog for `gemini.imageToSvg` and `graphics.addSvgLayers`.
//!
//! Privacy rules (see the engine module): choosing or dropping an image never sends anything. The
//! image goes to Google only when the user ticks the understanding box and presses the send
//! button for that image. The result is a preview first; adding layers is a separate button.
//!
//! Automation ids: `imagesvg.dialog`, `imagesvg.choose`, `imagesvg.instruction`,
//! `imagesvg.understand`, `imagesvg.send`, `imagesvg.preview`, `imagesvg.add`, `imagesvg.discard`,
//! `imagesvg.close`.

use egui::{Color32, Pos2, Stroke, Vec2, vec2};
use filmcraft_engine::secret_store::GEMINI_API_KEY;
use filmcraft_text::svg::{Seg, SvgDoc};
use serde_json::json;

use crate::FilmcraftApp;
use crate::native_dialogs::FileDialog;

/// Transient state of the dialog (not saved with the project).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImageSvgState {
    pub open: bool,
    /// The chosen image file. Choosing it sends nothing.
    pub path: String,
    pub instruction: String,
    /// "I understand this image goes to Google" for the chosen image.
    pub understood: bool,
    /// The graphic clip the Layers section opened this from (layers go there, else a new clip).
    pub target_clip: Option<u64>,
    /// The previewed SVG text from the last send.
    pub preview_svg: Option<String>,
    pub shapes: usize,
    pub skipped: usize,
    pub status: String,
    pub error: bool,
}

impl ImageSvgState {
    fn clear_result(&mut self) {
        self.preview_svg = None;
        self.shapes = 0;
        self.skipped = 0;
        self.status.clear();
        self.error = false;
    }
}

/// Open the dialog (from the Layers section of a graphic clip, or a new one).
pub fn open(app: &mut FilmcraftApp, target_clip: Option<u64>) {
    let s = &mut app.ui.image_svg;
    s.open = true;
    s.target_clip = target_clip;
}

pub(crate) fn flatten(doc: &SvgDoc) -> Vec<(Vec<[f32; 2]>, Color32)> {
    let mut out = Vec::new();
    for sh in &doc.shapes {
        let c = sh.fill.or(sh.stroke).map_or(Color32::GRAY, |c| Color32::from_rgb(c[0], c[1], c[2]));
        let mut pts: Vec<[f32; 2]> = Vec::new();
        let mut cur = [0.0f32, 0.0f32];
        for s in &sh.segs {
            match *s {
                Seg::Move(x, y) | Seg::Line(x, y) => {
                    cur = [x, y];
                    pts.push(cur);
                }
                Seg::Cubic(a, b, c2, d, x, y) => {
                    for i in 1..=8 {
                        let t = i as f32 / 8.0;
                        let u = 1.0 - t;
                        let px = u * u * u * cur[0] + 3.0 * u * u * t * a + 3.0 * u * t * t * c2 + t * t * t * x;
                        let py = u * u * u * cur[1] + 3.0 * u * u * t * b + 3.0 * u * t * t * d + t * t * t * y;
                        pts.push([px, py]);
                    }
                    cur = [x, y];
                }
                Seg::Close => {}
            }
        }
        out.push((pts, c));
    }
    out
}

/// Draw the previewed shapes (outlines in their fill colour) into a square area.
pub(crate) fn draw_preview(ui: &mut egui::Ui, svg: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(260.0, 160.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 4.0, Color32::from_gray(24));
    if let Ok(doc) = filmcraft_text::svg::parse(svg)
        && doc.width > 0.0
        && doc.height > 0.0
    {
        let scale = ((rect.width() - 8.0) / doc.width).min((rect.height() - 8.0) / doc.height);
        let origin = rect.center() - Vec2::new(doc.width, doc.height) * scale / 2.0;
        for (pts, color) in flatten(&doc) {
            let line: Vec<Pos2> = pts.iter().map(|p| origin + Vec2::new(p[0], p[1]) * scale).collect();
            ui.painter().add(egui::Shape::line(line, Stroke::new(1.5, color)));
        }
    }
    resp
}

/// Draw the dialog while it is open.
pub(crate) fn show(app: &mut FilmcraftApp, ctx: &egui::Context) {
    if !app.ui.image_svg.open {
        return;
    }
    let mut st = std::mem::take(&mut app.ui.image_svg);
    let configured = app.session.secrets.is_configured(GEMINI_API_KEY);
    let (mut choose, mut send, mut add, mut discard, mut close) = (false, false, false, false, false);
    let title = tl!("Image to editable shapes (AI)");
    egui::Window::new(title).id(egui::Id::unique("image-svg-dialog")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_max_width(420.0);
        ui.label(
            egui::RichText::new(tl!("The image you choose is sent to Google (Gemini) with your own key. On unpaid use Google may keep and review inputs. Do not use private or client material."))
                .color(Color32::from_rgb(0xe0, 0xa0, 0x30)),
        );
        ui.add_space(6.0);
        crate::rtl::row_centered(ui, |ui| {
            let r = ui.button(tl!("Choose image…"));
            app.auto.add_response("imagesvg.choose", &r, tl!("Choose image…"));
            choose = r.clicked();
            let name = std::path::Path::new(&st.path).file_name().map_or_else(|| tl!("No image chosen").to_string(), |n| n.to_string_lossy().into_owned());
            ui.label(name);
        });
        let r = ui.add(egui::TextEdit::singleline(&mut st.instruction).hint_text(tl!("Optional note, e.g. flat icon style")));
        app.auto.add_response("imagesvg.instruction", &r, tl!("Optional note"));
        let r = ui.checkbox(&mut st.understood, tl!("I understand this image goes to Google"));
        app.auto.add_response("imagesvg.understand", &r, tl!("I understand this image goes to Google"));
        if !configured {
            ui.label(tl!("Add your Gemini key first: Settings ▸ Media Analysis & Transcription."));
        }
        let can_send = configured && st.understood && !st.path.is_empty();
        let r = ui.add_enabled(can_send, egui::Button::new(tl!("Send this image to Google")));
        app.auto.add_response("imagesvg.send", &r, tl!("Send this image to Google"));
        send = r.clicked() && can_send;
        if let Some(svg) = st.preview_svg.clone() {
            ui.add_space(6.0);
            let r = draw_preview(ui, &svg);
            app.auto.add_response("imagesvg.preview", &r, tl!("Preview"));
            ui.label(tlf!("{n} shapes ready, {k} skipped. Preview only, nothing is added yet.", n = st.shapes, k = st.skipped));
            crate::rtl::row_centered(ui, |ui| {
                let r = ui.button(tl!("Add as editable layers"));
                app.auto.add_response("imagesvg.add", &r, tl!("Add as editable layers"));
                add = r.clicked();
                let r = ui.button(tl!("Discard"));
                app.auto.add_response("imagesvg.discard", &r, tl!("Discard"));
                discard = r.clicked();
            });
        }
        if !st.status.is_empty() {
            let color = if st.error { Color32::from_rgb(0xe0, 0x60, 0x60) } else { Color32::GRAY };
            ui.label(egui::RichText::new(&st.status).color(color));
        }
        let r = ui.button(tl!("Close"));
        app.auto.add_response("imagesvg.close", &r, tl!("Close"));
        close = r.clicked();
    });

    if choose {
        // choosing only records the path: nothing is sent, and consent is asked again per image
        app.pick_ui(FileDialog::open_file(tl!("Image"), &["png", "jpg", "jpeg", "webp"]), |app, paths| {
            if let Some(p) = paths.into_iter().next() {
                let s = &mut app.ui.image_svg;
                s.path = p;
                s.understood = false;
                s.clear_result();
            }
        });
    }
    if send {
        st.clear_result();
        let mut p = json!({"path": st.path, "confirmSend": true});
        if !st.instruction.trim().is_empty() {
            p["instruction"] = json!(st.instruction.trim());
        }
        match app.session.execute("gemini.imageToSvg", p) {
            Ok(v) => {
                st.preview_svg = v["svg"].as_str().map(str::to_string);
                st.shapes = v["shapes"].as_u64().unwrap_or(0) as usize;
                st.skipped = v["skipped"].as_u64().unwrap_or(0) as usize;
            }
            Err(e) => {
                st.status = e.to_string();
                st.error = true;
            }
        }
        // consent was for this one send
        st.understood = false;
    }
    if add && let Some(svg) = st.preview_svg.clone() {
        let mut p = json!({"svg": svg});
        if let Some(c) = st.target_clip {
            p["clip"] = json!(c);
        }
        match app.session.execute("graphics.addSvgLayers", p) {
            Ok(v) => {
                st.status = tlf!("Added {n} editable layers.", n = v["layers"].as_u64().unwrap_or(0)).to_string();
                st.error = false;
                st.preview_svg = None;
            }
            Err(e) => {
                st.status = e.to_string();
                st.error = true;
            }
        }
    }
    if discard {
        st.clear_result();
    }
    if close {
        st.open = false;
    }
    app.ui.image_svg = st;
}
