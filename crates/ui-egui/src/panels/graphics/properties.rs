use super::*;
use filmcraft_project::graphic_design::{CharStyle, char_style_at, range_styles};

// ---------------------------------------------------------------------------------------------
// Properties / Essential Graphics
// ---------------------------------------------------------------------------------------------

const ROW: f32 = 28.0;

/// Which rows have their expression line open, by clip, layer and property.
fn expr_open_id() -> egui::Id {
    egui::Id::unique("gfx.expr.open")
}

fn expr_open(ui: &egui::Ui) -> std::collections::HashSet<(u64, usize, String)> {
    ui.data(|d| d.get_temp::<std::collections::HashSet<(u64, usize, String)>>(expr_open_id())).unwrap_or_default()
}

/// The one row whose expression line is showing its taller editor.
fn expr_wide_id() -> egui::Id {
    egui::Id::unique("gfx.expr.wide")
}

fn pv(e: &EffectInstance, id: &str, mt: Tick) -> ParamValue {
    e.params.get(id).map(|p| p.value_at(mt)).or_else(|| e.def().and_then(|d| d.param(id)).map(|d| d.default.clone())).unwrap_or(ParamValue::Float(0.0))
}

/// `#rrggbb`, or `#rrggbbaa` when `with_alpha` and the colour is not fully opaque.
fn color_hex([r, g, b, a]: [u8; 4], with_alpha: bool) -> String {
    if with_alpha && a != 255 { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}") }
}

fn color32(c: [f32; 4]) -> Color32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(q(c[0]), q(c[1]), q(c[2]), q(c[3]))
}

/// The formatting knobs of an inline graphics number field.
struct NumberField<'a> {
    id: &'a str,
    speed: f64,
    range: (f64, f64),
    decimals: usize,
    unit: &'a str,
}

struct Ctx<'a> {
    clip: ClipId,
    layer: usize,
    /// The layer's index in the clip's effect list (what `effects.toggleAnimation` addresses).
    eidx: usize,
    e: &'a EffectInstance,
    mt: Tick,
    t: Tokens,
    actions: Vec<(String, Value)>,
    autos: Vec<(String, Rect, String)>,
    /// Characters selected with the Type tool in this layer: character properties apply to them.
    range: Option<(usize, usize)>,
    /// The clip being edited, so the navigator's arrows can move the playhead to a keyframe.
    it: Option<&'a TrackItem>,
}

/// Character properties a Type-tool selection can carry, with their `graphics.setCharStyle` names.
fn char_style_key(id: &str) -> Option<&'static str> {
    Some(match id {
        "font" => "font",
        "font_style" => "fontStyle",
        "size" => "size",
        "fill_color" => "color",
        "stroke_color" => "strokeColor",
        "stroke2_color" => "stroke2Color",
        "stroke" => "stroke",
        "stroke_width" => "strokeWidth",
        "stroke_type" => "strokeType",
        "stroke2" => "stroke2",
        "stroke2_width" => "stroke2Width",
        "stroke2_type" => "stroke2Type",
        "faux_bold" => "bold",
        "faux_italic" => "italic",
        "underline" => "underline",
        "strikethrough" => "strikethrough",
        "tracking" => "tracking",
        "baseline_shift" => "baselineShift",
        "caps" => "caps",
        _ => return None,
    })
}

impl Ctx<'_> {
    /// What a control shows for `id`: with a Type-tool selection, a character property reads the
    /// selected characters' own style (what [`Ctx::set`] writes there), so the Fill colour and the
    /// other character controls follow an edit made with text selected (#1996); otherwise, and for
    /// characters without an override, the layer's value. The style is read at the start of the
    /// selection, so a selection with mixed styles shows its first character's.
    fn value(&self, id: &str) -> ParamValue {
        let layer = pv(self.e, id, self.mt);
        let Some((a, _)) = self.range else { return layer };
        let Some(runs) = self.e.layer.as_ref().map(|x| x.runs.as_slice()) else { return layer };
        let s = char_style_at(runs, a);
        let own = match id {
            "font" => s.font.map(ParamValue::Text),
            "font_style" => s.font_style.map(ParamValue::Text),
            "size" => s.size.map(|v| ParamValue::Float(v as f64)),
            "fill_color" => s.fill.map(ParamValue::Color),
            "stroke_color" => s.stroke_color.map(ParamValue::Color),
            "stroke2_color" => s.stroke2_color.map(ParamValue::Color),
            "stroke" => s.stroke.map(ParamValue::Bool),
            "stroke_width" => s.stroke_width.map(|v| ParamValue::Float(v as f64)),
            "stroke_type" => s.stroke_type.map(ParamValue::Choice),
            "stroke2" => s.stroke2.map(ParamValue::Bool),
            "stroke2_width" => s.stroke2_width.map(|v| ParamValue::Float(v as f64)),
            "stroke2_type" => s.stroke2_type.map(ParamValue::Choice),
            "faux_bold" => s.faux_bold.map(ParamValue::Bool),
            "faux_italic" => s.faux_italic.map(ParamValue::Bool),
            "underline" => s.underline.map(ParamValue::Bool),
            "strikethrough" => s.strikethrough.map(ParamValue::Bool),
            "tracking" => s.tracking.map(|v| ParamValue::Float(v as f64)),
            "baseline_shift" => s.baseline_shift.map(|v| ParamValue::Float(v as f64)),
            "caps" => s.caps.map(ParamValue::Choice),
            _ => None,
        };
        own.unwrap_or(layer)
    }
    /// The character overrides of each character of the Type-tool selection (empty without one).
    fn selected(&self) -> Vec<CharStyle> {
        let (Some((a, b)), Some(x)) = (self.range, self.e.layer.as_ref()) else { return Vec::new() };
        range_styles(&x.runs, graphic::text_chars(self.e, self.mt), a, b)
    }
    /// Whether the Style row's button for the boolean property `id` (bold, italic, underline,
    /// strikethrough) is on. With a Type-tool selection it is on only when every selected
    /// character has the style (its own override, else the layer's value), so a click on a mixed
    /// selection styles all of it instead of unstyling the characters that had it.
    fn flag(&self, id: &str) -> bool {
        let chars = self.selected();
        if chars.is_empty() {
            return self.value(id).as_bool().unwrap_or(false);
        }
        let layer = pv(self.e, id, self.mt).as_bool().unwrap_or(false);
        chars.iter().all(|c| {
            match id {
                "faux_bold" => c.faux_bold,
                "faux_italic" => c.faux_italic,
                "underline" => c.underline,
                "strikethrough" => c.strikethrough,
                _ => None,
            }
            .unwrap_or(layer)
        })
    }
    /// The caps the All Caps / Small Caps buttons show: 0 none, 1 all caps, 2 small caps. With a
    /// Type-tool selection the mode all selected characters share, 0 when they mix modes.
    fn caps(&self) -> u32 {
        let choice = |v: ParamValue| match v {
            ParamValue::Choice(c) => c,
            _ => 0,
        };
        let chars = self.selected();
        if chars.is_empty() {
            return choice(self.value("caps"));
        }
        let layer = choice(pv(self.e, "caps", self.mt));
        let mut caps = chars.iter().map(|c| c.caps.unwrap_or(layer));
        let first = caps.next().unwrap_or(layer);
        if caps.all(|c| c == first) { first } else { 0 }
    }
    fn set(&mut self, id: &str, v: Value) {
        if let (Some((a, b)), Some(k)) = (self.range, char_style_key(id)) {
            self.actions.push(("graphics.setCharStyle".into(), json!({"clip": self.clip.0, "layer": self.layer, "start": a, "end": b, "style": {k: v}})));
            return;
        }
        self.actions.push(("graphics.set".into(), json!({"clip": self.clip.0, "layer": self.layer, "props": {id: v}})));
    }
    fn auto(&mut self, id: &str, r: Rect, label: &str) {
        self.autos.push((format!("graphics.prop.{id}"), r, label.to_string()));
    }
    fn row(&self, ui: &mut egui::Ui, label: &str) -> (Rect, egui::Ui) {
        self.row_inset(ui, label, 0.0)
    }
    /// A row whose value field stops short on the side the keyframe navigator sits on, so an
    /// animated row's navigator never lands on its value.
    fn row_inset(&self, ui: &mut egui::Ui, label: &str, inset: f32) -> (Rect, egui::Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        let rtl = crate::rtl::panel_is_rtl();
        ui.painter().text(
            pos2(crate::rtl::pick(r.min.x + 18.0, r.max.x - 18.0), r.center().y),
            crate::rtl::pick(Align2::LEFT_CENTER, Align2::RIGHT_CENTER),
            label,
            Tokens::ui(12.0),
            self.t.text_dim,
        );
        let field = if rtl {
            Rect::from_min_max(pos2(r.min.x + 26.0 + inset, r.min.y + 3.0), pos2((r.max.x - 130.0).max(r.min.x + 30.0 + inset), r.max.y - 3.0))
        } else {
            Rect::from_min_max(pos2(r.min.x + 130.0, r.min.y + 3.0), pos2(r.max.x - 6.0 - inset, r.max.y - 3.0))
        };
        let v = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(field)
                .layout(crate::rtl::pick(egui::Layout::right_to_left(egui::Align::Center), egui::Layout::left_to_right(egui::Align::Center))),
        );
        (r, v)
    }
    /// The stopwatch in front of an animatable property's label (#2358): turns keyframing on or
    /// off at the playhead, like the one in Effect Controls. While a property animates, changing
    /// it here adds or updates a keyframe at the playhead instead of changing it everywhere. A
    /// Type-tool selection edits the selected characters, which have no keyframes: no stopwatch.
    /// The keyframe navigator on a row that is animated: the arrows step between the row's
    /// keyframes, the diamond adds or removes the one at the playhead, and right-clicking it sets
    /// that keyframe's interpolation. It sits just left of the = chip, as Effect Controls' does.
    /// How much of an animated row's value field the navigator takes: a single number is short
    /// and sits at the field's end, a point carries two numbers and needs more of the row.
    fn nav_inset(&self, id: &str, wide: bool) -> f32 {
        if !self.e.params.get(id).is_some_and(|p| p.is_animated()) {
            return 0.0;
        }
        if wide { 60.0 } else { 100.0 }
    }

    fn keyframe_nav(&mut self, ui: &mut egui::Ui, row: Rect, id: &str) {
        let Some(p) = self.e.params.get(id).filter(|p| p.is_animated()) else { return };
        let mt = self.mt;
        let (prev, next, on_key, current) = (
            p.prev_keyframe(mt),
            p.next_keyframe(mt),
            p.keyframes.iter().any(|k| k.time == mt),
            p.keyframes.iter().find(|k| k.time == mt).map(|k| k.interp).unwrap_or_default(),
        );
        let x = crate::rtl::pick(row.max.x - 40.0, row.min.x + 40.0);
        let dir = crate::rtl::pick(-1.0, 1.0);
        for (side, target, name, tip) in [(-1.0, prev, "prevKeyframe", "Go to previous keyframe"), (1.0, next, "nextKeyframe", "Go to next keyframe")] {
            let c = pos2(x + side * dir * 12.0, row.center().y);
            let r = Rect::from_center_size(c, vec2(12.0, 20.0));
            let resp = ui.interact(r, egui::Id::unique(("gfxn", self.clip.0, self.layer, id, name)), Sense::click()).on_hover_text(crate::i18n::t(tip));
            let d = side * dir;
            let pts = vec![c + vec2(-3.5 * d, -5.5), c + vec2(-3.5 * d, 5.5), c + vec2(3.5 * d, 0.0)];
            ui.painter().add(egui::Shape::convex_polygon(pts, if target.is_some() { self.t.text } else { self.t.text_faint }, egui::Stroke::NONE));
            self.autos.push((format!("graphics.prop.{id}.{name}"), r, crate::i18n::t(tip).to_string()));
            if resp.clicked()
                && let (Some(k), Some(it)) = (target, self.it)
            {
                self.actions.push(("playhead.set".into(), json!({"time": crate::panels::effect_controls::timeline_time_of(it, k).0})));
            }
        }
        let r = Rect::from_center_size(pos2(x, row.center().y), vec2(13.0, 13.0));
        let resp =
            ui.interact(r.expand(1.5), egui::Id::unique(("gfxk", self.clip.0, self.layer, id)), Sense::click()).on_hover_text(tl!("Add/Remove Keyframe"));
        let at = r.center();
        let s = 4.7;
        let diamond = vec![at + vec2(0.0, -s), at + vec2(s, 0.0), at + vec2(0.0, s), at + vec2(-s, 0.0)];
        if on_key {
            ui.painter().add(egui::Shape::convex_polygon(diamond, self.t.hot_text, egui::Stroke::NONE));
        } else {
            ui.painter().add(egui::Shape::closed_line(diamond, egui::Stroke::new(1.2, if resp.hovered() { self.t.text } else { self.t.text_dim })));
        }
        self.autos.push((format!("graphics.prop.{id}.keyframe"), r, tl!("Add/Remove Keyframe").to_string()));
        if resp.clicked() {
            self.actions.push(("effects.addKeyframe".into(), json!({"clip": self.clip.0, "effect": self.eidx, "param": id})));
        }
        resp.context_menu(|ui| self.keyframe_menu(ui, id, mt, current));
    }

    /// The interpolation menu on a graphic row's diamond, the same list Effect Controls shows.
    fn keyframe_menu(&mut self, ui: &mut egui::Ui, id: &str, mt: Tick, current: filmcraft_project::Interpolation) {
        use crate::panels::effect_controls::INTERPOLATION_MENU;
        let target = crate::state::KeyframeRef { clip: self.clip.0, effect: self.eidx, param: id.to_string(), mask: None, time: mt };
        let params = json!({"clip": self.clip.0, "effect": self.eidx, "param": id, "mediaTime": mt.0});
        let clear = tl!("Clear");
        let resp = crate::menus::checked_entry(ui, clear, true, None);
        self.autos.push(("graphics.keyframeMenu.clear".into(), resp.rect, clear.to_string()));
        if resp.clicked() {
            self.actions.push(("effects.deleteKeyframe".into(), params.clone()));
            ui.close();
        }
        for group in INTERPOLATION_MENU {
            ui.separator();
            for &(label, key, interpolation) in *group {
                let label = crate::i18n::t(label);
                let resp = crate::menus::checked_entry(ui, label, true, Some(current == interpolation));
                self.autos.push((format!("graphics.keyframeMenu.{key}"), resp.rect, label.to_string()));
                if resp.clicked() {
                    let mut p = params.clone();
                    p["interpolation"] = json!(key);
                    self.actions.push(("effects.setInterpolation".into(), p));
                    ui.close();
                }
            }
        }
        ui.separator();
        let easy = tl!("Easy Ease");
        let resp = crate::menus::checked_entry(ui, easy, true, None);
        self.autos.push(("graphics.keyframeMenu.easyease".into(), resp.rect, easy.to_string()));
        if resp.clicked() {
            self.actions.push(("effects.setInterpolation".into(), json!({"keyframes": [target], "interpolation": "easyease"})));
            ui.close();
        }
    }

    fn stopwatch(&mut self, ui: &mut egui::Ui, row: Rect, id: &str) {
        let animatable = self.e.def().and_then(|d| d.param(id)).is_some_and(|d| d.animatable);
        if !animatable || (self.range.is_some() && char_style_key(id).is_some()) {
            return;
        }
        let animated = self.e.params.get(id).is_some_and(|p| p.is_animated());
        let sw = Rect::from_center_size(pos2(crate::rtl::pick(row.min.x + 8.0, row.max.x - 8.0), row.center().y), vec2(12.0, 12.0));
        let resp = ui.interact(sw.expand(2.0), egui::Id::unique(("gfxsw", self.clip.0, self.layer, id)), Sense::click()).on_hover_text(tl!("Toggle animation"));
        let tint = if animated {
            self.t.accent
        } else if resp.hovered() {
            self.t.text
        } else {
            self.t.text_faint
        };
        icons::paint(ui.painter(), sw, Icon::Stopwatch, tint);
        self.autos.push((format!("graphics.prop.{id}.stopwatch"), sw, "Toggle animation".to_string()));
        if resp.clicked() {
            self.actions.push(("effects.toggleAnimation".into(), json!({"clip": self.clip.0, "effect": self.eidx, "param": id})));
        }
        self.expr_chip(ui, row, id);
        self.keyframe_nav(ui, row, id);
    }

    /// The `=` chip at the end of a row that has a stopwatch: it opens the row's expression line,
    /// where a formula such as `wiggle(2, 30)` turns the keyframed value into the value the row
    /// has at the playhead. A row carrying one shows the chip filled, and a row whose formula does
    /// not run shows the line in red with the message, keeping its keyframed value.
    fn expr_chip(&mut self, ui: &mut egui::Ui, row: Rect, id: &str) {
        let has = self.e.params.get(id).is_some_and(|p| p.expr.is_some());
        let key = (self.clip.0, self.layer, id.to_string());
        let open = expr_open(ui).contains(&key);
        let rect = Rect::from_center_size(pos2(crate::rtl::pick(row.max.x - 11.0, row.min.x + 11.0), row.center().y), vec2(18.0, 16.0));
        let resp = ui.interact(rect, egui::Id::unique(("gfxeq", self.clip.0, self.layer, id)), Sense::click()).on_hover_text(tl!("Expression"));
        let tint = if has || open {
            self.t.accent
        } else if resp.hovered() {
            self.t.text
        } else {
            self.t.text_faint
        };
        if has {
            ui.painter().rect_filled(rect, 3.0, self.t.hover);
        }
        ui.painter().rect_stroke(rect, 3.0, egui::Stroke::new(1.0, tint), egui::StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, "=", egui::FontId::monospace(12.0), tint);
        self.autos.push((format!("graphics.prop.{id}.expr"), rect, tl!("Expression").to_string()));
        if resp.clicked() {
            let mut set = expr_open(ui);
            if !set.remove(&key) {
                set.insert(key.clone());
            }
            ui.data_mut(|d| d.insert_temp(expr_open_id(), set));
        }
        if has || open {
            self.expr_line(ui, id);
        }
    }

    /// The expression line under a row: monospace, left to right even in an Arabic panel (a formula
    /// is code), with the error under it when the formula does not run. The arrow at its end opens
    /// a taller editor for a longer formula. Typing is one undo step; leaving the field closes it.
    fn expr_line(&mut self, ui: &mut egui::Ui, id: &str) {
        let err = self.e.params.get(id).and_then(|p| p.expr_error(self.mt));
        let wide_key = (self.clip.0, self.layer, id.to_string());
        let wide = ui.data(|d| d.get_temp::<(u64, usize, String)>(expr_wide_id())) == Some(wide_key.clone());
        let line = if wide { 58.0 } else { 24.0 };
        let height = if err.is_some() { line + 15.0 } else { line };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let field = Rect::from_min_max(pos2(r.min.x + 14.0, r.min.y + 1.0), pos2(r.max.x - 26.0, r.min.y + line - 2.0));
        let draft_id = egui::Id::unique(("gfxexpr", self.clip.0, self.layer, id));
        let focus_id = egui::Id::unique(("gfxexprfocus", self.clip.0, self.layer, id));
        // the field mirrors the stored formula whenever it does not have the keyboard, so a change
        // made anywhere else (an undo, the engine, another panel) shows up here at once
        let stored = self.e.params.get(id).and_then(|p| p.expr.clone()).unwrap_or_default();
        let was_focused = ui.data(|d| d.get_temp::<bool>(focus_id)).unwrap_or(false);
        let mut text = if was_focused { ui.data(|d| d.get_temp::<String>(draft_id)).unwrap_or_else(|| stored.clone()) } else { stored };
        let red = Color32::from_rgb(255, 128, 128);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let edit = egui::TextEdit::multiline(&mut text)
            .font(egui::FontId::monospace(12.0))
            .desired_width(f32::INFINITY)
            .desired_rows(if wide { 3 } else { 1 })
            .hint_text("time · value · wiggle(2, 30)")
            .text_color(if err.is_some() { red } else { self.t.text });
        let resp = child.add(edit);
        self.autos.push((format!("graphics.prop.{id}.expr.field"), resp.rect, tl!("Expression").to_string()));
        // read the focus before taking the memory lock: asking the context for it inside the
        // closure would lock the same memory again
        let focused = resp.has_focus();
        ui.data_mut(|d| {
            d.insert_temp(draft_id, text.clone());
            d.insert_temp(focus_id, focused);
        });
        if err.is_some() {
            ui.painter().rect_stroke(field, 2.0, egui::Stroke::new(1.0, red), egui::StrokeKind::Inside);
        }
        if let Some(msg) = &err {
            ui.painter().text(
                pos2(crate::rtl::pick(r.min.x + 18.0, r.max.x - 18.0), r.min.y + line - 1.0),
                crate::rtl::pick(Align2::LEFT_TOP, Align2::RIGHT_TOP),
                msg,
                Tokens::ui(11.0),
                red,
            );
        }
        // the arrow: a taller editor for a longer formula
        let arrow = Rect::from_center_size(pos2(r.max.x - 12.0, r.min.y + line * 0.5), vec2(16.0, 16.0));
        let aresp = ui.interact(arrow, egui::Id::unique(("gfxexprwide", self.clip.0, self.layer, id)), Sense::click()).on_hover_text(tl!("Expression Editor"));
        let p2 = ui.painter().clone();
        p2.line_segment([pos2(arrow.min.x + 4.0, arrow.max.y - 4.0), pos2(arrow.max.x - 4.0, arrow.min.y + 4.0)], egui::Stroke::new(1.4, self.t.text_dim));
        p2.line_segment([pos2(arrow.max.x - 8.0, arrow.min.y + 4.0), pos2(arrow.max.x - 4.0, arrow.min.y + 4.0)], egui::Stroke::new(1.4, self.t.text_dim));
        p2.line_segment([pos2(arrow.max.x - 4.0, arrow.min.y + 8.0), pos2(arrow.max.x - 4.0, arrow.min.y + 4.0)], egui::Stroke::new(1.4, self.t.text_dim));
        self.autos.push((format!("graphics.prop.{id}.expr.wide"), arrow, tl!("Expression Editor").to_string()));
        if aresp.clicked() {
            let now = if wide { None } else { Some(wide_key) };
            ui.data_mut(|d| {
                if let Some(k) = now {
                    d.insert_temp(expr_wide_id(), k);
                } else {
                    d.remove_temp::<(u64, usize, String)>(expr_wide_id());
                }
            });
        }
        let value = if text.trim().is_empty() { Value::Null } else { Value::String(text.clone()) };
        let send = |merge: bool, actions: &mut Vec<(String, Value)>| {
            actions.push(("graphics.setExpr".into(), json!({"clip": self.clip.0, "layer": self.layer, "param": id, "expr": value, "merge": merge})));
        };
        if resp.changed() {
            send(true, &mut self.actions);
        }
        // Enter closes the edit as its own undo step; leaving the field on its own changes nothing
        if focused && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            send(false, &mut self.actions);
        }
    }
    /// Draw a labeled hot number for this clip/layer/`id`, register it for automation and emit the changed value through `Ctx::set`; `range` bounds typed and
    /// dragged input.
    fn number(&mut self, ui: &mut egui::Ui, label: &str, field: NumberField<'_>) {
        let NumberField { id, speed, range, decimals: dec, unit } = field;
        let v = self.value(id).as_f64().unwrap_or(0.0);
        let (r, mut vui) = self.row_inset(ui, label, self.nav_inset(id, false));
        let (resp, nv) = crate::widgets::hot_number(
            &mut vui,
            label,
            egui::Id::unique(("gfxp", self.clip.0, self.layer, id)),
            v,
            HotNumberOptions::new(speed, range, dec, unit, &self.t),
        );
        self.auto(id, resp.rect, label);
        self.stopwatch(ui, r, id);
        if let Some(nv) = nv {
            self.set(id, json!(nv));
        }
    }
    /// Draw an inline numeric field without a label row or stopwatch, register it for automation
    /// and emit the edited value through `Ctx::set` when it changes.
    fn number_in(&mut self, vui: &mut egui::Ui, label: &str, field: NumberField<'_>) {
        let NumberField { id, speed, range, decimals, unit } = field;
        let v = self.value(id).as_f64().unwrap_or(0.0);
        let (resp, nv) = crate::widgets::hot_number(
            vui,
            label,
            egui::Id::unique(("gfxp", self.clip.0, self.layer, id)),
            v,
            HotNumberOptions::new(speed, range, decimals, unit, &self.t),
        );
        self.auto(id, resp.rect, id);
        if let Some(nv) = nv {
            self.set(id, json!(nv));
        }
    }
    /// Draw X and Y hot numbers for this clip/layer/`id` with independent ids and ±100,000 bounds, register both and emit both components when either changes.
    fn point(&mut self, ui: &mut egui::Ui, label: &str, id: &str) {
        let v = pv(self.e, id, self.mt).as_vec2().unwrap_or_default();
        let (r, mut vui) = self.row_inset(ui, label, self.nav_inset(id, true));
        self.stopwatch(ui, r, id);
        let (rx, nx) = crate::widgets::hot_number(
            &mut vui,
            &format!("{label} X"),
            egui::Id::unique(("gfxp", self.clip.0, self.layer, id, "x")),
            v.x,
            HotNumberOptions::new(1.0, (-100_000.0, 100_000.0), 1, " X", &self.t),
        );
        vui.add_space(10.0);
        let (ry, ny) = crate::widgets::hot_number(
            &mut vui,
            &format!("{label} Y"),
            egui::Id::unique(("gfxp", self.clip.0, self.layer, id, "y")),
            v.y,
            HotNumberOptions::new(1.0, (-100_000.0, 100_000.0), 1, " Y", &self.t),
        );
        self.auto(&format!("{id}.x"), rx.rect, label);
        self.auto(&format!("{id}.y"), ry.rect, label);
        if nx.is_some() || ny.is_some() {
            self.set(id, json!([nx.unwrap_or(v.x), ny.unwrap_or(v.y)]));
        }
    }
    fn check(&mut self, vui: &mut egui::Ui, id: &str, label: &str) -> bool {
        let mut b = self.value(id).as_bool().unwrap_or(false);
        let r = vui.checkbox(&mut b, label);
        // a box with no text beside it (Fill, Stroke, Background, Shadow: the row's label names it)
        // is still named for a screen reader
        let name = match (label, id) {
            ("", "fill") => tl!("Fill"),
            ("", "stroke") => tl!("Stroke"),
            ("", "stroke2") => tl!("Stroke 2"),
            ("", "background") => tl!("Background"),
            ("", "shadow") => tl!("Shadow"),
            ("", _) => id,
            _ => label,
        };
        let r = crate::widgets::accessible_name(r, name);
        self.auto(id, r.rect, label);
        if r.changed() {
            self.set(id, json!(b));
        }
        b
    }
    fn color(&mut self, vui: &mut egui::Ui, id: &str) {
        let c = self.value(id).as_color().unwrap_or([1.0; 4]);
        let mut c32 = color32(c);
        // gradient stops carry opacity (#3094); the other colours stay opaque (the layer has its own opacity)
        let alpha = if id.starts_with("gradient_") { egui::color_picker::Alpha::OnlyBlend } else { egui::color_picker::Alpha::Opaque };
        let r = egui::color_picker::color_edit_button_srgba(vui, &mut c32, alpha);
        self.auto(id, r.rect, id);
        if r.changed() {
            self.set(id, json!(color_hex(c32.to_srgba_unmultiplied(), alpha != egui::color_picker::Alpha::Opaque)));
        }
    }
    /// Draw a combo box for a choice parameter, register it for automation and emit the selected
    /// index through `Ctx::set` when it changes. An out-of-range current value displays as an
    /// empty selection.
    fn choice(&mut self, vui: &mut egui::Ui, id: &str, label: &str, opts: &[&str], width: f32) {
        let cur = match self.value(id) {
            ParamValue::Choice(c) => c as usize,
            _ => 0,
        };
        let mut sel = cur;
        let r = craft_ui::ComboBox::from_id_salt(("gfxc", self.clip.0, self.layer, id))
            .selected_text(opts.get(cur).map_or("", |o| crate::i18n::t(o)))
            .width(width)
            .show_ui(vui, |ui| {
                for (i, o) in opts.iter().enumerate() {
                    ui.selectable_value(&mut sel, i, crate::i18n::t(o));
                }
            });
        let response = crate::widgets::accessible_name(r.response, label);
        self.auto(id, response.rect, id);
        if sel != cur {
            self.set(id, json!(sel));
        }
    }
}

/// Track Matte: the layer above this one cuts it out, as After Effects' Track Matte menu does.
fn track_matte_row(ui: &mut egui::Ui, app: &mut FilmcraftApp, cx: &mut Ctx<'_>) {
    let t = cx.t;
    if section(ui, app, "Track Matte", &t) {
        let (_, mut vui) = cx.row(ui, tl!("Track Matte"));
        cx.choice(&mut vui, "matte", tl!("Track Matte"), graphic::MATTE_OPTS, 170.0);
    }
}

/// Motion Blur: the switch, and the two numbers that set what it costs. Off by default, and the
/// sample count stays low on purpose: a blurred layer is the only one that pays for it.
fn motion_blur_rows(ui: &mut egui::Ui, app: &mut FilmcraftApp, cx: &mut Ctx<'_>) {
    let t = cx.t;
    if section(ui, app, "Motion Blur", &t) {
        let (_, mut vui) = cx.row(ui, tl!("Motion Blur"));
        cx.check(&mut vui, "motion_blur", "");
        cx.number(ui, tl!("Shutter Angle"), NumberField { id: "shutter_angle", speed: 1.0, range: (0.0, 720.0), decimals: 0, unit: "\u{b0}" });
        cx.number(ui, tl!("Samples"), NumberField { id: "blur_samples", speed: 0.05, range: (2.0, 16.0), decimals: 0, unit: "" });
    }
}

/// The two sections only a shape layer has: what the shape is, and where Trim Paths cuts it.
fn shape_sections(cx: &mut Ctx<'_>, ui: &mut egui::Ui, app: &mut FilmcraftApp) {
    if cx.e.effect != graphic::SHAPE_LAYER {
        return;
    }
    let t = cx.t;
    if section(ui, app, "Shape Contents", &t) {
        shape_contents(cx, ui);
    }
    if section(ui, app, "Trim Paths", &t) {
        trim_paths(cx, ui);
    }
}

/// Shape Contents: what the shape is, its size and offset, and the star's own radii.
fn shape_contents(cx: &mut Ctx<'_>, ui: &mut egui::Ui) {
    let (_, mut vui) = cx.row(ui, tl!("Content"));
    cx.choice(&mut vui, "shape", tl!("Content"), graphic::SHAPE_OPTS, 120.0);
    cx.point(ui, tl!("Size"), "size");
    cx.point(ui, tl!("Position"), "shape_pos");
    cx.number(ui, tl!("Roundness"), NumberField { id: "corner_radius", speed: 0.5, range: (0.0, 10_000.0), decimals: 0, unit: "" });
    // After Effects' Offset Paths: the outline moves along its own normals, in or out
    cx.number(ui, tl!("Offset Paths"), NumberField { id: "offset_paths", speed: 1.0, range: (-1000.0, 1000.0), decimals: 0, unit: "px" });
    // After Effects' Merge Paths: this shape combined with the one above it in the layer list
    let (_, mut vui) = cx.row(ui, tl!("Merge Paths"));
    cx.choice(&mut vui, "merge", tl!("Merge Paths"), graphic::MERGE_OPTS, 120.0);
    let kind = cx.value("shape").as_f64().unwrap_or(0.0);
    if kind == 2.0 {
        cx.number(ui, tl!("Polygon Sides"), NumberField { id: "sides", speed: 0.05, range: (3.0, 64.0), decimals: 0, unit: "" });
    }
    if kind == 4.0 {
        let (_, mut vui) = cx.row(ui, tl!("Star Type"));
        cx.choice(&mut vui, "star_type", tl!("Star Type"), graphic::STAR_OPTS, 120.0);
        cx.number(ui, tl!("Star Points"), NumberField { id: "star_points", speed: 0.05, range: (3.0, 64.0), decimals: 0, unit: "" });
        cx.number(ui, tl!("Inner Radius"), NumberField { id: "star_inner", speed: 0.5, range: (0.0, 10_000.0), decimals: 0, unit: "" });
        cx.number(ui, tl!("Outer Radius"), NumberField { id: "star_outer", speed: 0.5, range: (0.0, 10_000.0), decimals: 0, unit: "" });
        cx.number(ui, tl!("Star Rotation"), NumberField { id: "star_rotation", speed: 0.5, range: (-3600.0, 3600.0), decimals: 1, unit: " \u{b0}" });
    }
}

/// Trim Paths: the two ends and the offset, as percentages of the outline's length.
fn trim_paths(cx: &mut Ctx<'_>, ui: &mut egui::Ui) {
    cx.number(ui, tl!("Trim Start"), NumberField { id: "trim_start", speed: 0.5, range: (-100.0, 200.0), decimals: 1, unit: " %" });
    cx.number(ui, tl!("Trim End"), NumberField { id: "trim_end", speed: 0.5, range: (-100.0, 200.0), decimals: 1, unit: " %" });
    cx.number(ui, tl!("Trim Offset"), NumberField { id: "trim_offset", speed: 0.5, range: (-3600.0, 3600.0), decimals: 1, unit: " \u{b0}" });
}

fn section(ui: &mut egui::Ui, app: &mut FilmcraftApp, name: &str, t: &Tokens) -> bool {
    section_header(ui, app, name, t).0
}

/// A collapsible section's header row: whether the section is open, and the row.
fn section_header(ui: &mut egui::Ui, app: &mut FilmcraftApp, name: &str, t: &Tokens) -> (bool, Rect) {
    ui.add_space(4.0);
    let key = format!("gfx:{name}");
    let open = !app.ui.collapsed_fx.contains(&key);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, t.separator));
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(crate::rtl::pick(r.min.x + 6.0, r.max.x - 6.0), r.center().y), vec2(10.0, 10.0)),
        if open { Icon::ChevronDown } else { crate::rtl::pick(Icon::ChevronRight, Icon::ChevronLeft) },
        t.text_dim,
    );
    ui.painter().text(
        pos2(crate::rtl::pick(r.min.x + 18.0, r.max.x - 18.0), r.center().y),
        crate::rtl::pick(Align2::LEFT_CENTER, Align2::RIGHT_CENTER),
        crate::i18n::t(name),
        Tokens::semibold(13.0),
        t.text,
    );
    app.auto.add(&format!("graphics.section.{}", name.replace(' ', "")), r, name);
    if resp.clicked() {
        if open {
            app.ui.collapsed_fx.push(key);
        } else {
            app.ui.collapsed_fx.retain(|k| *k != key);
        }
    }
    (open, r)
}

/// A small code-drawn alignment glyph (original artwork: bars against an edge line).
fn align_glyph(p: &egui::Painter, r: Rect, how: &str, c: Color32) {
    let s = Stroke::new(1.2, c);
    let (x0, x1, y0, y1) = (r.min.x + 2.0, r.max.x - 2.0, r.min.y + 2.0, r.max.y - 2.0);
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let bar = |a: Pos2, b: Pos2| p.rect_filled(Rect::from_two_pos(a, b), 0.0, c);
    match how {
        "left" => {
            p.line_segment([pos2(x0, y0), pos2(x0, y1)], s);
            bar(pos2(x0 + 2.0, y0 + 2.0), pos2(x1, y0 + 5.0));
            bar(pos2(x0 + 2.0, y1 - 5.0), pos2(cx + 1.0, y1 - 2.0));
        }
        "right" => {
            p.line_segment([pos2(x1, y0), pos2(x1, y1)], s);
            bar(pos2(x0, y0 + 2.0), pos2(x1 - 2.0, y0 + 5.0));
            bar(pos2(cx - 1.0, y1 - 5.0), pos2(x1 - 2.0, y1 - 2.0));
        }
        "hcenter" => {
            p.line_segment([pos2(cx, y0), pos2(cx, y1)], s);
            bar(pos2(x0 + 1.0, y0 + 2.0), pos2(x1 - 1.0, y0 + 5.0));
            bar(pos2(cx - 3.0, y1 - 5.0), pos2(cx + 3.0, y1 - 2.0));
        }
        "top" => {
            p.line_segment([pos2(x0, y0), pos2(x1, y0)], s);
            bar(pos2(x0 + 2.0, y0 + 2.0), pos2(x0 + 5.0, y1));
            bar(pos2(x1 - 5.0, y0 + 2.0), pos2(x1 - 2.0, cy + 1.0));
        }
        "bottom" => {
            p.line_segment([pos2(x0, y1), pos2(x1, y1)], s);
            bar(pos2(x0 + 2.0, y0), pos2(x0 + 5.0, y1 - 2.0));
            bar(pos2(x1 - 5.0, cy - 1.0), pos2(x1 - 2.0, y1 - 2.0));
        }
        "vcenter" => {
            p.line_segment([pos2(x0, cy), pos2(x1, cy)], s);
            bar(pos2(x0 + 2.0, y0 + 1.0), pos2(x0 + 5.0, y1 - 1.0));
            bar(pos2(x1 - 5.0, cy - 3.0), pos2(x1 - 2.0, cy + 3.0));
        }
        "dh" => {
            for x in [x0 + 1.0, cx - 1.5, x1 - 4.0] {
                bar(pos2(x, y0 + 3.0), pos2(x + 3.0, y1 - 3.0));
            }
        }
        "dv" => {
            for y in [y0 + 1.0, cy - 1.5, y1 - 4.0] {
                bar(pos2(x0 + 3.0, y), pos2(x1 - 3.0, y + 3.0));
            }
        }
        // paragraph alignment: four text lines
        a @ ("pl" | "pc" | "pr" | "pj") => {
            for (i, w) in [1.0f32, 0.6, 0.85, 0.5].iter().enumerate() {
                let w = if a == "pj" && i < 3 { 1.0 } else { *w } * (x1 - x0);
                let y = y0 + 1.0 + i as f32 * 3.2;
                let xa = match a {
                    "pc" => cx - w / 2.0,
                    "pr" => x1 - w,
                    _ => x0,
                };
                p.line_segment([pos2(xa, y), pos2(xa + w, y)], s);
            }
        }
        _ => {}
    }
}

fn glyph_button(ui: &mut egui::Ui, how: &str, tip: &str, on: bool, t: &Tokens) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
    if on {
        ui.painter().rect_filled(r, 3.0, Color32::from_rgb(0x4b, 0x4b, 0x4b));
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 3.0, t.hover);
    }
    align_glyph(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 14.0)), how, if resp.hovered() || on { t.text } else { t.text_dim });
    resp.on_hover_text(tip)
}

/// The stroke some letter buttons draw over their letter: slanted for Faux Italic, through it for
/// Strikethrough.
fn letter_button_mark(ui: &egui::Ui, id: &str, r: &egui::Response, on: bool, t: &Tokens) {
    let c = r.rect.center();
    match id {
        "faux_italic" => {
            ui.painter().line_segment([c + vec2(-5.0, 6.0), c + vec2(5.0, -6.0)], Stroke::new(0.8, t.text_faint));
        }
        "strikethrough" => {
            let col = if on || r.hovered() { t.text } else { t.text_dim };
            ui.painter().line_segment([c + vec2(-6.0, 0.5), c + vec2(6.0, 0.5)], Stroke::new(1.0, col));
        }
        _ => {}
    }
}

fn letter_button(ui: &mut egui::Ui, text: &str, tip: &str, on: bool, t: &Tokens, font: egui::FontId) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(26.0, 22.0), Sense::click());
    if on {
        ui.painter().rect_filled(r, 3.0, Color32::from_rgb(0x4b, 0x4b, 0x4b));
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 3.0, t.hover);
    }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, font, if on || resp.hovered() { t.text } else { t.text_dim });
    resp.on_hover_text(tip)
}

/// The graphic editor (Properties panel / Essential Graphics ▸ Edit).
/// The Layers section of the Essential Graphics panel: new-layer buttons, arrange and delete,
/// and the front-first list of the clip's layers.
#[allow(clippy::too_many_arguments)]
fn layers_section(
    app: &mut FilmcraftApp,
    ui: &mut egui::Ui,
    clip: ClipId,
    it: &TrackItem,
    sel: Option<usize>,
    autos: &mut Vec<(String, Rect, String)>,
    actions: &mut Vec<(String, Value)>,
) {
    let t = app.tokens;
    let idx = layer_indices(&it.effects);
    // ---- layers (front first)
    if section(ui, app, "Layers", &t) {
        crate::rtl::row_centered(ui, |ui| {
            ui.add_space(14.0);
            for (label, key, tip, cmd, p) in [
                ("T", "NewTextLayer", tl!("New Text Layer"), "graphics.newText", json!({"clip": clip.0, "text": tl!("New Text")})),
                ("", "NewRectangle", tl!("New Rectangle"), "graphics.newShape", json!({"clip": clip.0, "shape": "rectangle"})),
                ("", "NewEllipse", tl!("New Ellipse"), "graphics.newShape", json!({"clip": clip.0, "shape": "ellipse", "size": [200, 200]})),
            ] {
                let r = letter_button(ui, label, tip, false, &t, Tokens::semibold(13.0));
                if label.is_empty() {
                    let ir = Rect::from_center_size(r.rect.center(), vec2(14.0, 14.0));
                    icons::paint(ui.painter(), ir, if key == "NewRectangle" { Icon::Rectangle } else { Icon::Ellipse }, t.text_dim);
                }
                autos.push((format!("graphics.{key}"), r.rect, tip.into()));
                if r.clicked() {
                    actions.push((cmd.into(), p));
                }
            }
            let tip = tl!("Image to editable shapes (AI)…");
            let r = letter_button(ui, "AI", tip, false, &t, Tokens::semibold(11.0));
            autos.push(("graphics.imageToSvg".into(), r.rect, tip.into()));
            if r.clicked() {
                crate::image_to_svg_ui::open(app, Some(clip.0));
            }
            ui.add_space(8.0);
            if sel.is_some() {
                // group the selected layers: the group takes them in and its transform moves them
                let tip = tl!("Group Layers");
                let (gr, gresp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
                icons::paint(ui.painter(), gr.shrink(4.0), Icon::Folder, if gresp.hovered() { t.text } else { t.text_dim });
                autos.push(("graphics.groupLayers".into(), gr, tip.into()));
                if gresp.on_hover_text(tip).clicked() {
                    actions.push(("graphics.groupLayers".into(), json!({"clip": clip.0})));
                }
            }
            if let Some(l) = sel {
                for (label, tip, to) in [("↑", tl!("Bring Forward"), "forward"), ("↓", tl!("Send Backward"), "backward")] {
                    let r = letter_button(ui, label, tip, false, &t, Tokens::ui(13.0));
                    autos.push((format!("graphics.arrange.{to}"), r.rect, tip.into()));
                    if r.clicked() {
                        actions.push(("graphics.arrangeLayer".into(), json!({"clip": clip.0, "layer": l, "to": to})));
                    }
                }
                let (dr, dresp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
                icons::paint(ui.painter(), dr.shrink(4.0), Icon::Trash, if dresp.hovered() { t.text } else { t.text_dim });
                autos.push(("graphics.deleteLayer".into(), dr, "Delete Layer".into()));
                if dresp.on_hover_text(tl!("Delete Layer")).clicked() {
                    actions.push(("graphics.deleteLayer".into(), json!({"clip": clip.0, "layer": l})));
                }
            }
        });
        for (li, &ei) in idx.iter().enumerate().rev() {
            let e = &it.effects[ei];
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
            let on = sel == Some(li);
            if on {
                ui.painter().rect_filled(r, 2.0, Color32::from_rgb(0x2e, 0x3d, 0x55));
            } else if resp.hovered() {
                ui.painter().rect_filled(r, 2.0, t.hover);
            }
            let nested = e.layer.as_ref().is_some_and(|x| x.parent.is_some());
            let indent = if nested { 14.0 } else { 0.0 };
            let glyph_at = pos2(crate::rtl::pick(r.min.x + 22.0 + indent, r.max.x - 22.0 - indent), r.center().y);
            if graphic::is_group_layer(e) {
                // a group shows a folder, drawn rather than typed: the bundled fonts have no
                // box glyph for it
                icons::paint(ui.painter(), Rect::from_center_size(glyph_at, vec2(13.0, 13.0)), Icon::Folder, t.text_dim);
            } else {
                let kind = if e.effect == graphic::TEXT_LAYER { "T" } else { "◆" };
                ui.painter().text(glyph_at, Align2::CENTER_CENTER, kind, Tokens::semibold(12.0), t.text_dim);
            }
            ui.painter().text(
                pos2(crate::rtl::pick(r.min.x + 38.0 + indent, r.max.x - 38.0 - indent), r.center().y),
                crate::rtl::pick(Align2::LEFT_CENTER, Align2::RIGHT_CENTER),
                layer_display_name(e, li),
                Tokens::ui(12.0),
                t.text,
            );
            // visibility
            let er = Rect::from_center_size(pos2(crate::rtl::pick(r.max.x - 14.0, r.min.x + 14.0), r.center().y), vec2(16.0, 16.0));
            let eresp = ui.interact(er, egui::Id::unique(("gfx-eye", clip.0, li)), Sense::click());
            icons::paint(ui.painter(), er.shrink(2.0), if e.enabled { Icon::Eye } else { Icon::EyeOff }, t.text_dim);
            autos.push((format!("graphics.layers.{li}.visible"), er, "Toggle visibility".into()));
            autos.push((format!("graphics.layers.{li}"), r, layer_display_name(e, li)));
            if eresp.clicked() {
                actions.push(("graphics.set".into(), json!({"clip": clip.0, "layer": li, "props": {"enabled": !e.enabled}})));
            } else if resp.clicked() {
                actions.push(("graphics.selectLayer".into(), json!({"clip": clip.0, "layers": [li]})));
            }
        }
    }
}

/// The Text section header and its wrench: opens the Text Properties dialog and reports
/// whether the section itself is open.
#[allow(clippy::too_many_arguments)]
fn text_section_header(
    ui: &mut egui::Ui,
    app: &mut FilmcraftApp,
    clip: ClipId,
    l: usize,
    e: &EffectInstance,
    mt: Tick,
    autos: &mut Vec<(String, Rect, String)>,
) -> bool {
    let t = app.tokens;
    let (open, head) = section_header(ui, app, "Text", &t);
    // Text Properties: the layer type (point / paragraph) and text styling
    let wr = Rect::from_center_size(pos2(crate::rtl::pick(head.max.x - 16.0, head.min.x + 16.0), head.center().y), vec2(22.0, 22.0));
    let wresp = ui.interact(wr, egui::Id::unique(("gfx-text-props", clip.0, l)), Sense::click());
    icons::paint(ui.painter(), wr.shrink(4.0), Icon::Wrench, if wresp.hovered() { t.text } else { t.text_dim });
    autos.push(("graphics.textProperties".into(), wr, "Text Properties".into()));
    if wresp.on_hover_text(tl!("Text Properties")).clicked() {
        let flag = |id: &str| pv(e, id, mt).as_bool().unwrap_or(false);
        let ligatures = flag("ligatures");
        app.ui.text_props_dialog = Some(TextPropsDialog {
            clip: clip.0,
            layer: l,
            paragraph: pv(e, "box_width", mt).as_f64().unwrap_or(0.0) > 0.0 && !flag("vertical"),
            vertical: flag("vertical"),
            ligatures,
            ligatures_was: ligatures,
        });
    }
    open
}

pub fn properties(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    let t = app.tokens;
    let Some((clip, it)) = selected_graphic(app) else {
        crate::dock::placeholder(ui, rect, &t, tl!("Select a graphic clip, or use the Type tool (T) on the Program monitor"));
        let br = Rect::from_center_size(rect.center() + vec2(0.0, 30.0), vec2(150.0, 26.0));
        let resp = ui.put(br, egui::Button::new(tl!("Create new graphic")));
        app.auto.add("graphics.createNew", br, "Create new graphic");
        if resp.clicked()
            && let Err(e) = app.session.execute("graphics.newText", json!({"text": "New Text"}))
        {
            app.ui.status = e.to_string();
        }
        return;
    };
    let ph = app.session.playhead();
    let mt = it.effect_time_at(ph.clamp(it.start, it.end() - Tick(1)));
    let idx = layer_indices(&it.effects);
    let sel = app.session.state.graphic_layers.first().copied().filter(|l| *l < idx.len());
    let mut actions: Vec<(String, Value)> = Vec::new();
    let mut autos: Vec<(String, Rect, String)> = Vec::new();
    let mut bui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(12.0, 6.0))).id_salt("gfx-props"));
    bui.set_clip_rect(rect);
    egui::ScrollArea::vertical().id_salt("gfx-props-scroll").auto_shrink([false, false]).show(&mut bui, |ui| {
        // header
        let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let lc = app.session.prefs.labels.rgb(it.label);
        ui.painter().rect_filled(
            Rect::from_center_size(pos2(crate::rtl::pick(hr.min.x + 8.0, hr.max.x - 8.0), hr.center().y), vec2(12.0, 12.0)),
            2.0,
            Color32::from_rgb(lc[0], lc[1], lc[2]),
        );
        ui.painter().text(
            pos2(crate::rtl::pick(hr.min.x + 22.0, hr.max.x - 22.0), hr.center().y),
            crate::rtl::pick(Align2::LEFT_CENTER, Align2::RIGHT_CENTER),
            &it.name,
            Tokens::semibold(12.5),
            t.text,
        );
        // ---- layers (front first)
        layers_section(app, ui, clip, &it, sel, &mut autos, &mut actions);
        // ---- template properties (a graphic made from a graphics template)
        if it.graphic.as_ref().is_some_and(|m| m.template.is_some()) && section(ui, app, "Template Properties", &t) {
            crate::panels::graphics_templates::template_controls(app, ui, clip, &it, mt, &mut autos, &mut actions);
        }
        let Some(l) = sel else {
            if section(ui, app, "Responsive Design - Time", &t) {
                crate::panels::graphics_templates::responsive_time(app, ui, clip, &it, &mut autos, &mut actions);
            }
            ui.add_space(12.0);
            ui.label(egui::RichText::new(tl!("Select a layer to edit its properties.")).color(t.text_faint));
            return;
        };
        let e = &it.effects[idx[l]];
        // a Type-tool selection in this layer: character properties apply to the selected characters
        let range = app.ui.gfx_edit.as_ref().filter(|ed| ed.clip == clip.0 && ed.layer == l && ed.caret != ed.anchor).and_then(|ed| {
            let text = match pv(e, "text", mt) {
                ParamValue::Text(s) => s,
                _ => return None,
            };
            let ch = |b: usize| text.get(..b.min(text.len())).map_or(0, |s| s.chars().count());
            Some((ch(ed.caret.min(ed.anchor)), ch(ed.caret.max(ed.anchor))))
        });
        let mut cx = Ctx { clip, layer: l, eidx: idx[l], e, mt, t, actions: Vec::new(), autos: Vec::new(), range, it: Some(&it) };
        // ---- track matte: the layer above this one cuts it out, as After Effects' Track Matte
        track_matte_row(ui, app, &mut cx);
        // ---- motion blur: opt-in per layer, and the sample count stays low on purpose
        motion_blur_rows(ui, app, &mut cx);
        // ---- repeater: the layer drawn again and again, each copy stepped further than the last
        if section(ui, app, "Repeater", &t) {
            cx.number(ui, tl!("Copies"), NumberField { id: "repeater_copies", speed: 1.0, range: (1.0, 200.0), decimals: 0, unit: "" });
            cx.point(ui, tl!("Repeater Offset"), "repeater_offset");
            cx.number(ui, tl!("Repeater Rotation"), NumberField { id: "repeater_rotation", speed: 1.0, range: (-3600.0, 3600.0), decimals: 1, unit: "°" });
            cx.number(ui, tl!("Repeater Scale"), NumberField { id: "repeater_scale", speed: 1.0, range: (0.0, 1000.0), decimals: 0, unit: "%" });
            cx.number(ui, tl!("Repeater Opacity"), NumberField { id: "repeater_opacity", speed: 1.0, range: (0.0, 100.0), decimals: 0, unit: "%" });
        }
        if section(ui, app, "Responsive Design - Position", &t) {
            crate::panels::graphics_templates::responsive_position(app, ui, clip, &it, l, &mut cx.autos, &mut cx.actions);
        }
        // ---- align and transform
        if section(ui, app, "Align and Transform", &t) {
            crate::rtl::row_centered(ui, |ui| {
                ui.add_space(14.0);
                for (how, tip) in [
                    ("left", tl!("Align Left")),
                    ("hcenter", tl!("Align Center Horizontally")),
                    ("right", tl!("Align Right")),
                    ("top", tl!("Align Top")),
                    ("vcenter", tl!("Align Center Vertically")),
                    ("bottom", tl!("Align Bottom")),
                ] {
                    let r = glyph_button(ui, how, tip, false, &t);
                    cx.autos.push((format!("graphics.align.{how}"), r.rect, tip.into()));
                    if r.clicked() {
                        cx.actions.push(("graphics.align".into(), json!({"clip": clip.0, "align": how})));
                    }
                }
                ui.add_space(6.0);
                for (how, axis, tip) in [("dh", "horizontal", tl!("Distribute Horizontally")), ("dv", "vertical", tl!("Distribute Vertically"))] {
                    let r = glyph_button(ui, how, tip, false, &t);
                    cx.autos.push((format!("graphics.distribute.{axis}"), r.rect, tip.into()));
                    if r.clicked() {
                        cx.actions.push(("graphics.distribute".into(), json!({"clip": clip.0, "axis": axis, "layers": (0..idx.len()).collect::<Vec<_>>()})));
                    }
                }
            });
            cx.point(ui, tl!("Position"), "position");
            cx.point(ui, tl!("Anchor point"), "anchor");
            cx.number(ui, tl!("Scale"), NumberField { id: "scale", speed: 0.5, range: (0.0, 100_000.0), decimals: 0, unit: " %" });
            cx.number(ui, tl!("Rotation"), NumberField { id: "rotation", speed: 0.5, range: (-36_000.0, 36_000.0), decimals: 1, unit: " °" });
            cx.number(ui, tl!("Opacity"), NumberField { id: "opacity", speed: 0.5, range: (0.0, 100.0), decimals: 0, unit: " %" });
        }
        // ---- text
        let text_open = e.effect == graphic::TEXT_LAYER && text_section_header(ui, app, clip, l, e, mt, &mut cx.autos);
        if text_open {
            // source text (multi-line), committed as it is typed
            let mut s = match pv(e, "text", mt) {
                ParamValue::Text(s) => s,
                _ => String::new(),
            };
            let before = s.clone();
            crate::rtl::row_centered(ui, |ui| {
                ui.add_space(14.0);
                let r = crate::widgets::accessible_name(
                    ui.add(egui::TextEdit::multiline(&mut s).desired_rows(2).desired_width(ui.available_width() - 8.0).font(Tokens::ui(12.0))),
                    "Source Text",
                );
                cx.autos.push(("graphics.sourceText".into(), r.rect, "Source Text".into()));
            });
            if s != before {
                cx.actions.push(("graphics.setText".into(), json!({"clip": clip.0, "layer": l, "text": s, "merge": true})));
            }
            let family = match cx.value("font") {
                ParamValue::Text(f) => f,
                _ => String::new(),
            };
            let style = match cx.value("font_style") {
                ParamValue::Text(f) => f,
                _ => String::new(),
            };
            let fams = filmcraft_text::picker_families();
            let (_, mut vui) = cx.row(ui, tl!("Font"));
            let r = craft_ui::ComboBox::from_id_salt(("gfx-font", clip.0, l)).selected_text(&family).width(170.0).height(400.0).show_ui(&mut vui, |ui| {
                for (f, _) in &fams {
                    if ui.selectable_label(*f == family, f).clicked() {
                        cx.set("font", json!(f));
                    }
                }
            });
            let response = crate::widgets::accessible_name(r.response, "Font");
            cx.auto("font", response.rect, "Font");
            let styles: Vec<String> = fams.iter().find(|(f, _)| f.eq_ignore_ascii_case(&family)).map(|(_, s)| s.clone()).unwrap_or_default();
            let (_, mut vui) = cx.row(ui, tl!("Font Style"));
            let r = craft_ui::ComboBox::from_id_salt(("gfx-style", clip.0, l)).selected_text(&style).width(170.0).show_ui(&mut vui, |ui| {
                for st in styles.iter().map(String::as_str).chain(["Bold", "Italic", "Bold Italic"]).filter({
                    let mut seen = Vec::new();
                    move |x: &&str| {
                        if seen.contains(x) {
                            false
                        } else {
                            seen.push(*x);
                            true
                        }
                    }
                }) {
                    if ui.selectable_label(st == style, st).clicked() {
                        cx.set("font_style", json!(st));
                    }
                }
            });
            let response = crate::widgets::accessible_name(r.response, "Font Style");
            cx.auto("font_style", response.rect, "Font Style");
            cx.number(ui, tl!("Font Size"), NumberField { id: "size", speed: 0.5, range: (1.0, 2000.0), decimals: 0, unit: "" });
            let align = match pv(e, "align", mt) {
                ParamValue::Choice(c) => c,
                _ => 0,
            };
            let (_, mut vui) = cx.row(ui, tl!("Alignment"));
            for (i, (how, tip)) in
                [("pl", tl!("Left Align Text")), ("pc", tl!("Center Align Text")), ("pr", tl!("Right Align Text")), ("pj", tl!("Justify"))].iter().enumerate()
            {
                let r = glyph_button(&mut vui, how, tip, align == i as u32, &t);
                cx.auto(&format!("align.{i}"), r.rect, tip);
                if r.clicked() {
                    cx.set("align", json!(i));
                }
            }
            cx.number(ui, tl!("Tracking"), NumberField { id: "tracking", speed: 1.0, range: (-1000.0, 10_000.0), decimals: 0, unit: "" });
            cx.number(ui, tl!("Leading"), NumberField { id: "leading", speed: 0.5, range: (-5000.0, 5000.0), decimals: 0, unit: "" });
            cx.number(ui, tl!("Baseline Shift"), NumberField { id: "baseline_shift", speed: 0.5, range: (-5000.0, 5000.0), decimals: 0, unit: "" });
            let vertical = pv(e, "vertical", mt).as_bool().unwrap_or(false);
            let (_, mut vui) = cx.row(ui, tl!("Orientation"));
            let mut value = vertical;
            let response = vui.checkbox(&mut value, tl!("Vertical Text"));
            cx.auto("vertical", response.rect, "Vertical Text");
            if response.changed() {
                cx.set("vertical", json!(value));
            }
            cx.number(ui, tl!("Text Box Width"), NumberField { id: "box_width", speed: 2.0, range: (0.0, 100_000.0), decimals: 0, unit: "" });
            cx.number(ui, tl!("Text Box Height"), NumberField { id: "box_height", speed: 2.0, range: (0.0, 100_000.0), decimals: 0, unit: "" });
            let (_, mut vui) = cx.row(ui, tl!("Style"));
            let caps = cx.caps();
            for (id, label, tip, on, font) in [
                ("faux_bold", "T", tl!("Faux Bold"), cx.flag("faux_bold"), Tokens::semibold(14.0)),
                ("faux_italic", "T", tl!("Faux Italic"), cx.flag("faux_italic"), egui::FontId::new(14.0, egui::FontFamily::Proportional)),
                ("all_caps", "TT", tl!("All Caps"), caps == 1, Tokens::ui(12.0)),
                ("small_caps", "Tt", tl!("Small Caps"), caps == 2, Tokens::ui(12.0)),
                ("underline", "U", tl!("Underline"), cx.flag("underline"), Tokens::ui(13.0)),
                ("strikethrough", "S", tl!("Strikethrough"), cx.flag("strikethrough"), Tokens::ui(13.0)),
            ] {
                let r = letter_button(&mut vui, label, tip, on, &t, font);
                letter_button_mark(&vui, id, &r, on, &t);
                cx.auto(id, r.rect, tip);
                if r.clicked() {
                    match id {
                        "all_caps" => cx.set("caps", json!(if caps == 1 { 0 } else { 1 })),
                        "small_caps" => cx.set("caps", json!(if caps == 2 { 0 } else { 2 })),
                        _ => cx.set(id, json!(!on)),
                    }
                }
            }
            let (_, mut vui) = cx.row(ui, tl!("OpenType"));
            cx.check(&mut vui, "kerning", tl!("Kerning"));
            cx.check(&mut vui, "ligatures", tl!("Ligatures"));
        }
        // ---- text animator: one range over the characters, words or lines, and the look the
        // units inside it take on (every row has a stopwatch, so the range can move)
        if e.effect == graphic::TEXT_LAYER && section(ui, app, "Text Animator", &t) {
            let (_, mut vui) = cx.row(ui, tl!("Animate"));
            cx.choice(&mut vui, "anim_based", tl!("Animate"), graphic::ANIM_BASED_OPTS, 120.0);
            cx.number(ui, tl!("Range Start"), NumberField { id: "anim_start", speed: 0.5, range: (-100.0, 200.0), decimals: 0, unit: " %" });
            cx.number(ui, tl!("Range End"), NumberField { id: "anim_end", speed: 0.5, range: (-100.0, 200.0), decimals: 0, unit: " %" });
            cx.number(ui, tl!("Range Offset"), NumberField { id: "anim_offset", speed: 0.5, range: (-1000.0, 1000.0), decimals: 0, unit: " %" });
            cx.point(ui, tl!("Position"), "anim_position");
            cx.number(ui, tl!("Scale"), NumberField { id: "anim_scale", speed: 0.5, range: (0.0, 10_000.0), decimals: 0, unit: " %" });
            cx.number(ui, tl!("Rotation"), NumberField { id: "anim_rotation", speed: 0.5, range: (-36000.0, 36000.0), decimals: 1, unit: " °" });
            cx.number(ui, tl!("Opacity"), NumberField { id: "anim_opacity", speed: 0.5, range: (0.0, 100.0), decimals: 0, unit: " %" });
        }
        shape_sections(&mut cx, ui, app);
        // ---- appearance
        if section(ui, app, "Appearance", &t) {
            let (_, mut vui) = cx.row(ui, tl!("Fill"));
            let fill_on = cx.check(&mut vui, "fill", "");
            cx.color(&mut vui, "fill_color");
            if fill_on {
                vui.add_space(6.0);
                cx.choice(&mut vui, "fill_kind", tl!("Fill Type"), graphic::FILL_KIND_OPTS, 130.0);
            }
            if e.effect == graphic::SHAPE_LAYER {
                cx.number(ui, tl!("Fill Opacity"), NumberField { id: "fill_opacity", speed: 0.5, range: (0.0, 100.0), decimals: 0, unit: " %" });
            }
            let fill_kind = match pv(e, "fill_kind", mt) {
                ParamValue::Choice(c) => c,
                _ => 0,
            };
            if fill_on && fill_kind == 1 {
                let (_, mut vui) = cx.row(ui, tl!("Gradient"));
                cx.color(&mut vui, "gradient_start");
                cx.color(&mut vui, "gradient_end");
                cx.number(ui, tl!("   Angle"), NumberField { id: "gradient_angle", speed: 0.5, range: (-3600.0, 3600.0), decimals: 0, unit: " °" });
            }
            for (on, col, w, kind, label, width_label, type_label) in [
                ("stroke", "stroke_color", "stroke_width", "stroke_type", tl!("Stroke"), tl!("Stroke Width"), tl!("Stroke Type")),
                ("stroke2", "stroke2_color", "stroke2_width", "stroke2_type", tl!("Stroke 2"), tl!("Stroke 2 Width"), tl!("Stroke 2 Type")),
            ] {
                let (_, mut vui) = cx.row(ui, label);
                cx.check(&mut vui, on, "");
                cx.color(&mut vui, col);
                vui.add_space(6.0);
                cx.number_in(&mut vui, width_label, NumberField { id: w, speed: 0.2, range: (0.0, 1000.0), decimals: 1, unit: "" });
                vui.add_space(6.0);
                cx.choice(&mut vui, kind, type_label, graphic::STROKE_OPTS, 70.0);
            }
            if e.effect == graphic::SHAPE_LAYER {
                let (_, mut vui) = cx.row(ui, tl!("Line Cap"));
                cx.choice(&mut vui, "stroke_cap", tl!("Line Cap"), graphic::CAP_OPTS, 100.0);
                let (_, mut vui) = cx.row(ui, tl!("Line Join"));
                cx.choice(&mut vui, "stroke_join", tl!("Line Join"), graphic::JOIN_OPTS, 100.0);
                cx.number(ui, tl!("Dash Length"), NumberField { id: "dash_len", speed: 0.5, range: (0.0, 10_000.0), decimals: 1, unit: "" });
                cx.number(ui, tl!("Dash Gap"), NumberField { id: "dash_gap", speed: 0.5, range: (0.0, 10_000.0), decimals: 1, unit: "" });
            }
            let (_, mut vui) = cx.row(ui, tl!("Background"));
            let bg = cx.check(&mut vui, "background", "");
            cx.color(&mut vui, "background_color");
            if bg {
                cx.number(ui, tl!("   Opacity"), NumberField { id: "background_opacity", speed: 0.5, range: (0.0, 100.0), decimals: 0, unit: " %" });
                cx.number(ui, tl!("   Size"), NumberField { id: "background_size", speed: 0.5, range: (0.0, 1000.0), decimals: 0, unit: "" });
                cx.number(ui, tl!("   Corner Radius"), NumberField { id: "background_radius", speed: 0.5, range: (0.0, 1000.0), decimals: 0, unit: "" });
            }
            let (_, mut vui) = cx.row(ui, tl!("Shadow"));
            let sh = cx.check(&mut vui, "shadow", "");
            cx.color(&mut vui, "shadow_color");
            if sh {
                cx.number(ui, tl!("   Opacity"), NumberField { id: "shadow_opacity", speed: 0.5, range: (0.0, 100.0), decimals: 0, unit: " %" });
                cx.number(ui, tl!("   Angle"), NumberField { id: "shadow_angle", speed: 0.5, range: (-36_000.0, 36_000.0), decimals: 0, unit: " °" });
                cx.number(ui, tl!("   Distance"), NumberField { id: "shadow_distance", speed: 0.5, range: (0.0, 1000.0), decimals: 0, unit: "" });
                cx.number(ui, tl!("   Size"), NumberField { id: "shadow_size", speed: 0.5, range: (0.0, 1000.0), decimals: 0, unit: "" });
                cx.number(ui, tl!("   Blur"), NumberField { id: "shadow_blur", speed: 0.5, range: (0.0, 1000.0), decimals: 0, unit: "" });
            }
        }
        actions.append(&mut cx.actions);
        autos.append(&mut cx.autos);
    });
    for (id, r, label) in autos {
        app.auto.add(&id, r, &label);
    }
    let (down, press) = ui.ctx().input(|i| (i.pointer.any_down(), i.pointer.press_start_time()));
    let key = egui::Id::unique("gfx-props-drag-step");
    let begun = ui.ctx().data(|d| d.get_temp::<Option<f64>>(key)).flatten();
    let mut wrote = false;
    for (cmd, mut p) in actions {
        // a drag of a property is one undo step: the first change of each press begins a new one,
        // the rest fold into it (like Effect Controls, #201 / #887)
        if matches!(cmd.as_str(), "graphics.set" | "graphics.setCharStyle") && down {
            p["merge"] = json!(true);
            p["begin"] = json!(begun != press);
            wrote = true;
        }
        if let Err(e) = app.session.execute(&cmd, p) {
            app.ui.status = e.to_string();
        }
    }
    if down && (wrote || begun.is_some()) {
        ui.ctx().data_mut(|d| d.insert_temp(key, press));
    } else if !down {
        ui.ctx().data_mut(|d| d.remove::<Option<f64>>(key));
    }
}

/// Text Properties (the wrench in the Text section): Text Layer Type and Text Styling.
pub fn dialogs(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let Some(mut d) = app.ui.text_props_dialog.clone() else { return };
    let mut elems: Vec<(String, Rect, &str)> = Vec::new();
    let mut close = crate::widgets::escape_closes(ctx);
    let mut ok = false;
    let name = |paragraph: bool| if paragraph { tl!("Paragraph Text") } else { tl!("Point Text") };
    let id = egui::Id::unique("gfx-text-properties");
    egui::Window::new(tl!("Text Properties")).id(id).collapsible(false).resizable(false).centered(ctx).show(ctx, |ui| {
        ui.label(tl!("Text Layer Type"));
        let r = craft_ui::ComboBox::from_id_salt("gfx-text-type").selected_text(name(d.paragraph)).width(190.0).show_ui(ui, |ui| {
            for paragraph in [false, true] {
                // vertical text has no box to wrap in
                let r = ui.add_enabled_ui(!(paragraph && d.vertical), |ui| ui.selectable_label(d.paragraph == paragraph, name(paragraph))).inner;
                elems.push((format!("graphics.textProperties.type.{}", if paragraph { "paragraph" } else { "point" }), r.rect, name(paragraph)));
                if r.clicked() {
                    d.paragraph = paragraph;
                }
            }
        });
        elems.push(("graphics.textProperties.type".into(), r.response.rect, "Text Layer Type"));
        ui.add_space(6.0);
        ui.label(tl!("Text Styling"));
        let r = ui.checkbox(&mut d.ligatures, tl!("Ligatures"));
        elems.push(("graphics.textProperties.ligatures".into(), r.rect, "Ligatures"));
        ui.add_space(6.0);
        crate::rtl::row_centered(ui, |ui| {
            let r = ui.button(tl!("Cancel"));
            elems.push(("graphics.textProperties.cancel".into(), r.rect, "Cancel"));
            close |= r.clicked();
            let r = ui.button(tl!("OK"));
            elems.push(("graphics.textProperties.ok".into(), r.rect, "OK"));
            ok |= r.clicked();
        });
    });
    for (id, r, l) in elems {
        app.auto.add(&id, r, l);
    }
    if ok {
        let target = json!({"clip": d.clip, "layer": d.layer});
        let mut run = |cmd: &str, extra: Value| {
            let mut p = target.clone();
            if let (Some(p), Some(x)) = (p.as_object_mut(), extra.as_object()) {
                p.extend(x.clone());
            }
            if let Err(e) = app.session.execute(cmd, p) {
                app.ui.status = e.to_string();
            }
        };
        // a layer already of that type is left alone (no undo step)
        run("graphics.setTextType", json!({"type": if d.paragraph { "paragraph" } else { "point" }}));
        if d.ligatures != d.ligatures_was {
            run("graphics.set", json!({"props": {"ligatures": d.ligatures}}));
        }
        // the text being typed into may have been rewritten
        app.ui.gfx_edit = None;
    }
    app.ui.text_props_dialog = if ok || close { None } else { Some(d) };
}

#[cfg(test)]
mod tests {
    use filmcraft_project::graphic_design::{CharStyle, LayerExtra, apply_char_style};

    use super::*;

    /// With text selected, the Properties controls show the selected characters' own style, not the
    /// layer's (which an edit with a selection leaves unchanged), so the Fill colour and the RGB
    /// fields follow the change (#1996).
    #[test]
    fn controls_read_the_selected_characters_style() {
        let mut e = graphic::new_text_layer("Night Drive", Vec2::new(100.0, 100.0), 72.0);
        let (layer_fill, layer_size) = (pv(&e, "fill_color", Tick(0)).as_color(), pv(&e, "size", Tick(0)).as_f64());
        assert!(layer_fill.is_some_and(|c| c != [1.0, 0.0, 0.0, 1.0]) && layer_size == Some(72.0), "{layer_fill:?} {layer_size:?}");
        let red = CharStyle {
            fill: Some([1.0, 0.0, 0.0, 1.0]),
            size: Some(120.0),
            faux_bold: Some(true),
            underline: Some(true),
            caps: Some(1),
            ..Default::default()
        };
        e.layer = Some(Box::new(LayerExtra { runs: apply_char_style(&[], 11, 6, 11, &red), ..Default::default() }));
        let cx = |range| Ctx {
            clip: ClipId(1),
            layer: 0,
            eidx: 0,
            e: &e,
            mt: Tick(0),
            t: Tokens::for_kind(crate::theme::ThemeKind::Dark),
            actions: Vec::new(),
            autos: Vec::new(),
            range,
            it: None,
        };
        // "Drive" selected: its own colour, size and bold
        let sel = cx(Some((6, 11)));
        assert_eq!(sel.value("fill_color").as_color(), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(sel.value("size").as_f64(), Some(120.0));
        assert_eq!(sel.value("faux_bold").as_bool(), Some(true));
        // the Style row's buttons: T (bold), U and TT on, T (italic) and Tt off
        assert!(sel.flag("faux_bold") && sel.flag("underline") && !sel.flag("faux_italic"));
        assert_eq!(sel.caps(), 1);
        // a property the selection doesn't override, and the layer's position: the layer's values
        assert_eq!(sel.value("tracking").as_f64(), Some(0.0));
        assert_eq!(sel.value("position").as_vec2(), Some(Vec2::new(100.0, 100.0)));
        // "Night" selected, or nothing: the layer's colour and size
        for c in [cx(Some((0, 5))), cx(None)] {
            assert_eq!(c.value("fill_color").as_color(), layer_fill);
            assert_eq!(c.value("size").as_f64(), layer_size);
            assert!(!c.flag("faux_bold") && !c.flag("underline"));
            assert_eq!(c.caps(), 0);
        }
    }

    #[test]
    fn stroke_controls_write_and_read_the_selected_characters() {
        let mut e = graphic::new_text_layer("1234", Vec2::new(100.0, 100.0), 72.0);
        let mut cx = Ctx {
            clip: ClipId(1),
            layer: 0,
            eidx: 0,
            e: &e,
            mt: Tick(0),
            t: Tokens::for_kind(crate::theme::ThemeKind::Dark),
            actions: Vec::new(),
            autos: Vec::new(),
            range: Some((0, 2)),
            it: None,
        };
        for (id, key, value) in [
            ("stroke_color", "strokeColor", json!("#ff0000")),
            ("stroke2_color", "stroke2Color", json!("#00ff00")),
            ("stroke", "stroke", json!(false)),
            ("stroke_width", "strokeWidth", json!(24.0)),
            ("stroke_type", "strokeType", json!(1)),
            ("stroke2", "stroke2", json!(true)),
            ("stroke2_width", "stroke2Width", json!(48.0)),
            ("stroke2_type", "stroke2Type", json!(2)),
        ] {
            cx.set(id, value.clone());
            assert_eq!(
                cx.actions.last(),
                Some(&(
                    "graphics.setCharStyle".into(),
                    json!({
                        "clip": 1, "layer": 0, "start": 0, "end": 2, "style": {key: value}
                    })
                ))
            );
        }
        cx.range = None;
        cx.set("stroke_color", json!("#0000ff"));
        assert_eq!(cx.actions.last(), Some(&("graphics.set".into(), json!({"clip": 1, "layer": 0, "props": {"stroke_color": "#0000ff"}}))));
        drop(cx);
        let red = serde_json::from_value(json!({"strokeColor": [1.0, 0.0, 0.0, 1.0], "stroke2Color": [0.0, 1.0, 0.0, 1.0],
            "stroke": false, "strokeWidth": 24.0, "strokeType": 1, "stroke2": true, "stroke2Width": 48.0, "stroke2Type": 2}))
        .unwrap();
        e.layer = Some(Box::new(LayerExtra { runs: apply_char_style(&[], 4, 0, 2, &red), ..Default::default() }));
        for range in [Some((0, 2)), Some((2, 4)), None] {
            let cx = Ctx {
                clip: ClipId(1),
                layer: 0,
                eidx: 0,
                e: &e,
                mt: Tick(0),
                t: Tokens::for_kind(crate::theme::ThemeKind::Dark),
                actions: Vec::new(),
                autos: Vec::new(),
                range,
                it: None,
            };
            for (id, colour) in [("stroke_color", [1.0, 0.0, 0.0, 1.0]), ("stroke2_color", [0.0, 1.0, 0.0, 1.0])] {
                let expected = if range == Some((0, 2)) { Some(colour) } else { pv(&e, id, Tick(0)).as_color() };
                assert_eq!(cx.value(id).as_color(), expected, "{id} {range:?}");
            }
            for (id, own) in [
                ("stroke", ParamValue::Bool(false)),
                ("stroke_width", ParamValue::Float(24.0)),
                ("stroke_type", ParamValue::Choice(1)),
                ("stroke2", ParamValue::Bool(true)),
                ("stroke2_width", ParamValue::Float(48.0)),
                ("stroke2_type", ParamValue::Choice(2)),
            ] {
                assert_eq!(cx.value(id), if range == Some((0, 2)) { own } else { pv(&e, id, Tick(0)) }, "{id} {range:?}");
            }
        }
    }

    #[test]
    fn colour_hex_carries_alpha_only_when_asked_and_not_opaque() {
        assert_eq!(color_hex([255, 0, 16, 128], true), "#ff001080");
        assert_eq!(color_hex([255, 0, 16, 255], true), "#ff0010");
        assert_eq!(color_hex([255, 0, 16, 128], false), "#ff0010");
        // what the control writes parses back to the same half-transparent stop
        let c = filmcraft_color::parse_hex(&color_hex([255, 0, 0, 128], true)).unwrap_or_default();
        assert!((c[3] - 128.0 / 255.0).abs() < 1e-6 && c[0] == 1.0);
    }
}
