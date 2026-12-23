//! "Separate the subject from the background": the dialog for `matte.preview` and
//! `matte.splitSubject`.
//!
//! The model runs on this computer and nothing is uploaded. The preview computes the mask and
//! reports how much of the frame it takes and how long it took; the two clips land on the timeline
//! only when the user presses the apply button for that photo, so a preview never changes anything.
//!
//! Automation ids: `matte.dialog`, `matte.choose`, `matte.download`, `matte.preview`, `matte.apply`,
//! `matte.close`.

use egui::Color32;
use serde_json::json;

use crate::FilmcraftApp;
use crate::native_dialogs::FileDialog;

/// Transient state of the dialog (not saved with the project).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MatteState {
    pub open: bool,
    /// The chosen photo. Choosing it runs nothing.
    pub path: String,
    /// Fraction of the frame the last preview found, 0..=1.
    pub coverage: f64,
    /// How long the last preview took, in milliseconds.
    pub ms: u64,
    /// A preview succeeded, so the apply button is offered.
    pub previewed: bool,
    /// The preview failed only because the weights are not on disk yet.
    pub needs_download: bool,
    pub status: String,
    pub error: bool,
}

impl MatteState {
    fn clear_result(&mut self) {
        self.coverage = 0.0;
        self.ms = 0;
        self.previewed = false;
        self.needs_download = false;
        self.status.clear();
        self.error = false;
    }
}

/// Open the dialog, optionally for a photo the caller already has.
pub fn open(app: &mut FilmcraftApp, path: Option<String>) {
    let s = &mut app.ui.matte;
    s.open = true;
    if let Some(p) = path {
        if s.path != p {
            s.clear_result();
        }
        s.path = p;
    }
}

fn missing_model(message: &str) -> bool {
    message.contains("is not downloaded yet")
}

/// Draw the dialog while it is open.
pub(crate) fn show(app: &mut FilmcraftApp, ctx: &egui::Context) {
    if !app.ui.matte.open {
        return;
    }
    let mut st = std::mem::take(&mut app.ui.matte);
    let (mut choose, mut download, mut preview, mut apply, mut close) = (false, false, false, false, false);
    egui::Window::new(tl!("Separate the subject from the background"))
        .id(egui::Id::unique("matte-dialog"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_max_width(420.0);
            app.auto.add("matte.dialog", ui.max_rect(), tl!("Separate the subject from the background"));
            ui.label(tl!("The model runs on this computer: nothing is uploaded, and nothing is added to the timeline until you press apply."));
            ui.add_space(6.0);
            crate::rtl::row_centered(ui, |ui| {
                let r = ui.button(tl!("Choose photo…"));
                app.auto.add_response("matte.choose", &r, tl!("Choose photo…"));
                choose = r.clicked();
                let name = std::path::Path::new(&st.path).file_name().map_or_else(|| tl!("No photo chosen").to_string(), |n| n.to_string_lossy().into_owned());
                ui.label(name);
            });
            ui.add_space(6.0);
            if st.needs_download {
                ui.label(tl!("The model is downloaded once, on first use, and checked against its hash."));
                let r = ui.button(tl!("Download the model (4.6 MB)"));
                app.auto.add_response("matte.download", &r, tl!("Download the model (4.6 MB)"));
                download = r.clicked();
            } else {
                let r = ui.add_enabled(!st.path.is_empty(), egui::Button::new(tl!("Preview the separation")));
                app.auto.add_response("matte.preview", &r, tl!("Preview the separation"));
                preview = r.clicked() && !st.path.is_empty();
            }
            if st.previewed {
                ui.add_space(6.0);
                ui.label(tlf!(
                    "The subject takes {p}% of the picture, and the mask took {ms} ms. Nothing is on the timeline yet.",
                    p = (st.coverage * 100.0).round(),
                    ms = st.ms
                ));
                let r = ui.button(tl!("Put the two layers on the timeline"));
                app.auto.add_response("matte.apply", &r, tl!("Put the two layers on the timeline"));
                apply = r.clicked();
            }
            if !st.status.is_empty() {
                let color = if st.error { Color32::from_rgb(0xe0, 0x60, 0x60) } else { Color32::GRAY };
                ui.label(egui::RichText::new(&st.status).color(color));
            }
            ui.add_space(6.0);
            let r = ui.button(tl!("Close"));
            app.auto.add_response("matte.close", &r, tl!("Close"));
            close = r.clicked();
        });

    if choose {
        // choosing only records the path: nothing runs, and the preview is asked for again
        app.pick_ui(FileDialog::open_file(tl!("Photo"), &["png", "jpg", "jpeg", "webp"]), |app, paths| {
            if let Some(p) = paths.into_iter().next() {
                let s = &mut app.ui.matte;
                s.path = p;
                s.clear_result();
            }
        });
    }
    if download {
        match app.session.execute("matte.download", json!({})) {
            Ok(_) => {
                st.needs_download = false;
                st.status = tl!("The model is ready.").to_string();
                st.error = false;
            }
            Err(e) => {
                st.status = e.to_string();
                st.error = true;
            }
        }
    }
    if preview || (download && !st.path.is_empty()) {
        st.clear_result();
        match app.session.execute("matte.preview", json!({"path": st.path})) {
            Ok(v) => {
                st.coverage = v["coverage"].as_f64().unwrap_or(0.0);
                st.ms = v["ms"].as_u64().unwrap_or(0);
                st.previewed = true;
                st.status.clear();
                st.error = false;
            }
            Err(e) => {
                let message = e.to_string();
                st.needs_download = missing_model(&message);
                st.status = message;
                st.error = true;
            }
        }
    }
    if apply && st.previewed {
        match app.session.execute("matte.splitSubject", json!({"path": st.path})) {
            Ok(_) => {
                st.status = tl!("The photo and the subject layer are on the timeline, the subject above the photo.").to_string();
                st.error = false;
                st.previewed = false;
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
    app.ui.matte = st;
}
