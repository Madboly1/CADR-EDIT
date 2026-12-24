//! The proxy-candidate rule: a measurement decides, a source smaller than the sequence is never a
//! candidate, and a source the sequence's own size is one when the machine misses the budget.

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
fn a_machine_that_keeps_up_is_left_alone() {
    let root = tmp_dir("playability-fast");
    let a = root.join("a.mov");
    make_movie(&a, DemoScene::OceanSunset, 320, 180, 12);
    let (s, _, seq) = session_with(&[&a]);
    // The session's sequence is the clip's own size and the machine keeps up: nothing to do.
    let budget = Budget::of(&s.project, seq).unwrap().measured(5.0);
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

#[test]
fn a_source_the_sequence_own_size_is_a_candidate_when_the_machine_misses_the_budget() {
    let root = tmp_dir("playability-same-size");
    let a = root.join("a.mov");
    make_movie(&a, DemoScene::OceanSunset, 320, 180, 12);
    let (s, items, seq) = session_with(&[&a]);
    // The sequence is the clip's own size: there is no downscale to save, but a proxy still skips
    // decoding the full frame, which is what a machine with no usable GPU cannot afford.
    let budget = Budget::of(&s.project, seq).unwrap().measured(200.0);
    let c = candidates(&s.project, seq, budget);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0].item, items[0]);
}

#[test]
fn a_source_smaller_than_the_sequence_is_never_a_candidate() {
    let root = tmp_dir("playability-small-source");
    let a = root.join("a.mov");
    make_movie(&a, DemoScene::OceanSunset, 320, 180, 12);
    let (mut s, _, seq) = session_with(&[&a]);
    {
        let mut p = (*s.project).clone();
        let q = p.sequence_mut(seq).unwrap();
        q.settings.width = 640;
        q.settings.height = 360;
        s.project = std::sync::Arc::new(p);
    }
    // A slow machine cannot make a 320x180 source into a proxy worth having for a 640x360
    // sequence: upscaling a smaller copy buys nothing at all.
    let budget = Budget::of(&s.project, seq).unwrap().measured(200.0);
    assert!(candidates(&s.project, seq, budget).is_empty());
}

#[test]
fn decode_cost_of_a_4k_file_source() {
    use filmcraft_media::FrameRequest;
    let root = tmp_dir("decode-4k");
    let a = root.join("a.mp4");
    make_movie(&a, DemoScene::Plasma, 3840, 2160, 2);
    // Through the app's own import path: the media layer needs the container readers the engine
    // registers, so opening the file's bytes directly never sees an MP4 at all. The first version
    // of this test did that and died on "unrecognised format" before it measured anything.
    let (s, items, _) = session_with(&[&a]);
    let src = s.source(items[0]).expect("the imported 4K file has a source");
    let info = src.info();
    let v = info.video.as_ref().unwrap();
    let rate = v.frame_rate;
    println!("file source {}x{}", v.width, v.height);
    for scale in [1.0f32, 0.5] {
        let t = std::time::Instant::now();
        let mut dims = (0, 0);
        for i in 0..2 {
            let f = src.video_frame(FrameRequest { time: rate.tick_of(i), scale }).unwrap();
            dims = (f.width, f.height);
            std::hint::black_box(&f);
        }
        println!("decode at scale {scale}: {:.1} ms/frame, frame handed back {}x{}", t.elapsed().as_secs_f64() * 1000.0 / 2.0, dims.0, dims.1);
    }
}

/// Seed the automatic build as if the app had been quiet since `secs` ago.
fn quiet_since(s: &mut crate::Session, secs: f64) {
    let mut a = s.auto_proxy.lock().unwrap_or_else(|e| e.into_inner());
    a.quiet = Some(web_time::Instant::now() - std::time::Duration::from_secs_f64(secs));
}

#[test]
fn the_automatic_build_waits_for_a_quiet_app_and_starts_one_job() {
    let root = tmp_dir("auto-proxies");
    let a = root.join("a.mov");
    make_movie(&a, DemoScene::OceanSunset, 320, 180, 12);
    let (mut s, items, _seq) = session_with(&[&a]);
    s.prefs.media.auto_proxies = "auto".into();
    s.measured_frame_ms = Some(200.0);
    assert_eq!(s.auto_proxies(true), None, "a busy app got a proxy build");
    assert!(s.project.item(items[0]).unwrap().as_media().unwrap().proxy.is_none());
    // Quiet for a moment: the same-size source is a candidate now, so one job starts.
    quiet_since(&mut s, 5.0);
    let job = s.auto_proxies(false).expect("no build started on a quiet app");
    assert!(s.jobs.iter().any(|j| j.id == job), "job {job} is not in the session");
}

#[test]
fn the_automatic_build_stays_off_after_a_failure() {
    let root = tmp_dir("auto-proxies-failed");
    let a = root.join("a.mov");
    make_movie(&a, DemoScene::OceanSunset, 320, 180, 12);
    let (mut s, _, _) = session_with(&[&a]);
    s.prefs.media.auto_proxies = "auto".into();
    s.measured_frame_ms = Some(200.0);
    {
        let mut st = s.auto_proxy.lock().unwrap_or_else(|e| e.into_inner());
        st.failed = true;
    }
    quiet_since(&mut s, 5.0);
    assert_eq!(s.auto_proxies(false), None, "a failed build was tried again");
}

#[test]
fn the_offer_counts_the_items_a_proxy_would_cover() {
    let root = tmp_dir("proxy-offer");
    let a = root.join("a.mov");
    make_movie(&a, DemoScene::OceanSunset, 320, 180, 12);
    let (mut s, _, _) = session_with(&[&a]);
    // A machine that keeps up is offered nothing at all.
    s.measured_frame_ms = Some(5.0);
    let o = crate::playability::offer(&s);
    assert_eq!(o["needed"], false, "{o}");
    // A slow one is offered the file, with the size of the job in it.
    s.measured_frame_ms = Some(200.0);
    let o = crate::playability::offer(&s);
    assert_eq!(o["needed"], true, "{o}");
    assert_eq!(o["items"], 1, "{o}");
    assert!(o["frames"].as_i64().unwrap() > 0, "{o}");
}

#[test]
fn a_measured_frame_time_decides_when_no_caller_gives_one() {
    let root = tmp_dir("measured-budget");
    let a = root.join("a.mov");
    make_movie(&a, DemoScene::OceanSunset, 320, 180, 12);
    let (mut s, _, _) = session_with(&[&a]);
    // No caller measurement: the session's own measured frame time decides.
    s.measured_frame_ms = Some(200.0);
    let r = s.execute("media.makePlayableHere", json!({"wait": false})).unwrap();
    assert_eq!(r["proxied"], 1, "{r}");
}
