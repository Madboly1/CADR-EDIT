//! Parenting: a clip that follows another clip's transform.
//!
//! | Id | Menu | Notes |
//! |---|---|---|
//! | `clip.setParent` | Clip ▸ Parent | set or clear the clip this one follows |
//!
//! The parent is a plain field on the clip ([`filmcraft_project::TrackItem::parent`]), so the
//! project view reports it and old projects open unchanged. The render composes it: a clip's own
//! Motion transform has its parent's applied on top, and the parent's is its Motion away from rest,
//! so parenting a clip never moves it and from then on it goes where the parent goes. Chains are
//! allowed; a loop is refused here and would stop at the first clip it met anyway.

use serde_json::{Value, json};

use filmcraft_project::ClipId;

use crate::commands::{CommandSpec, bad, has_selection};
use crate::{EngineError, Result, Session};

type Run = fn(&mut Session, &Value) -> Result<Value>;
type Enabled = fn(&Session) -> std::result::Result<(), String>;

fn spec(id: &'static str, label: &'static str, menu: &'static [&'static str], params: &'static str, enabled: Enabled, run: Run) -> CommandSpec {
    CommandSpec { id, label, menu, params, shortcut: None, enabled, run, journal: true, named: crate::commands::NamedKeys::NONE }
}

pub(crate) fn commands() -> Vec<CommandSpec> {
    vec![spec(
        "clip.setParent",
        "Parent",
        &["Clip"],
        r#"{"clip":id?,"clips":[id]?,"parent":id|null} (null clears it)"#,
        has_selection,
        set_parent,
    )]
}

/// Whether `candidate` already follows `clip`, directly or through a chain: parenting to it would
/// close a loop.
pub fn leads_back_to(seq: &filmcraft_project::Sequence, candidate: u64, clip: u64) -> bool {
    let mut cur = Some(candidate);
    let mut guard = 0;
    while let Some(id) = cur {
        if id == clip {
            return true;
        }
        guard += 1;
        if guard > 64 {
            return true;
        }
        cur = seq.find_item(ClipId(id)).and_then(|(_, it)| it.parent);
    }
    false
}

fn set_parent(s: &mut Session, p: &Value) -> Result<Value> {
    let clips: Vec<u64> = match p.get("clips") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_u64).collect(),
        Some(_) => return Err(bad("clip.setParent", "`clips` is a list of clip ids")),
        None => match p.get("clip").and_then(Value::as_u64) {
            Some(c) => vec![c],
            None => s.state.selection.iter().map(|c| c.0).collect(),
        },
    };
    if clips.is_empty() {
        return Err(bad("clip.setParent", "select a clip first"));
    }
    let parent = match p.get("parent") {
        Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad("clip.setParent", "`parent` is a clip id, or null to clear it"))?),
        None => return Err(bad("clip.setParent", "give `parent`: a clip id, or null to clear it")),
    };
    if let Some(pid) = parent
        && clips.contains(&pid)
    {
        return Err(bad("clip.setParent", "a clip cannot be its own parent"));
    }
    let seq = s.active_sequence().ok_or(EngineError::NoSequence)?.clone();
    if let Some(pid) = parent {
        if seq.find_item(ClipId(pid)).is_none() {
            return Err(bad("clip.setParent", "no clip with that id on this sequence"));
        }
        for c in &clips {
            if leads_back_to(&seq, pid, *c) {
                return Err(bad("clip.setParent", "that parent already follows this clip, so it would loop"));
            }
        }
    }
    let t = s.playhead();
    let mut done = Vec::new();
    for c in clips {
        s.edit_sequence_as("Parent", None, |q, _, _| {
            // No jump: the clip keeps the picture it had, so its Position moves back through the
            // transform it is about to inherit (the identity when the parent is at rest).
            let probe = q.find_item(ClipId(c)).map(|(_, it)| {
                let mut probe = it.clone();
                probe.parent = parent;
                probe
            });
            let inv = probe.as_ref().and_then(|probe| filmcraft_render::parent_transform(q, probe, t).inverse());
            let (_, it) = q.find_item_mut(ClipId(c)).ok_or(filmcraft_edit::EditError::NoItem(ClipId(c)))?;
            it.parent = parent;
            if let Some(inv) = inv
                && let Some(m) = it.effects.iter_mut().find(|e| e.effect == "motion")
                && let Some(p) = m.params.get_mut("position")
            {
                let shift = |v: &mut filmcraft_project::ParamValue| {
                    if let filmcraft_project::ParamValue::Vec2(x) = v {
                        *x = inv.apply(*x);
                    }
                };
                shift(&mut p.value);
                for k in &mut p.keyframes {
                    shift(&mut k.value);
                }
            }
            Ok(json!({"clip": c}))
        })?;
        done.push(c);
    }
    Ok(json!({"clips": done, "parent": parent}))
}
