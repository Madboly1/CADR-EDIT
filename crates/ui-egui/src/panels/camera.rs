//! The 3D Camera panel: the sequence camera's position, rotation and zoom, and the selected
//! clip's place in the scene, with a top view of where the planes sit in front of the camera.
//!
//! The camera is `sequence.camera` (`sequence.camera.reset`); a clip joins the scene through
//! `clip.set3D`, which writes Motion's `three_d` and `depth`. The panel owns no state: it reads the
//! project and sends one command per change, so the monitor, the timeline and the CLI agree.
//!
//! Automation ids: `camera.enabled`, `camera.position.x|y|z`, `camera.rotation.x|y`, `camera.zoom`,
//! `camera.animate`, `camera.reset`, `camera.clip.threeD`, `camera.clip.depth`, `camera.topView`.

use egui::{Align2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, pos2, vec2};
use serde_json::json;

use crate::FilmcraftApp;
use crate::theme::Tokens;

/// Height of the top view.
const TOP_VIEW_H: f32 = 138.0;
/// Depth span drawn either side of the default plane, in output pixels.
const TOP_VIEW_SPAN: f64 = 2500.0;

pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    let t = app.tokens;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(14.0, 12.0))));
    let ui = &mut child;
    let mut send: Option<serde_json::Value> = None;
    let mut reset = false;
    let mut clip_change: Option<(u64, bool, f64)> = None;

    egui::ScrollArea::vertical().id_salt("camera-panel-scroll").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 7.0);
        // everything the panel shows, read once so the borrow of the project ends before any command
        let Some((cam, clip, layers)) = gather(app) else {
            ui.label(RichText::new(tl!("Open a sequence to use the camera.")).color(t.text_dim).size(12.0));
            return;
        };
        let mut on = cam.enabled;

        section(ui, &t, tl!("Camera"));
        let mut position = [num(&cam.position[0]), num(&cam.position[1]), num(&cam.position[2])];
        let mut rotation = [num(&cam.rotation[0]), num(&cam.rotation[1])];
        let mut zoom = num(&cam.zoom);
        let (mut pos_changed, mut rot_changed, mut zoom_changed) = (false, false, false);

        crate::rtl::row_centered(ui, |ui| {
            let r = ui.checkbox(&mut on, RichText::new(tl!("Camera on")).color(t.text).size(12.0));
            app.auto.add("camera.enabled", r.rect, if on { "on" } else { "off" });
        });
        pos_changed |= axes(ui, app, &t, tl!("Position"), "camera.position", &["X", "Y", "Z"], &mut position, 1.0);
        rot_changed |= axes(ui, app, &t, tl!("Rotation"), "camera.rotation", &["X", "Y"], &mut rotation, 0.5);

        crate::rtl::row_centered(ui, |ui| {
            ui.label(RichText::new(tl!("Zoom")).color(t.text_dim).size(11.5));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = ui.add(egui::DragValue::new(&mut zoom).speed(10.0).range(50.0..=20000.0).fixed_decimals(0));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::SpinButton, true, tl!("Zoom")));
                zoom_changed = r.changed();
                app.auto.add("camera.zoom", r.rect, &format!("{zoom:.0}"));
                ui.add_space(4.0);
                ui.label(RichText::new("px").color(t.text_faint).size(10.0));
            });
        });
        let mut z = zoom.clamp(200.0, 4000.0);
        let slider = ui.add(egui::Slider::new(&mut z, 200.0..=4000.0).show_value(false));
        slider.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Slider, true, tl!("Zoom")));
        if slider.changed() {
            zoom = z;
            zoom_changed = true;
        }

        ui.add_space(3.0);
        crate::rtl::row_centered(ui, |ui| {
            let r = ui.button(RichText::new(tl!("Animate camera")).size(11.5).color(t.text));
            app.auto.add("camera.animate", r.rect, "keyframe");
            if r.clicked() {
                send = Some(json!({"enabled": on, "position": position, "rotation": rotation, "zoom": zoom, "keyframe": true}));
            }
            let n = cam.zoom.keyframes.len() + cam.position[0].keyframes.len();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(tlf!("{n} keyframes", n = n)).color(t.text_faint).size(10.5));
            });
        });

        if pos_changed || rot_changed || zoom_changed {
            send = Some(json!({"enabled": on, "position": position, "rotation": rotation, "zoom": zoom}));
        } else if on != cam.enabled {
            send = Some(json!({"enabled": on}));
        }

        ui.add_space(6.0);
        separator(ui, &t);

        section(ui, &t, tl!("Selected clip"));
        match clip {
            Some((clip_id, name, mut three_d, mut depth)) => {
                ui.label(RichText::new(&name).color(t.text_faint).size(11.0));
                crate::rtl::row_centered(ui, |ui| {
                    let r = ui.checkbox(&mut three_d, RichText::new(tl!("3D Layer")).color(t.text).size(12.0));
                    app.auto.add("camera.clip.threeD", r.rect, if three_d { "on" } else { "off" });
                    if r.changed() {
                        clip_change = Some((clip_id, three_d, depth));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let r = ui.add(egui::DragValue::new(&mut depth).speed(5.0).range(-100000.0..=100000.0).fixed_decimals(0));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::SpinButton, true, tl!("Depth")));
                        app.auto.add("camera.clip.depth", r.rect, &format!("{depth:.0}"));
                        if r.changed() {
                            clip_change = Some((clip_id, three_d, depth));
                        }
                        ui.add_space(4.0);
                        ui.label(RichText::new(tl!("Depth")).color(t.text_dim).size(11.5));
                    });
                });
                ui.label(RichText::new(tl!("Layers without 3D keep their place in the stack.")).color(t.text_faint).size(10.5));
            }
            None => {
                ui.label(RichText::new(tl!("No clip selected")).color(t.text_faint).size(11.0));
            }
        }

        ui.add_space(8.0);
        top_view(ui, app, &t, num(&cam.position[2]), &layers);

        ui.add_space(8.0);
        separator(ui, &t);
        let r = ui.button(RichText::new(tl!("Reset camera")).size(11.5).color(t.text_dim));
        app.auto.add("camera.reset", r.rect, "reset");
        if r.clicked() {
            reset = true;
        }
    });

    if reset {
        if let Err(e) = app.session.execute("sequence.camera.reset", json!({})) {
            app.ui.status = e.to_string();
        }
        return;
    }
    if let Some(p) = send
        && let Err(e) = app.session.execute("sequence.camera", p)
    {
        app.ui.status = e.to_string();
    }
    if let Some((id, three_d, depth)) = clip_change
        && let Err(e) = app.session.execute("clip.set3D", json!({"clips": [id], "threeD": three_d, "depth": depth}))
    {
        app.ui.status = e.to_string();
    }
}

fn num(p: &filmcraft_project::Param) -> f64 {
    p.value.as_f64().unwrap_or(0.0)
}

fn section(ui: &mut egui::Ui, t: &Tokens, title: &str) {
    ui.with_layout(crate::rtl::pick(egui::Layout::right_to_left(egui::Align::Center), egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        ui.label(RichText::new(title).color(t.text).size(12.5).strong());
    });
}

fn separator(ui: &mut egui::Ui, t: &Tokens) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, t.separator);
}

/// A label and its axis fields on one row (X, Y, Z reading left to right). True if one changed.
#[allow(clippy::too_many_arguments)]
fn axes(ui: &mut egui::Ui, app: &mut FilmcraftApp, t: &Tokens, label: &str, id: &str, names: &[&str], vals: &mut [f64], speed: f64) -> bool {
    let mut changed = false;
    crate::rtl::row_centered(ui, |ui| {
        ui.label(RichText::new(label).color(t.text_dim).size(11.5));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (i, v) in vals.iter_mut().enumerate().rev() {
                let axis = names[i];
                let r = ui.add(egui::DragValue::new(v).speed(speed).fixed_decimals(if speed < 1.0 { 1 } else { 0 }));
                let name = format!("{label} {axis}");
                r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::SpinButton, true, name.clone()));
                app.auto.add(&format!("{id}.{}", axis.to_lowercase()), r.rect, &format!("{v:.1}"));
                ui.label(RichText::new(axis).color(t.text_faint).size(9.5));
                changed |= r.changed();
            }
        });
    });
    changed
}

/// The camera and the planes in front of it, seen from above. Depth runs into the panel (left in a
/// right-to-left layout); a layer without 3D sits on the default plane.
fn top_view(ui: &mut egui::Ui, app: &mut FilmcraftApp, t: &Tokens, cam_z: f64, layers: &[(String, bool, f64)]) {
    let rtl = crate::rtl::panel_is_rtl();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), TOP_VIEW_H), Sense::hover());
    app.auto.add("camera.topView", rect, "top view");
    let p = ui.painter();
    p.rect_filled(rect, 6.0, t.plot_bg);
    p.rect_stroke(rect, 6.0, Stroke::new(1.0, t.field_border), StrokeKind::Inside);
    for i in 1..6 {
        let x = rect.min.x + rect.width() * i as f32 / 6.0;
        p.line_segment([pos2(x, rect.min.y + 1.0), pos2(x, rect.max.y - 1.0)], Stroke::new(1.0, t.plot_grid));
    }
    let cy = rect.center().y;
    let dir: f32 = if rtl { -1.0 } else { 1.0 };
    let near = if rtl { rect.max.x - 26.0 } else { rect.min.x + 26.0 };
    p.add(Shape::convex_polygon(vec![pos2(near - 7.0 * dir, cy - 9.0), pos2(near - 7.0 * dir, cy + 9.0), pos2(near + 9.0 * dir, cy)], t.accent, Stroke::NONE));
    p.text(pos2(near, cy + 20.0), Align2::CENTER_CENTER, tl!("camera"), Tokens::ui(9.5), t.text_faint);
    let span = (rect.width() - 70.0) as f64;
    for (name, three_d, depth) in layers.iter().take(4) {
        let rel = ((*depth + cam_z) / TOP_VIEW_SPAN).clamp(-1.0, 1.0);
        let x = near + dir * (16.0 + (rel + 1.0) as f32 * 0.5 * span as f32);
        let half = 16.0 - 4.0 * rel as f32;
        let col = if *three_d { t.plot_handle } else { t.plot_handle_dim };
        p.line_segment([pos2(x, cy - half), pos2(x, cy + half)], Stroke::new(2.0, col));
        p.circle_filled(pos2(x, cy - half), 3.0, if *three_d { t.accent } else { t.plot_axis });
        p.text(pos2(x, cy + half + 10.0), Align2::CENTER_CENTER, name, Tokens::ui(9.0), t.text_faint);
    }
}

/// The camera, the selected clip (id, name, 3D, depth) and the layers at the playhead, owned so no
/// borrow of the project outlives the reads.
type Gathered = (filmcraft_project::camera::Camera, Option<(u64, String, bool, f64)>, Vec<(String, bool, f64)>);

fn gather(app: &FilmcraftApp) -> Option<Gathered> {
    let seq = app.session.state.active_sequence.and_then(|id| app.session.project.sequence(id))?;
    let ph = app.session.playhead();
    let scene = |it: &filmcraft_project::TrackItem| {
        let motion = it.effect("motion");
        let three_d = motion.and_then(|m| m.param("three_d")).and_then(|p| p.value.as_bool()).unwrap_or(false);
        let depth = motion.map(|m| m.f64_at("depth", it.effect_time_at(ph))).unwrap_or(0.0);
        (three_d, depth)
    };
    let clip = app.session.state.selection.first().and_then(|c| {
        let (_, it) = seq.find_item(*c)?;
        let (three_d, depth) = scene(it);
        Some((it.id.0, it.name.clone(), three_d, depth))
    });
    let layers = seq
        .video_tracks
        .iter()
        .rev()
        .filter_map(|tr| tr.item_at(ph))
        .map(|it| {
            let (three_d, depth) = scene(it);
            (it.name.clone(), three_d, depth)
        })
        .collect();
    Some((seq.camera.clone(), clip, layers))
}
