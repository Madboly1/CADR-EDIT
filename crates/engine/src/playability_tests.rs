//! The proxy-candidate rule: a measurement decides, and a source no bigger than the sequence is
//! never a candidate however slow the machine is.

use filmcraft_media::DemoScene;
use serde_json::json;

use crate::media_test_util::{make_movie, session_with, tmp_dir};
use crate::playability::{Budget, candidates};

#[test]
fn a_slow_machine_makes_a_bigger_source_a_candidate() {
    let root = tmp_dir("playability-slow");
    let a = root.join("a.mov");
    make_movie(&a, DemoScene::OceanSunset, 320, 180, 12);
    let (mut s, items, seq) = session_with(&[&a]);
    // A sequence smaller than the source, so the file is bigger than the sequence needs.
    {
        let mut p = (*s.project).clone();
        let q = p.sequence_mut(seq).unwrap();
        q.settings.width = 160;
        q.settings.height = 90;
        s.project = std::sync::Arc::new(p);
    }
    let budget = Budget::of(&s.project, seq).unwrap().measured(200.0);
    let c = candidates(&s.project, seq, budget);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0].item, items[0]);
    assert!(c[0].frames > 0, "{c:?}");
}

#[test]
fn a_machine_that_keeps_up_and_a_source_that_already_fits_are_left_alone() {
    let root = tmp_dir("playability-fast");
    let a = root.join("a.mov");
    make_movie(&a, DemoScene::OceanSunset, 320, 180, 12);
    let (s, _, seq) = session_with(&[&a]);
    // The session's sequence is the clip's own size, so no proxy could make it smaller.
    let budget = Budget::of(&s.project, seq).unwrap().measured(500.0);
    assert!(candidates(&s.project, seq, budget).is_empty());
    // And a machine that keeps up needs no proxy even when the source is oversized.
    let mut p = (*s.project).clone();
    let q = p.sequence_mut(seq).unwrap();
    q.settings.width = 160;
    q.settings.height = 90;
    let budget = Budget::of(&p, seq).unwrap().measured(5.0);
    assert!(candidates(&p, seq, budget).is_empty());
}

#[test]
fn make_playable_here_proxies_what_misses_the_budget_and_turns_proxies_on() {
    let root = tmp_dir("playability-here");
    let a = root.join("a.mov");
    make_movie(&a, DemoScene::OceanSunset, 320, 180, 12);
    let (mut s, items, seq) = session_with(&[&a]);
    {
        let mut p = (*s.project).clone();
        let q = p.sequence_mut(seq).unwrap();
        q.settings.width = 160;
        q.settings.height = 90;
        s.project = std::sync::Arc::new(p);
    }
    let r = s.execute("media.makePlayableHere", json!({"measuredMs": 200.0, "wait": true})).unwrap();
    assert_eq!(r["proxied"], 1, "{r}");
    assert_eq!(r["enabled"], true, "{r}");
    let m = s.project.item(items[0]).unwrap().as_media().unwrap();
    assert!(m.proxy.is_some(), "no proxy attached: {r}");
}
