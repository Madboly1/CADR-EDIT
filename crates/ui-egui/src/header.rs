//! The header bar (Premiere 26 layout, 38 pt): Home and Import / Edit / Export on the left, the
//! document title centred, the workspace name and quick actions on the right. On macOS the menus
//! live in the native menu bar (set up by the app); elsewhere a compact in-window menu bar follows
//! the mode tabs.

use egui::{Color32, Rect, Sense, Stroke, pos2, vec2};

use crate::FilmcraftApp;
use crate::icons::{self, Icon};
use crate::state::Mode;
use crate::theme::Tokens;

/// Height of the header bar. With `integrated_titlebar` it sits in the macOS title-bar strip.
pub const HEIGHT: f32 = 38.0;

fn pick_direction<T>(rtl: bool, ltr: T, right_to_left: T) -> T {
    if rtl { right_to_left } else { ltr }
}

/// Draws the header bar in `rect` and handles its clicks: Home, the mode tabs, the workspace name
/// and its menu (the workspaces, then Reset to Saved Layout, Save Changes to this Workspace, Save as
/// New Workspace… and Edit Workspaces…), and the quick actions.
pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    let t = app.tokens;
    let p = ui.painter().clone();
    // Freeze the direction for this whole draw. A menu click can change the language while the
    // header is still being laid out; reading the thread-local direction again halfway through
    // would mirror the right-hand controls differently from the menu titles in the same frame.
    let rtl = crate::rtl::panel_is_rtl();
    let mr = |r: Rect| {
        if rtl { Rect::from_min_max(pos2(rect.min.x + rect.max.x - r.max.x, r.min.y), pos2(rect.min.x + rect.max.x - r.min.x, r.max.y)) } else { r }
    };
    p.rect_filled(rect, 0.0, t.header_bg);
    p.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, Color32::BLACK));
    let drag = ui.interact(rect, egui::Id::unique("header-drag"), Sense::click_and_drag());
    if drag.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if drag.double_clicked() {
        let max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
    }
    let mut x = rect.min.x + if app.integrated_titlebar { 104.0 } else { 14.0 };
    // Home. The cursor stays in flow coordinates (measured from the window's left edge) and every
    // rect is mirrored once when it is placed, so in RTL the items after it keep marching left from
    // the right edge instead of running off the window.
    let home_flow = Rect::from_center_size(pos2(x + 10.0, rect.center().y), vec2(26.0, 26.0));
    let home = mr(home_flow);
    let hresp = ui.interact(home, egui::Id::unique("hdr-home"), Sense::click()).on_hover_text(tl!("Home"));
    app.auto.add("header.home", home, "Home");
    if hresp.hovered() {
        p.rect_filled(home, 4.0, t.hover);
    }
    icons::paint(&p, home.shrink(5.0), Icon::Home, if hresp.hovered() { t.text } else { t.text_dim });
    if hresp.clicked() {
        app.ui.mode = Mode::Import;
    }
    x = home_flow.max.x + 16.0;
    // Mode tabs (14 pt; active = primary text with a 2 pt underline under the label)
    for (m, label, shown) in [(Mode::Import, "Import", tl!("Import")), (Mode::Edit, "Edit", tl!("Edit")), (Mode::Export, "Export", tl!("Export"))] {
        let active = app.ui.mode == m;
        let galley = p.layout_no_wrap(shown.to_string(), Tokens::ui(14.0), if active { t.tab_text_active } else { t.tab_text });
        let r = mr(Rect::from_min_size(pos2(x - 6.0, rect.min.y + 6.0), vec2(galley.size().x + 12.0, rect.height() - 12.0)));
        let resp = ui.interact(r, egui::Id::unique(("mode", label)), Sense::click());
        app.auto.add(&format!("header.mode.{}", label.to_ascii_lowercase()), r, label);
        let col = if active || resp.hovered() { t.tab_text_active } else { t.tab_text };
        let gw = galley.size().x;
        let gr = mr(Rect::from_min_size(pos2(x, rect.center().y - galley.size().y / 2.0), galley.size()));
        p.galley_with_override_text_color(gr.min, galley, col);
        if active {
            let ur = mr(Rect::from_min_size(pos2(x, rect.min.y + 29.0), vec2(gw, 0.0)));
            p.line_segment([ur.min, pos2(ur.min.x + gw, ur.min.y)], Stroke::new(2.0, t.tab_text_active));
        }
        if resp.clicked() {
            app.ui.mode = m;
        }
        x += gw + 24.0;
    }
    let mut left_end = x;
    // In-window menus when there is no native menu bar.
    if app.ui.show_menu_bar {
        // The bar stops short of the centred title and of the right-hand cluster (five 38 pt buttons
        // plus the workspace name), so at the 900px floor the menus can never run under them.
        let menu_right = (rect.max.x - 14.0 - 5.0 * 38.0 - 132.0).max(x + 60.0);
        let menu_rect = mr(Rect::from_min_max(pos2(x + 6.0, rect.min.y + 7.0), pos2(menu_right, rect.max.y - 7.0)));
        let layout = pick_direction(rtl, egui::Layout::left_to_right(egui::Align::Center), egui::Layout::right_to_left(egui::Align::Center));
        let mut mu = ui.new_child(egui::UiBuilder::new().max_rect(menu_rect).layout(layout));
        mu.style_mut().visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        mu.style_mut().visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        mu.style_mut().visuals.override_text_color = Some(t.text_dim);
        crate::menus::menu_bar(app, &mut mu);
        left_end = pick_direction(rtl, mu.min_rect().max.x, mu.min_rect().min.x);
    }
    // Document title, centred
    let title = if app.session.is_dirty() { tlf!("{name} - Edited", name = app.session.project.name) } else { app.session.project.name.clone() };
    // Right cluster: icons at ~38 pt pitch, then workspace name in caps.
    let mut rx = rect.max.x - 14.0;
    let mut btn = |ui: &mut egui::Ui, icon: Icon, id: &str, tip: &str, app: &mut FilmcraftApp| -> egui::Response {
        let r = mr(Rect::from_center_size(pos2(rx - 14.0, rect.center().y), vec2(28.0, 28.0)));
        rx -= 38.0;
        let resp = ui.interact(r, egui::Id::unique(("hdr", id)), Sense::click()).on_hover_text(tip);
        app.auto.add(&format!("header.{id}"), r, tip);
        if resp.hovered() {
            ui.painter().rect_filled(r, 4.0, t.hover);
        }
        icons::paint(ui.painter(), r.shrink(6.0), icon, if resp.hovered() { t.text } else { t.text_dim });
        resp
    };
    if btn(ui, Icon::Fullscreen, "fullscreen", tl!("Full screen"), app).clicked() {
        let fs = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
    }
    if btn(ui, Icon::Speaker, "volume", tl!("Volume"), app).clicked() {
        app.ui.status = tl!("Master volume: use the Audio Track Mixer").into();
    }
    if btn(ui, Icon::Search, "search", tl!("Search"), app).clicked() {
        app.show_panel(crate::dock::PanelKind::Effects);
    }
    if btn(ui, Icon::Bell, "notifications", tl!("Progress"), app).clicked() {
        app.ui.mode = Mode::Export;
    }
    // Quick Export: a popup with File Name & Location, a preset list and Export (Premiere 26)
    let qx = rect.max.x - 14.0 - 4.0 * 38.0; // the fifth button from the right
    if btn(ui, Icon::Export, "quickExport", tl!("Quick Export"), app).clicked() {
        app.ui.export.quick_open = !app.ui.export.quick_open;
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("quick-export-toggled"), true));
    }
    crate::panels::export_mode::quick_export(app, ui.ctx(), pos2(pick_direction(rtl, qx - 340.0, qx), rect.max.y + 4.0));
    // Appearance Mode: click for the next one (Auto, Light, Dark); the icon shows the current one.
    let (icon, mode) = match app.session.prefs.appearance.appearance_mode.as_str() {
        "auto" => (Icon::Monitor, tl!("Sync with system")),
        "light" => (Icon::Sun, tl!("Light")),
        _ => (Icon::Moon, tl!("Dark")),
    };
    let tip = format!("{}: {mode}", tl!("Appearance Mode"));
    let appearance = btn(ui, icon, "appearance", &tip, app);
    appearance.context_menu(|ui| crate::panels::settings::appearance_context_menu(app, ui));
    if appearance.clicked() {
        crate::panels::settings::cycle_appearance(app, ui.ctx());
    }
    let ws_resp = btn(ui, Icon::Workspaces, "workspaces", tl!("Workspaces"), app);
    // workspace name (caps)
    let ws = crate::i18n::to_uppercase(crate::i18n::t(&app.ui.workspace));
    let wg = p.layout_no_wrap(ws.clone(), Tokens::ui(11.0), t.text_dim);
    let wr = mr(Rect::from_min_size(pos2(rx - wg.size().x + 10.0, rect.center().y - 10.0), vec2(wg.size().x + 8.0, 20.0)));
    let wresp = ui.interact(wr, egui::Id::unique("hdr-ws-name"), Sense::click());
    app.auto.add("header.workspaceName", wr, &ws);
    p.galley_with_override_text_color(pos2(wr.min.x + 4.0, wr.center().y - wg.size().y / 2.0), wg, if wresp.hovered() { t.text } else { t.text_dim });
    // Subtle update badge when a newer CADR Studio release is available on GitHub.
    let mut right_edge = wr.min.x;
    if let Some(ver) = crate::updates_ui::available_version(app).map(str::to_string) {
        let label = format!("Update v{ver}");
        let ug = p.layout_no_wrap(label.clone(), Tokens::semibold(11.0), Color32::WHITE);
        let bw = ug.size().x + 16.0;
        let ur = mr(Rect::from_min_size(pos2(right_edge - bw - 10.0, rect.center().y - 10.0), vec2(bw, 20.0)));
        let uresp = ui
            .interact(ur, egui::Id::unique("hdr-update-badge"), Sense::click())
            .on_hover_text("A newer CADR Studio release is available — click to review and install");
        app.auto.add("header.updateAvailable", ur, &label);
        let fill = if uresp.hovered() { t.accent.gamma_multiply(0.88) } else { t.accent };
        p.rect_filled(ur, 10.0, fill);
        p.galley(pos2(ur.center().x - ug.size().x * 0.5, ur.center().y - ug.size().y * 0.5), ug, Color32::WHITE);
        if uresp.clicked() {
            crate::updates_ui::open_dialog(app);
        }
        right_edge = pick_direction(rtl, ur.min.x, ur.max.x);
    }
    // Document title uses the available space between the menus and workspace name / update badge.
    let (left, right) = pick_direction(rtl, (left_end + 12.0, right_edge - 12.0), (right_edge + 12.0, left_end - 12.0));
    if right > left + 40.0 {
        let mut job = egui::text::LayoutJob::simple_singleline(title, Tokens::ui(14.0), t.tab_text_active);
        job.wrap.max_width = right - left;
        job.wrap.max_rows = 1;
        let galley = p.layout_job(job);
        let half = galley.size().x / 2.0;
        let center = if rect.center().x - half >= left && rect.center().x + half <= right { rect.center().x } else { (left + right) / 2.0 };
        p.with_clip_rect(Rect::from_min_max(pos2(left, rect.min.y), pos2(right, rect.max.y))).galley(
            pos2(center - half, rect.center().y - galley.size().y / 2.0),
            galley,
            t.tab_text_active,
        );
    }
    let popup_id = egui::Id::unique("workspaces-popup");
    if ws_resp.clicked() || wresp.clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(popup_id, true));
    }
    let open = ui.ctx().data(|d| d.get_temp::<bool>(popup_id).unwrap_or(false));
    if open {
        let anchor = pos2(wr.min.x, rect.max.y + 4.0);
        let area = egui::Area::new(popup_id.with("area")).order(egui::Order::Foreground).fixed_pos(anchor).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    ui.set_min_width(220.0);
                    for w in crate::dock::names(&app.workspaces) {
                        let sel = app.ui.workspace == w;
                        if ui.selectable_label(sel, crate::i18n::t(&w)).clicked() {
                            app.set_workspace(&w);
                            ui.ctx().data_mut(|d| d.insert_temp(popup_id, false));
                        }
                    }
                    ui.separator();
                    // the actions of Window ▸ Workspaces, as in Premiere's workspace menu
                    let actions = [
                        ("reset", tl!("Reset to Saved Layout")),
                        ("saveChanges", tl!("Save Changes to this Workspace")),
                        ("saveAs", tl!("Save as New Workspace…")),
                        ("edit", tl!("Edit Workspaces…")),
                    ];
                    for (action, label) in actions {
                        let resp = ui.button(label);
                        app.auto.add(&format!("header.workspaces.{action}"), resp.rect, label);
                        if resp.clicked() {
                            ui.ctx().data_mut(|d| d.insert_temp(popup_id, false));
                            let ctx = ui.ctx().clone();
                            if let Err(e) = crate::menus::invoke(app, &ctx, &format!("window.workspace.{action}"), serde_json::json!({})) {
                                app.ui.status = e;
                            }
                        }
                    }
                });
            });
        });
        if area.response.clicked_elsewhere() && !(ws_resp.clicked() || wresp.clicked()) {
            ui.ctx().data_mut(|d| d.insert_temp(popup_id, false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HEIGHT, show};

    #[test]
    fn workspace_name_uppercasing_is_turkish_aware() {
        crate::i18n::set_current(crate::i18n::Language::Tr);
        assert_eq!(crate::i18n::to_uppercase("Birleştirme"), "BİRLEŞTİRME");
        assert_eq!(crate::i18n::to_uppercase("Altyazılar ve Grafikler"), "ALTYAZILAR VE GRAFİKLER");
        crate::i18n::set_current(crate::i18n::Language::En);
        assert_eq!(crate::i18n::to_uppercase("Birleştirme"), "BIRLEŞTIRME");
    }

    fn test_app() -> (crate::FilmcraftApp, std::path::PathBuf) {
        let mut app = crate::FilmcraftApp::new(filmcraft_engine::Session::default());
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let prefs_path = std::env::temp_dir().join(format!("filmcraft-language-{}-{nonce}.json", std::process::id()));
        app.session.prefs_path = Some(prefs_path.clone());
        app.ui.show_menu_bar = true;
        (app, prefs_path)
    }

    fn assert_saved_language(path: &std::path::Path, code: &str) {
        let bytes = std::fs::read(path).expect("language preference file must be written");
        let prefs: serde_json::Value = serde_json::from_slice(&bytes).expect("saved preferences must be valid JSON");
        assert_eq!(prefs["general"]["interfaceLanguage"], code);
    }

    /// Width the header tests draw into.
    const TEST_WIDTH: f32 = 1400.0;

    fn draw_header(app: &mut crate::FilmcraftApp, ctx: &egui::Context) {
        app.auto.elements.clear();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(TEST_WIDTH, HEIGHT));
        ctx.set_language(Some(app.ui.language.bcp47().to_owned()));
        let input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
        ctx.run_ui(input, |ui| show(app, ui, rect)).textures_delta.clear();
    }

    /// Only titles that fit are registered individually; the rest live under menu.overflow.
    /// Assert the real registry contract rather than assuming every top-level title fits.
    fn assert_menu_direction(app: &crate::FilmcraftApp, rtl: bool) -> Vec<String> {
        let titles: Vec<(String, egui::Rect)> = app
            .auto
            .elements
            .iter()
            .filter(|element| element.id.starts_with("menu.") && element.id != "menu.overflow")
            .map(|element| {
                let [x, y, w, h] = element.rect;
                (element.id.clone(), egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)))
            })
            .collect();
        assert!(!titles.is_empty(), "at least one top-level menu title must be drawn");
        for (id, rect) in &titles {
            assert!(rect.is_finite() && rect.width() > 0.0 && rect.height() > 0.0, "{id} has invalid geometry: {rect:?}");
        }
        for pair in titles.windows(2) {
            if rtl {
                assert!(pair[0].1.min.x > pair[1].1.min.x, "visible titles must run RTL: {} then {}", pair[0].0, pair[1].0);
            } else {
                assert!(pair[0].1.min.x < pair[1].1.min.x, "visible titles must run LTR: {} then {}", pair[0].0, pair[1].0);
            }
        }
        // A bar that walks off the window edge is as unusable as one drawn over its neighbours: in
        // RTL the controls have to stay between x=0 and the right edge, not march into negative x.
        for (id, rect) in &titles {
            assert!(rect.min.x >= 0.0 && rect.max.x <= TEST_WIDTH, "{id} is outside the header: {rect:?}");
        }
        for element in app.auto.elements.iter().filter(|e| e.id.starts_with("header.") || e.id.starts_with("menu.")) {
            let [x, _, w, _] = element.rect;
            assert!(x >= 0.0 && x + w <= TEST_WIDTH, "{} is outside the header: x={x} w={w}", element.id);
        }
        titles.into_iter().map(|(id, _)| id).collect()
    }

    #[test]
    fn menu_bar_survives_arabic_to_english_switch() {
        let ctx = egui::Context::default();
        let (mut app, prefs_path) = test_app();

        crate::i18n::set_current(crate::i18n::Language::Ar);
        app.ui.language = crate::i18n::Language::Ar;
        draw_header(&mut app, &ctx);
        assert_menu_direction(&app, true);

        crate::menus::invoke_command(&mut app, &ctx, "app.language.english", serde_json::json!({})).expect("switching to English must persist the preference");
        assert_eq!(app.ui.language, crate::i18n::Language::En);
        assert_eq!(app.session.prefs.general.interface_language, "en");
        assert!(!app.ui.status.contains("could not be saved"), "English preference must persist for the next launch");
        assert_eq!(crate::i18n::current(), crate::i18n::Language::En);
        assert_saved_language(&prefs_path, "en");

        draw_header(&mut app, &ctx);
        assert_menu_direction(&app, false);
        std::fs::remove_file(prefs_path).ok();
    }

    /// Repeated ar → en → ar → en changes must redraw titles using the current direction.
    #[test]
    fn menu_bar_direction_tracks_repeated_language_switches() {
        let ctx = egui::Context::default();
        let (mut app, prefs_path) = test_app();
        for language in [crate::i18n::Language::Ar, crate::i18n::Language::En, crate::i18n::Language::Ar, crate::i18n::Language::En] {
            let command = if language == crate::i18n::Language::Ar { "app.language.arabic" } else { "app.language.english" };
            crate::menus::invoke_command(&mut app, &ctx, command, serde_json::json!({})).expect("language preference must be saved");
            draw_header(&mut app, &ctx);
            assert_menu_direction(&app, language == crate::i18n::Language::Ar);
            assert_saved_language(&prefs_path, if language == crate::i18n::Language::Ar { "ar" } else { "en" });
        }
        std::fs::remove_file(prefs_path).ok();
    }
}
