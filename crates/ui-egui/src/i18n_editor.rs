//! A panel's own language, and the Arabic for the strings it shows.
//!
//! Every panel can be drawn in a language of its own (`UiState::panel_language`), so one panel can
//! be Arabic while the rest of the window stays English. The strings a panel looks up while it
//! draws are recorded here, and this window lists them with a box for the user's Arabic. What he
//! types is layered over the shipped `i18n/ar.tsv` and saved beside `preferences.json` as
//! `i18n/ar.user.tsv`, in the same format as the shipped catalogs, so it can be exported now and
//! folded into the shipped one later.
//!
//! Automation ids: `i18n.dialog`, `i18n.find`, `i18n.save`, `i18n.copy`, `i18n.close`.

use std::path::{Path, PathBuf};

use egui::RichText;

use crate::FilmcraftApp;
use crate::dock::PanelKind;
use crate::i18n::{self, Language};

/// The language this editor writes.
pub const EDIT_LANGUAGE: Language = Language::Ar;

/// One string a panel looked up, and the context it looked it up from.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Row {
    pub context: String,
    pub source: String,
}

/// The editor window's state. Not saved with the project.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct EditorState {
    pub open: bool,
    /// The panel whose strings are being edited.
    pub panel: Option<PanelKind>,
    /// The strings that panel looked up on its last draw, sorted.
    pub rows: Vec<Row>,
    pub filter: String,
    /// Where the last save went, or what went wrong.
    pub status: String,
    /// The user's own text changed since the last save.
    #[serde(default)]
    pub dirty: bool,
    /// When that change was made, in seconds on the app's clock.
    #[serde(default)]
    pub last_edit: f64,
}

/// How long typing has to stop before the user's Arabic is written by itself.
const AUTOSAVE_SECONDS: f64 = 1.5;

impl EditorState {
    /// Whether this panel's draw should be recorded into the list.
    pub fn is_recording(&self, panel: PanelKind) -> bool {
        self.open && self.panel == Some(panel)
    }

    pub fn set_rows(&mut self, rows: Vec<(String, String)>) {
        self.rows = rows.into_iter().map(|(context, source)| Row { context, source }).collect();
    }
}

/// The file the user's own Arabic is saved in, beside `preferences.json`.
pub fn catalog_file(dir: &Path) -> PathBuf {
    dir.join("i18n").join(format!("{}.user.tsv", EDIT_LANGUAGE.code()))
}

/// Load the user's saved Arabic, if there is any, before the first frame.
pub fn load(prefs_path: Option<&Path>) {
    let Some(dir) = prefs_path.and_then(|p| p.parent()) else {
        return;
    };
    if let Ok(text) = std::fs::read_to_string(catalog_file(dir)) {
        i18n::load_user_catalog(EDIT_LANGUAGE, &text);
    }
}

/// Write the user's Arabic beside `preferences.json`, atomically, and return where it went.
pub fn save(app: &FilmcraftApp) -> Result<PathBuf, String> {
    let dir = app.session.prefs_path.as_ref().and_then(|p| p.parent()).ok_or("no data directory")?;
    let path = catalog_file(dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, i18n::user_catalog_tsv(EDIT_LANGUAGE)).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Open the panel's language window: the language for this panel alone, and the Arabic for its
/// strings behind it.
pub fn open(app: &mut FilmcraftApp, panel: PanelKind) {
    app.ui.i18n_editor.open = true;
    app.ui.i18n_editor.panel = Some(panel);
    app.ui.i18n_editor.rows.clear();
    app.ui.i18n_editor.status.clear();
}

/// Draw the editor while it is open.
pub fn show(app: &mut FilmcraftApp, ctx: &egui::Context) {
    if !app.ui.i18n_editor.open {
        return;
    }
    let mut st = std::mem::take(&mut app.ui.i18n_editor);
    let rows = std::mem::take(&mut st.rows);
    let panel_title = st.panel.map(|p| p.title().to_string()).unwrap_or_default();
    let panel_id = st.panel.map(|p| p.id()).unwrap_or_default();
    let (mut close, mut save_now, mut copy, mut edited) = (false, false, false, false);

    egui::Window::new(tl!("Arabic for this panel"))
        .id(egui::Id::unique("i18n-editor"))
        .collapsible(false)
        .resizable(true)
        .default_width(600.0)
        .default_height(540.0)
        .show(ctx, |ui| {
            let dialog = ui.max_rect();
            app.auto.add("i18n.dialog", dialog, tl!("Arabic for this panel"));
            crate::rtl::row_centered(ui, |ui| {
                ui.label(RichText::new(panel_title.clone()).strong());
                ui.label(RichText::new(format!("({})", tl!("this panel only"))).small().color(egui::Color32::GRAY));
            });
            let interface = app.ui.language;
            let mut chosen = app.ui.panel_language.get(&panel_id).copied();
            crate::rtl::row_centered(ui, |ui| {
                ui.label(tl!("Language:"));
                if ui.selectable_label(chosen.is_none(), format!("{} ({})", interface.name(), tl!("follows the window"))).clicked() {
                    chosen = None;
                }
                if ui.selectable_label(chosen == Some(Language::Ar), Language::Ar.name()).clicked() {
                    chosen = Some(Language::Ar);
                }
                if ui.selectable_label(chosen == Some(Language::En), Language::En.name()).clicked() {
                    chosen = Some(Language::En);
                }
            });
            if chosen != app.ui.panel_language.get(&panel_id).copied()
                && let Some(p) = st.panel
            {
                app.ui.set_panel_language(p, chosen);
            }
            ui.separator();
            ui.label(RichText::new(tl!("Type the Arabic for each string. Leave a box empty to keep the shipped text.")).small().color(egui::Color32::GRAY));
            crate::rtl::row_centered(ui, |ui| {
                ui.label(tl!("Find"));
                let r = ui.add(egui::TextEdit::singleline(&mut st.filter).desired_width(200.0));
                app.auto.add_response("i18n.find", &r, tl!("Find"));
                let r = ui.button(tl!("Save"));
                app.auto.add_response("i18n.save", &r, tl!("Save"));
                save_now = r.clicked();
                let r = ui.button(tl!("Copy the file path"));
                app.auto.add_response("i18n.copy", &r, tl!("Copy the file path"));
                copy = r.clicked();
                if ui.button(tl!("Close")).clicked() {
                    close = true;
                }
            });
            ui.separator();
            let filter = st.filter.trim().to_lowercase();
            egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                if rows.is_empty() {
                    ui.label(RichText::new(tl!("Draw the panel once with this window open and its strings appear here.")).color(egui::Color32::GRAY));
                }
                let mut shown = 0usize;
                for row in &rows {
                    if !filter.is_empty() && !row.source.to_lowercase().contains(&filter) && !row.context.to_lowercase().contains(&filter) {
                        continue;
                    }
                    shown += 1;
                    let context = if row.context.is_empty() { None } else { Some(row.context.as_str()) };
                    let mut text = i18n::user_entry(EDIT_LANGUAGE, context, &row.source).unwrap_or_default().to_string();
                    crate::rtl::row_centered(ui, |ui| {
                        ui.allocate_ui_with_layout(egui::vec2(250.0, 34.0), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                            ui.label(RichText::new(&row.source).small());
                            if !row.context.is_empty() {
                                ui.label(RichText::new(&row.context).small().color(egui::Color32::GRAY));
                            }
                        });
                        let hint = i18n::shipped(EDIT_LANGUAGE, context, &row.source).unwrap_or(&row.source).to_string();
                        let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(300.0).hint_text(hint));
                        if r.changed() {
                            i18n::set_user_entry(EDIT_LANGUAGE, context, &row.source, &text);
                            edited = true;
                        }
                    });
                    ui.separator();
                }
                if !rows.is_empty() && shown == 0 {
                    ui.label(RichText::new(tl!("Nothing matches.")).color(egui::Color32::GRAY));
                }
            });
            ui.separator();
            crate::rtl::row_centered(ui, |ui| {
                ui.label(RichText::new(format!("{}: {}", tl!("Translated"), i18n::user_entry_count(EDIT_LANGUAGE))).small());
                if !st.status.is_empty() {
                    ui.label(RichText::new(&st.status).small().color(egui::Color32::GRAY));
                }
            });
        });

    if edited {
        st.dirty = true;
        st.last_edit = app.now();
    }
    // He should not have to save: write the Arabic once typing stops, and on the way out.
    let auto = !save_now && !copy && st.dirty && (close || app.now() - st.last_edit >= AUTOSAVE_SECONDS);
    if save_now || copy || auto {
        match save(app) {
            Ok(path) => {
                let head = if auto { tl!("Saved automatically to") } else { tl!("Saved to") };
                st.status = format!("{} {}", head, path.display());
                if copy {
                    ctx.copy_text(path.display().to_string());
                }
                st.dirty = false;
            }
            Err(e) => st.status = format!("{}: {e}", tl!("Could not save")),
        }
    }
    if st.dirty {
        // Come back once the debounce has passed, so the save happens without more typing.
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
    if close {
        st.open = false;
        st.rows.clear();
    }
    st.rows = rows;
    app.ui.i18n_editor = st;
}
