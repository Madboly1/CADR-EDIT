//! The sequence's 3D camera in the renderer.
//!
//! The camera changes two things about a frame: where each layer is drawn (a scale about the frame
//! centre and a shift, both set by the layer's depth) and the order the layers are mixed in
//! (farthest first). Both are the renderer's existing pieces: [`filmcraft_project::camera`] owns
//! the projection numbers and [`camera_affine`] turns them into the placement [`Affine`] the
//! layer path already applies, so no per-pixel pass is added. [`depth_order`] is the sort.

use filmcraft_geom::Affine;
use filmcraft_project::{Sequence, TrackItem};
use filmcraft_time::Tick;

/// Whether a clip takes part in the sequence camera: its Motion effect has 3D Layer on.
pub fn item_is_3d(item: &TrackItem) -> bool {
    item.effect("motion").filter(|m| m.enabled).and_then(|m| m.param("three_d")).and_then(|p| p.value.as_bool()).unwrap_or(false)
}

/// How far behind the camera's default plane a clip sits, in output pixels. 0 for a flat clip,
/// which is the plane every clip sits on when the camera is off.
pub fn item_depth(item: &TrackItem, mt: Tick) -> f64 {
    if !item_is_3d(item) {
        return 0.0;
    }
    item.effect("motion").filter(|m| m.enabled).map(|m| m.f64_at("depth", mt)).unwrap_or(0.0)
}

/// The placement the camera gives a layer at `depth` in a `w`×`h` output, or `None` when the
/// camera is off (or has nothing to do at this time).
pub fn camera_affine(seq: &Sequence, depth: f64, t: Tick, w: f64, h: f64) -> Option<Affine> {
    if !seq.camera.enabled {
        return None;
    }
    let (scale, shift) = seq.camera.at(t).layer_scale_shift(depth);
    if !scale.is_finite() || scale <= 0.0 || ((scale - 1.0).abs() < 1e-9 && shift[0] == 0.0 && shift[1] == 0.0) {
        return None;
    }
    let (cx, cy) = (w / 2.0, h / 2.0);
    // About the frame centre, then the camera's shift: the optical axis stays in the middle.
    Some(Affine::translate(cx + shift[0], cy + shift[1]).then_apply(&Affine::scale(scale, scale)).then_apply(&Affine::translate(-cx, -cy)))
}

/// `motion` (source pixels → output pixels) with the sequence camera applied over it, when the
/// camera is on. A flat clip sits at depth 0: the camera still moves it, and its own Depth is
/// what puts it in front of or behind the other planes.
pub fn with_camera(seq: &Sequence, item: &TrackItem, t: Tick, mt: Tick, w: f64, h: f64, motion: Affine) -> Affine {
    match camera_affine(seq, item_depth(item, mt), t, w, h) {
        Some(cam) => cam.then_apply(&motion),
        None => motion,
    }
}

/// The video track indices of `seq` in the order the camera mixes them: farthest first, so a near
/// layer covers a far one. A flat clip (or a track with nothing at `t`) sits on the default plane
/// and keeps its place in the stack, which the stable sort preserves.
pub fn depth_order(seq: &Sequence, t: Tick) -> Vec<usize> {
    let mut tracks: Vec<(usize, f64)> = seq
        .video_tracks
        .iter()
        .enumerate()
        .map(|(i, track)| {
            let depth = track.item_at(t).map(|it| item_depth(it, it.effect_time_at(t))).unwrap_or(0.0);
            (i, depth)
        })
        .collect();
    tracks.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    tracks.into_iter().map(|(i, _)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use filmcraft_geom::Vec2;
    use filmcraft_project::camera::Camera;
    use filmcraft_project::{ParamValue, Project, SequenceSettings};

    fn seq_with_camera(enabled: bool) -> (Project, filmcraft_project::ItemId) {
        let mut p = Project::default();
        let seq = p.new_sequence("Scene", SequenceSettings::default(), 3, 1, None);
        p.sequence_mut(seq).unwrap().camera = Camera { enabled, ..Camera::default() };
        (p, seq)
    }

    #[test]
    fn the_camera_is_off_by_default_and_moves_nothing() {
        let (p, seq) = seq_with_camera(false);
        let s = p.sequence(seq).unwrap();
        assert!(camera_affine(s, 0.0, Tick::ZERO, 1920.0, 1080.0).is_none());
    }

    #[test]
    fn a_layer_at_the_default_plane_and_a_resting_camera_leave_the_placement_alone() {
        let (p, seq) = seq_with_camera(true);
        let s = p.sequence(seq).unwrap();
        assert!(camera_affine(s, 0.0, Tick::ZERO, 1920.0, 1080.0).is_none(), "nothing to do");
    }

    #[test]
    fn a_near_layer_draws_bigger_and_shifts_further_than_a_far_one() {
        let (mut p, seq) = seq_with_camera(true);
        let s = p.sequence_mut(seq).unwrap();
        s.camera.position[0] = filmcraft_project::Param::new(ParamValue::Float(200.0));
        let s = p.sequence(seq).unwrap();
        let (w, h) = (1920.0, 1080.0);
        let near = camera_affine(s, -500.0, Tick::ZERO, w, h).expect("near layer moves");
        let far = camera_affine(s, 1000.0, Tick::ZERO, w, h).expect("far layer moves");
        let centre = Vec2::new(w / 2.0, h / 2.0);
        let moved_near = near.apply(centre);
        let moved_far = far.apply(centre);
        assert!(near.a > 1.0 && far.a < 1.0, "near scale {} far scale {}", near.a, far.a);
        assert!(moved_near.x < moved_far.x, "the near plane parallaxes further left: {} vs {}", moved_near.x, moved_far.x);
        assert!(moved_near.x < centre.x && moved_far.x < centre.x, "the camera moved right, the scene moves left");
    }

    #[test]
    fn the_depth_sort_puts_the_far_track_first_and_keeps_flat_tracks_in_order() {
        use filmcraft_project::{ItemKind, Label, TrackKind};
        use filmcraft_time::TimeRange;
        let mut p = Project::default();
        let seq = p.new_sequence("Scene", SequenceSettings::default(), 3, 1, None);
        let rate0 = SequenceSettings::default().frame_rate;
        let item = p.add_item("clip", Label::Blue, ItemKind::AdjustmentLayer { width: 1920, height: 1080, rate: rate0, duration: Tick(10_000) }, None);
        let rate = p.sequence(seq).unwrap().settings.frame_rate;
        // V1 flat, V2 far, V3 near: the camera draws V2, then the flat V1, then the near V3.
        for (track, depth) in [(1usize, 900.0), (2, -400.0)] {
            let mut it = p.make_track_item(item, TrackKind::Video, Tick(0), TimeRange::new(Tick(0), Tick(10_000)), rate).unwrap();
            let m = it.effect_mut("motion").unwrap();
            m.params.insert("three_d".into(), filmcraft_project::Param::new(ParamValue::Bool(true)));
            m.params.insert("depth".into(), filmcraft_project::Param::new(ParamValue::Float(depth)));
            p.sequence_mut(seq).unwrap().video_tracks[track].items.push(it);
        }
        p.sequence_mut(seq).unwrap().camera.enabled = true;
        let s = p.sequence(seq).unwrap();
        assert_eq!(depth_order(s, Tick(0)), vec![1, 0, 2], "far, then the flat V1, then the near V3");
    }
}
