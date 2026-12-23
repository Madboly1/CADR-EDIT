//! The crash-recovery prompt, the Revert confirmation and the replace prompt for a save dialog's
//! answer that got its extension added (`native_dialogs`). Settings ▸ Auto Save lives in
//! `panels::settings`.
//!
//! Automation ids: `recovery.item.<n>`, `recovery.recover`, `recovery.discard`, `recovery.later`;
//! `revert.yes`, `revert.no`; `overwrite.replace`, `overwrite.cancel`.

use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui, vec2};
use serde_json::json;

use crate::i18n;
use crate::icons::{self, Icon};
use crate::theme::Tokens;
use crate::{Dialog, FilmcraftApp};

/// Dialog-local state.
#[derive(Default)]
pub struct FileDialogState {
    pub recovery_choice: usize,
}

pub(crate) fn modal_frame(t: &Tokens) -> Frame {
    Frame::new().fill(t.panel_bg).stroke(Stroke::new(1.0, t.separator)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(0))
}

pub(crate) fn button(app: &mut FilmcraftApp, ui: &mut Ui, id: &str, label: &str, primary: bool) -> bool {
    let t = app.tokens;
    let text = RichText::new(label).size(13.0).color(if primary { Color32::WHITE } else { t.text });
    let b = egui::Button::new(text)
        .min_size(vec2(88.0, 30.0))
        .corner_radius(CornerRadius::same(15))
        .fill(if primary { t.accent } else { Color32::TRANSPARENT })
        .stroke(if primary { Stroke::NONE } else { Stroke::new(1.5, t.text_faint) });
    let r = ui.add(b).on_hover_cursor(egui::CursorIcon::PointingHand);
    app.auto.add(id, r.rect, label);
    r.clicked()
}

pub fn show_recovery(app: &mut FilmcraftApp, ctx: &egui::Context) -> bool {
    let t = app.tokens;
    let list = app.session.execute("file.recoveryList", json!({})).unwrap_or_default();
    let items = list.as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        return false;
    }
    let mut choice = app.file_dialogs.recovery_choice.min(items.len() - 1);
    let mut open = true;
    egui::Modal::new(egui::Id::unique("recovery-modal")).frame(modal_frame(&t)).show(ctx, |ui| {
        ui.set_width(520.0);
        Frame::new().inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 20 }).show(ui, |ui| {
            ui.label(RichText::new(tl!("Recover Unsaved Changes")).size(18.0).strong().color(t.text));
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            let c = &items[choice];
            let name = c["projectName"].as_str().unwrap_or(tl!("Untitled"));
            let when = c["savedAt"].as_str().unwrap_or("");
            let why = if c["cleanExit"].as_bool() == Some(true) {
                tlf!("CADR Studio was closed while “{name}” had unsaved changes.", name)
            } else {
                tlf!("CADR Studio quit unexpectedly while “{name}” had unsaved changes.", name)
            };
            ui.label(RichText::new(why).size(13.5).color(t.text));
            ui.add_space(4.0);
            ui.label(RichText::new(tlf!("Recover unsaved changes from {when}?", when)).size(13.5).color(t.text));
            if let Some(p) = c["projectPath"].as_str() {
                ui.label(RichText::new(p).size(11.5).color(t.text_dim));
            } else {
                ui.label(RichText::new(tl!("The project had not been saved yet.")).size(11.5).color(t.text_dim));
            }
            if items.len() > 1 {
                ui.add_space(8.0);
                ui.label(RichText::new(tlf!("{n} sessions have unsaved changes:", n = items.len())).size(12.0).color(t.text_dim));
                for (i, it) in items.iter().enumerate() {
                    let label = format!("{} — {}", it["projectName"].as_str().unwrap_or(tl!("Untitled")), it["savedAt"].as_str().unwrap_or(""));
                    let r = ui.radio(choice == i, RichText::new(&label).size(12.5));
                    app.auto.add(&format!("recovery.item.{i}"), r.rect, &label);
                    if r.clicked() {
                        choice = i;
                    }
                }
            }
            ui.add_space(18.0);
            let id = items[choice]["id"].as_str().unwrap_or("").to_string();
            crate::rtl::row_centered(ui, |ui| {
                if button(app, ui, "recovery.discard", tl!("Discard"), false) {
                    if let Err(e) = app.session.execute("file.discardRecovery", json!({ "id": id })) {
                        app.ui.status = e.to_string();
                    }
                    choice = 0;
                }
                ui.with_layout(crate::rtl::pick(egui::Layout::right_to_left(egui::Align::Center), egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                    if button(app, ui, "recovery.recover", tl!("Recover"), true) {
                        match app.session.execute("file.recover", json!({ "id": id })) {
                            Ok(_) => {
                                open = false;
                                app.ui.mode = crate::state::Mode::Edit;
                            }
                            Err(e) => app.ui.status = e.to_string(),
                        }
                    }
                    if button(app, ui, "recovery.later", tl!("Not Now"), false) {
                        open = false;
                    }
                });
            });
        });
    });
    app.file_dialogs.recovery_choice = choice;
    open && !app.session.recovery_candidates().is_empty()
}

pub fn show_revert(app: &mut FilmcraftApp, ctx: &egui::Context) -> bool {
    let t = app.tokens;
    let file = app.session.path.as_deref().and_then(|p| std::path::Path::new(p).file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut open = true;
    let r = egui::Modal::new(egui::Id::unique("revert-modal")).frame(modal_frame(&t)).show(ctx, |ui| {
        ui.set_width(460.0);
        Frame::new().inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 20 }).show(ui, |ui| {
            ui.label(RichText::new(tl!("Revert")).size(18.0).strong().color(t.text));
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(RichText::new(tlf!("Are you sure you want to discard your changes to '{file}'?", file)).size(13.5).color(t.text));
            ui.add_space(18.0);
            ui.with_layout(crate::rtl::pick(egui::Layout::right_to_left(egui::Align::Center), egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                if button(app, ui, "revert.yes", tl!("Yes"), true) {
                    if let Err(e) = app.session.execute("file.revert", json!({})) {
                        app.ui.status = e.to_string();
                    }
                    open = false;
                }
                if button(app, ui, "revert.no", tl!("No"), false) {
                    open = false;
                }
            });
        });
    });
    // (the modal's own close also fires on Escape: not while a drag is being cancelled, #580)
    open && (!r.should_close() || ctx.input(|i| i.pointer.any_down()))
}

/// "This sequence cannot play in real time here: make proxies for it?" — the one prompt the `ask`
/// setting shows. The size of the job is in the words, and Export always reads the originals.
pub fn show_proxy_offer(app: &mut FilmcraftApp, ctx: &egui::Context) -> bool {
    let t = app.tokens;
    let (items, seconds) = app.proxy_offer.map_or((0, 0), |(_, i, s)| (i, s));
    let minutes = ((seconds as f64) / 60.0).ceil().max(1.0) as i64;
    let mut open = true;
    let r = egui::Modal::new(egui::Id::unique("proxy-offer-modal")).frame(modal_frame(&t)).show(ctx, |ui| {
        ui.set_width(460.0);
        Frame::new().inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 20 }).show(ui, |ui| {
            ui.label(RichText::new(tl!("Make Proxies")).size(18.0).strong().color(t.text));
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(
                RichText::new(tlf!(
                    "This sequence cannot play in real time on this machine. Making proxies for {items} clip(s) takes about {minutes} minute(s), and playback then reads those smaller copies. Export always uses the originals.",
                    items,
                    minutes
                ))
                .size(13.5)
                .color(t.text),
            );
            ui.add_space(18.0);
            ui.with_layout(crate::rtl::pick(egui::Layout::right_to_left(egui::Align::Center), egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                if button(app, ui, "proxyOffer.create", tl!("Make Proxies"), true) {
                    if let Err(e) = app.session.execute("media.makePlayableHere", json!({"wait": false})) {
                        app.ui.status = e.to_string();
                    }
                    app.proxy_offer = None;
                    open = false;
                }
                if button(app, ui, "proxyOffer.later", tl!("Not Now"), false) {
                    app.proxy_offer = None;
                    open = false;
                }
            });
        });
    });
    open && (!r.should_close() || ctx.input(|i| i.pointer.any_down()))
}

/// "“cut.fcproj” already exists in “edits”. Do you want to replace it?" for a save dialog's answer
/// that names an existing file once its extension was added (drawn after every other dialog, so
/// it stays on top). Escape cancels.
pub fn show_overwrite(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let Some(path) = app.overwrite_prompt_path().map(std::path::PathBuf::from) else { return };
    let t = app.tokens;
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = path.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut answer = None;
    let r = egui::Modal::new(egui::Id::unique("overwrite-modal")).frame(modal_frame(&t)).show(ctx, |ui| {
        ui.set_width(460.0);
        Frame::new().inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 20 }).show(ui, |ui| {
            ui.label(RichText::new(tl!("Replace File")).size(18.0).strong().color(t.text));
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(RichText::new(tlf!("“{file}” already exists in “{folder}”. Do you want to replace it?", file, folder)).size(13.5).color(t.text));
            ui.add_space(18.0);
            ui.with_layout(crate::rtl::pick(egui::Layout::right_to_left(egui::Align::Center), egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                if button(app, ui, "overwrite.replace", tl!("Replace"), true) {
                    answer = Some(true);
                }
                if button(app, ui, "overwrite.cancel", tl!("Cancel"), false) {
                    answer = Some(false);
                }
            });
        });
    });
    // (the modal's own close also fires on Escape: not while a drag is being cancelled, #580)
    if answer.is_none() && r.should_close() && !ctx.input(|i| i.pointer.any_down()) {
        answer = Some(false);
    }
    if let Some(replace) = answer {
        app.answer_overwrite(replace);
    }
}

/// Draw the dialog if it is one of ours; returns Some(still open).
pub fn show(app: &mut FilmcraftApp, ctx: &egui::Context, d: Dialog) -> Option<bool> {
    match d {
        Dialog::Preferences => Some(crate::panels::settings::show(app, ctx)),
        Dialog::Recovery => Some(show_recovery(app, ctx)),
        Dialog::RevertConfirm => Some(show_revert(app, ctx)),
        Dialog::ProxyOffer => Some(show_proxy_offer(app, ctx)),
        Dialog::AepImport => Some(show_aep_import(app, ctx)),
        Dialog::PrprojImport => Some(show_prproj_import(app, ctx)),
        _ => None,
    }
}

/// The After Effects import report: what arrived, and every line the reader reported as not carried
/// across. A shape that arrives without its paint, an operator that cannot be mapped, a keyframed
/// parameter: all of it is listed here rather than left for the user to notice on the timeline.
pub fn show_aep_import(app: &mut FilmcraftApp, ctx: &egui::Context) -> bool {
    let t = app.tokens;
    let report = app.aep_import.clone().unwrap_or_default();
    let (clips, layers, skipped) = (report.clips, report.layers, report.lines);
    let mut open = true;
    let r = egui::Modal::new(egui::Id::unique("aep-import-modal")).frame(modal_frame(&t)).show(ctx, |ui| {
        ui.set_width(560.0);
        Frame::new().inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 20 }).show(ui, |ui| {
            ui.label(RichText::new(tl!("After Effects Import")).size(18.0).strong().color(t.text));
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(RichText::new(tlf!("{clips} clip(s) and {layers} shape layer(s) were placed on the timeline.", clips, layers)).size(13.5).color(t.text));
            ui.add_space(10.0);
            if skipped.is_empty() {
                ui.label(RichText::new(tl!("Everything in the project came across.")).size(13.5).color(t.text));
            } else {
                ui.label(RichText::new(tlf!("These did not come across ({n}):", n = skipped.len())).size(13.5).strong().color(t.text));
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for line in &skipped {
                        ui.label(RichText::new(aep_line(line)).size(13.0).color(t.text));
                    }
                });
            }
            ui.add_space(18.0);
            ui.with_layout(crate::rtl::pick(egui::Layout::right_to_left(egui::Align::Center), egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                if button(app, ui, "aepImport.close", tl!("Close"), true) {
                    app.aep_import = None;
                    open = false;
                }
            });
        });
    });
    if open && r.should_close() {
        app.aep_import = None;
        return false;
    }
    open
}

/// The Premiere import report: the sequences that came across, the media that linked or stayed
/// offline, and every line the reader reported — an unsupported effect, a speed ramp imported
/// straight, a nested sequence flattened. What the project could not represent is listed here
/// rather than left for the user to notice on the timeline.
pub fn show_prproj_import(app: &mut FilmcraftApp, ctx: &egui::Context) -> bool {
    let t = app.tokens;
    let report = app.prproj_import.clone().unwrap_or_default();
    let mut open = true;
    let r = egui::Modal::new(egui::Id::unique("prproj-import-modal")).frame(modal_frame(&t)).show(ctx, |ui| {
        ui.set_width(560.0);
        Frame::new().inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 20 }).show(ui, |ui| {
            prproj_report_body(ui, &t, &report, &mut open, app);
        });
    });
    if open && r.should_close() {
        app.prproj_import = None;
        return false;
    }
    open
}

/// The dialog's contents: what came across, what stayed offline, and the reader's own lines.
fn prproj_report_body(ui: &mut Ui, t: &Tokens, report: &crate::PrprojImportReport, open: &mut bool, app: &mut FilmcraftApp) {
    ui.label(RichText::new(tl!("Premiere Import")).size(18.0).strong().color(t.text));
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(6.0);
    ui.label(
        RichText::new(tlf!("{n} sequence(s) and {linked} media file(s) came across.", n = report.sequences.len(), linked = report.linked))
            .size(13.5)
            .color(t.text),
    );
    if !report.sequences.is_empty() {
        ui.add_space(4.0);
        quiet_label(ui, report.sequences.join(" · "), 12.5, t.text_dim);
    }
    ui.add_space(10.0);
    offline_block(ui, t, &report.offline);
    notes_block(ui, t, &report.lines);
    ui.add_space(18.0);
    ui.with_layout(crate::rtl::pick(egui::Layout::right_to_left(egui::Align::Center), egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        if button(app, ui, "prprojImport.close", tl!("Close"), true) {
            app.prproj_import = None;
            *open = false;
        }
    });
}

/// Media the project names but the disk does not have.
fn offline_block(ui: &mut Ui, t: &Tokens, offline: &[String]) {
    if offline.is_empty() {
        return;
    }
    ui.label(RichText::new(tlf!("These media files were not found ({n}):", n = offline.len())).size(13.5).strong().color(t.text));
    ui.add_space(4.0);
    egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
        for path in offline {
            quiet_label(ui, path.clone(), 12.5, t.text);
        }
    });
    ui.add_space(10.0);
}

/// The reader's notes. They are information, not errors: one drawn mark for the list, then the lines
/// as plain quiet text in a single block, so nothing shouts and no row can pick up a highlight.
fn notes_block(ui: &mut Ui, t: &Tokens, lines: &[crate::PrprojImportLine]) {
    if lines.is_empty() {
        ui.label(RichText::new(tl!("Everything in the project came across.")).size(13.5).color(t.text));
        return;
    }
    ui.label(RichText::new(tlf!("These did not come across exactly ({n}):", n = lines.len())).size(13.5).strong().color(t.text));
    ui.add_space(4.0);
    let text = lines.iter().map(prproj_line).collect::<Vec<_>>().join("\n");
    ui.horizontal(|ui| {
        let (mark, _) = ui.allocate_exact_size(vec2(13.0, 13.0), egui::Sense::hover());
        icons::paint(ui.painter(), mark, Icon::Info, t.text_dim);
        egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text.clone()).size(13.0).color(t.text_dim)).selectable(false).wrap());
        });
    });
}

/// A line of the report that is not a widget of its own: plain text, never selectable, so the
/// theme's selection colour cannot paint it.
fn quiet_label(ui: &mut Ui, text: String, size: f32, colour: Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(size).color(colour)).selectable(false));
}

/// One Premiere report line in the interface language. The reader's codes say what happened; the
/// English text it wrote is the fallback, so a code this build does not know yet still shows a
/// readable line instead of an empty row. Premiere's own names (an effect, a clip) stay as they are
/// so what is read here still matches what the timeline shows.
fn prproj_line(line: &crate::PrprojImportLine) -> String {
    let subject = line.subject.as_str();
    match line.code.as_str() {
        "prproj.clip.no_subclip" => i18n::fmt(tl!("{name} has no clip behind it and was skipped"), &[("name", subject)]),
        "prproj.clip.no_clip" => i18n::fmt(tl!("{name} has no clip and was skipped"), &[("name", subject)]),
        "prproj.clip.no_media" => {
            i18n::fmt(tl!("{name} is not backed by a media file (a generator or an unread source); it was skipped"), &[("name", subject)])
        }
        "prproj.sequence.no_video_tracks" => i18n::fmt(tl!("sequence {name} has no video tracks and was skipped"), &[("name", subject)]),
        "prproj.sequence.track_group_not_imported" => i18n::fmt(tl!("{group} tracks are not imported"), &[("group", subject)]),
        "prproj.sequence.too_many_tracks" => {
            i18n::fmt(tl!("a sequence has more {kind} tracks than this build imports; the extra tracks were not imported"), &[("kind", subject)])
        }
        "prproj.effect.unsupported" => i18n::fmt(tl!("effect {name} is not supported and was skipped"), &[("name", subject)]),
        "prproj.transition.no_name" => tl!("a transition has no readable name and was skipped").to_string(),
        "prproj.transition.unsupported" => i18n::fmt(tl!("transition {name} is not supported and was skipped"), &[("name", subject)]),
        "prproj.speed_ramp.linear" => tl!("a speed ramp came across as straight speed keyframes; Premiere's easing between them is not carried").to_string(),
        "prproj.nest.too_deep" => i18n::fmt(tl!("nested sequence {name} is too deep to follow; its clips were not placed"), &[("name", subject)]),
        "prproj.nest.undefined" => i18n::fmt(tl!("{name} is a nested sequence the project does not define and was skipped"), &[("name", subject)]),
        "prproj.nest.flattened" => i18n::fmt(tl!("nested sequence {name} was flattened onto the timeline"), &[("name", subject)]),
        _ => line.text.clone(),
    }
}

/// One report line in the interface language. The reader's codes say what happened; the English text
/// it wrote is the fallback, so a code this build does not know yet still shows a readable line
/// instead of an empty row or the code itself. After Effects keeps its own feature names in Latin
/// inside the sentence, so what is read here still matches what the project shows.
fn aep_line(line: &crate::AepImportLine) -> String {
    let subject = line.subject.as_str();
    match line.code.as_str() {
        "aep.layer.not_shape" => i18n::fmt(tl!("layer {name} is not a shape layer and was skipped"), &[("name", subject)]),
        "aep.groups.too_deep" => tl!("vector groups nested too deeply were skipped").to_string(),
        "aep.feature.not_imported" => i18n::fmt(tl!("{feature} was not imported"), &[("feature", subject)]),
        "aep.group.no_paint" => i18n::fmt(tl!("{group} has no fill or stroke in the source; it was drawn in the default colour"), &[("group", subject)]),
        "aep.layers.truncated" => i18n::fmt(tl!("stopped after {n} layers"), &[("n", subject)]),
        _ => line.text.clone(),
    }
}

#[cfg(test)]
mod prproj_report_tests {
    use super::*;

    /// Every code the reader writes has a line in the interface language, and a code this build
    /// does not know yet falls back to the text the reader wrote rather than showing nothing.
    #[test]
    fn a_premiere_report_line_says_what_happened_in_the_interface_language() {
        let line = |code: &str, subject: &str| crate::PrprojImportLine { text: "the reader's own words".into(), code: code.into(), subject: subject.into() };
        assert!(prproj_line(&line("prproj.effect.unsupported", "Lumetri Color")).contains("Lumetri Color"));
        assert!(prproj_line(&line("prproj.nest.flattened", "Intro")).contains("Intro"));
        assert!(prproj_line(&line("prproj.speed_ramp.linear", "")).contains("speed"));
        assert_eq!(prproj_line(&line("prproj.code.from.a.newer.reader", "")), "the reader's own words");
        assert_eq!(prproj_line(&crate::PrprojImportLine::default()), "");
    }
}
