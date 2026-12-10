//! The sequence's 3D camera, and the per-clip side of it.
//!
//! | Id | Menu | Notes |
//! |---|---|---|
//! | `sequence.camera` | Sequence ▸ 3D Camera | read it, or set its enabled flag, position, rotation and zoom |
//! | `sequence.camera.reset` | Sequence ▸ 3D Camera ▸ Reset Camera | back to the default lens and position, staying on |
//! | `clip.set3D` | Clip ▸ 3D Layer | put clips in the scene and set their depth |
//!
//! Every camera value is a [`Param`](filmcraft_project::Param), so `keyframe: true` writes one at
//! `time` (the playhead by default) exactly as `effects.setParam` does for an effect parameter.
//! A clip joins the camera through its Motion effect: `clip.set3D` writes Motion's `three_d` and
//! `depth`, which is also where `effects.setParam` reaches them.

use serde_json::{Value, json};

use filmcraft_project::{Param, ParamValue};

use crate::commands::{CommandSpec, bad, bool_p, f64_p, has_selection, has_seq, time_p};
use crate::{EngineError, Result, Session};

type Run = fn(&mut Session, &Value) -> Result<Value>;
type Enabled = fn(&Session) -> std::result::Result<(), String>;

fn spec(id: &'static str, label: &'static str, menu: &'static [&'static str], params: &'static str, enabled: Enabled, run: Run) -> CommandSpec {
    CommandSpec { id, label, menu, shortcut: None, params, enabled, run, journal: true, named: crate::commands::NamedKeys::NONE }
}

pub(crate) fn commands() -> Vec<CommandSpec> {
    vec![
        spec(
            "sequence.camera",
            "3D Camera",
            &["Sequence"],
            r#"{"enabled":bool?,"position":[x,y,z]? (output px),"rotation":[x,y]? (degrees),"zoom":num? (focal length in output px),"keyframe":bool?,"time":ticks?}"#,
            has_seq,
            camera,
        ),
        spec("sequence.camera.reset", "Reset Camera", &["Sequence", "3D Camera"], "{}", has_seq, reset),
        spec(
            "clip.set3D",
            "3D Layer",
            &["Clip"],
            r#"{"clips":[id]?,"threeD":bool?,"depth":num? (output px, + is farther from the camera)}"#,
            has_selection,
            set_3d,
        ),
    ]
}

fn number(p: &Param) -> Value {
    json!(match &p.value {
        ParamValue::Float(v) => *v,
        _ => 0.0,
    })
}

/// The camera as the panel and the CLI read it.
fn camera_json(s: &Session) -> Result<Value> {
    let seq = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let c = &seq.camera;
    Ok(json!({
        "enabled": c.enabled,
        "position": {"x": number(&c.position[0]), "y": number(&c.position[1]), "z": number(&c.position[2])},
        "rotation": {"x": number(&c.rotation[0]), "y": number(&c.rotation[1])},
        "zoom": number(&c.zoom),
        "keyframes": {
            "positionX": c.position[0].keyframes.len(),
            "positionY": c.position[1].keyframes.len(),
            "positionZ": c.position[2].keyframes.len(),
            "rotationX": c.rotation[0].keyframes.len(),
            "rotationY": c.rotation[1].keyframes.len(),
            "zoom": c.zoom.keyframes.len(),
        },
    }))
}

/// Read the camera, or set any of its values. `keyframe` writes one at `time` instead of changing
/// the static value.
fn camera(s: &mut Session, p: &Value) -> Result<Value> {
    let touches = ["enabled", "position", "rotation", "zoom"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null()));
    if !touches {
        return camera_json(s);
    }
    let keyframe = bool_p(p, "keyframe").unwrap_or(false);
    let at = time_p(s, p, "").unwrap_or_else(|| s.playhead());
    let position = p.get("position").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<_>>());
    let rotation = p.get("rotation").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<_>>());
    let zoom = f64_p(p, "zoom");
    let enabled = bool_p(p, "enabled");
    if position.as_ref().is_some_and(|v| v.len() != 3) {
        return Err(bad("sequence.camera", "`position` takes three numbers, x, y and z"));
    }
    if rotation.as_ref().is_some_and(|v| v.len() != 2) {
        return Err(bad("sequence.camera", "`rotation` takes two numbers, x and y"));
    }
    if let Some(z) = zoom
        && !(1.0..=1_000_000.0).contains(&z)
    {
        return Err(bad("sequence.camera", "`zoom` is a focal length in output pixels, from 1 to 1000000"));
    }
    s.edit_sequence_as("Change 3D Camera", None, |q, _, _| {
        if let Some(on) = enabled {
            q.camera.enabled = on;
        }
        let set = |param: &mut Param, v: f64| {
            if keyframe {
                param.put_keyframe(at, ParamValue::Float(v));
            } else {
                param.value = ParamValue::Float(v);
            }
        };
        if let Some(v) = &position {
            for (i, x) in v.iter().enumerate() {
                set(&mut q.camera.position[i], *x);
            }
        }
        if let Some(v) = &rotation {
            for (i, x) in v.iter().enumerate() {
                set(&mut q.camera.rotation[i], *x);
            }
        }
        if let Some(z) = zoom {
            set(&mut q.camera.zoom, z);
        }
        Ok(json!({"enabled": q.camera.enabled, "keyframe": keyframe, "time": at.0}))
    })
}

fn reset(s: &mut Session, _p: &Value) -> Result<Value> {
    s.edit_sequence_as("Reset 3D Camera", None, |q, _, _| {
        q.camera.reset();
        Ok(json!({"enabled": q.camera.enabled, "reset": true}))
    })
}

/// Put the given clips (the selection by default) in the scene, and set their depth.
fn set_3d(s: &mut Session, p: &Value) -> Result<Value> {
    let clips: Vec<u64> = match p.get("clips") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_u64).collect(),
        Some(_) => return Err(bad("clip.set3D", "`clips` is a list of clip ids")),
        None => s.state.selection.iter().map(|c| c.0).collect(),
    };
    if clips.is_empty() {
        return Err(bad("clip.set3D", "select a clip first"));
    }
    let three_d = bool_p(p, "threeD");
    let depth = f64_p(p, "depth");
    if three_d.is_none() && depth.is_none() {
        return Err(bad("clip.set3D", "give `threeD` or `depth`"));
    }
    let mut done = Vec::new();
    for c in clips {
        let id = filmcraft_project::ClipId(c);
        s.edit_sequence_as("3D Layer", None, |q, _, _| {
            let (_, it) = q.find_item_mut(id).ok_or(filmcraft_edit::EditError::NoItem(id))?;
            let m = it.effects.iter_mut().find(|e| e.effect == "motion").ok_or_else(|| bad("clip.set3D", "the clip has no Motion effect"))?;
            m.enabled = true;
            if let Some(on) = three_d {
                m.params.entry("three_d".into()).or_insert_with(|| Param::new(ParamValue::Bool(false))).value = ParamValue::Bool(on);
            }
            if let Some(d) = depth {
                m.params.entry("depth".into()).or_insert_with(|| Param::new(ParamValue::Float(0.0))).value = ParamValue::Float(d);
            }
            Ok(json!({"clip": c}))
        })?;
        done.push(c);
    }
    Ok(json!({"clips": done, "threeD": three_d, "depth": depth}))
}
