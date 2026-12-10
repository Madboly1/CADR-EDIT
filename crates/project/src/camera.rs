//! The sequence's 3D camera: where it sits, which way it looks, and how wide its lens is.
//!
//! The camera belongs to the sequence, not to a clip. A layer joins it when its Motion effect has
//! 3D Layer on; its Depth is then how far behind the default plane the layer sits. Layers that
//! stay flat keep their place in the track stack. With the camera off, compositing is exactly
//! what it was before the camera existed.
//!
//! Every layer's plane stays parallel to the camera, so the picture of a layer is scaled about the
//! frame centre by `zoom / depth` and moved by the camera's position at that depth. That is an
//! affine map, which is the only kind of placement the renderer draws, so the camera costs one
//! placement per layer plus a depth sort, and no new per-pixel pass.

use serde::{Deserialize, Serialize};

use filmcraft_time::Tick;

use crate::keyframe::{Param, ParamValue};

/// Focal length in output pixels the camera starts with: a layer at depth 0 draws at its own size.
pub const DEFAULT_ZOOM: f64 = 1000.0;
/// Depths are clamped to this: the projection divides by them.
pub const MIN_DEPTH: f64 = 1.0;

/// The sequence camera. Every value is a [`Param`], so each one takes keyframes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Camera {
    /// The camera takes part in compositing. Off: layers composite in track order.
    pub enabled: bool,
    /// Position in output pixels. x and y move the camera across the scene, z moves it along the
    /// view axis (positive = toward the scene).
    pub position: [Param; 3],
    /// Rotation in degrees: x tilts up and down, y pans left and right.
    pub rotation: [Param; 2],
    /// Focal length in output pixels, After Effects' Zoom.
    pub zoom: Param,
}

impl Default for Camera {
    fn default() -> Self {
        let zero = || Param::new(ParamValue::Float(0.0));
        Self {
            enabled: false,
            position: [zero(), zero(), zero()],
            rotation: [zero(), zero()],
            zoom: Param::new(ParamValue::Float(DEFAULT_ZOOM)),
        }
    }
}

/// The camera's values at one time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraView {
    pub position: [f64; 3],
    pub rotation: [f64; 2],
    pub zoom: f64,
}

fn value(p: &Param, t: Tick) -> f64 {
    match p.value_at(t) {
        ParamValue::Float(v) if v.is_finite() => v,
        _ => 0.0,
    }
}

impl Camera {
    /// The camera's values at `t` (sequence time).
    pub fn at(&self, t: Tick) -> CameraView {
        let zoom = value(&self.zoom, t);
        CameraView {
            position: [value(&self.position[0], t), value(&self.position[1], t), value(&self.position[2], t)],
            rotation: [value(&self.rotation[0], t), value(&self.rotation[1], t)],
            zoom: if zoom.is_finite() && zoom > MIN_DEPTH { zoom } else { DEFAULT_ZOOM },
        }
    }

    /// Back to the default lens and position; whether the camera is on stays as it is.
    pub fn reset(&mut self) {
        let enabled = self.enabled;
        *self = Camera { enabled, ..Camera::default() };
    }
}

impl CameraView {
    /// Depth of a layer `depth` pixels behind the default plane, in front of this camera.
    pub fn layer_depth(&self, depth: f64) -> f64 {
        let d = self.zoom + if depth.is_finite() { depth } else { 0.0 } - self.position[2];
        if d.is_finite() { d.max(MIN_DEPTH) } else { MIN_DEPTH }
    }

    /// How a layer at `depth` is drawn: its scale about the frame centre and its shift in output
    /// pixels. Nearer layers scale up and shift more than far ones, which is the parallax.
    pub fn layer_scale_shift(&self, depth: f64) -> (f64, [f64; 2]) {
        let d = self.layer_depth(depth);
        let scale = self.zoom / d;
        let pan = self.rotation[1].to_radians().tan();
        let tilt = self.rotation[0].to_radians().tan();
        // A rotation of the camera turns the whole view by the same angle at every depth; the
        // position only shifts a layer by its own depth, which is what separates the planes.
        let shift = [-self.position[0] * scale + self.zoom * pan, -self.position[1] * scale + self.zoom * tilt];
        (scale, shift)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(v: f64) -> ParamValue {
        ParamValue::Float(v)
    }

    #[test]
    fn a_layer_at_the_default_plane_draws_as_it_is() {
        let c = Camera { enabled: true, ..Camera::default() };
        let (scale, shift) = c.at(Tick::ZERO).layer_scale_shift(0.0);
        assert!((scale - 1.0).abs() < 1e-9, "scale {scale}");
        assert_eq!(shift, [0.0, 0.0]);
    }

    #[test]
    fn a_nearer_layer_scales_up_and_parallaxes_more_than_a_far_one() {
        let mut c = Camera { enabled: true, ..Camera::default() };
        c.position[0] = Param::new(px(100.0));
        let v = c.at(Tick::ZERO);
        let (near, near_shift) = v.layer_scale_shift(-500.0);
        let (far, far_shift) = v.layer_scale_shift(1000.0);
        assert!(near > 1.0 && far < 1.0, "near {near} far {far}");
        assert!(near_shift[0].abs() > far_shift[0].abs(), "near {near_shift:?} far {far_shift:?}");
        assert!(near_shift[0] < 0.0, "moving the camera right moves the scene left: {near_shift:?}");
    }

    #[test]
    fn zoom_and_position_are_keyframed_in_sequence_time() {
        let mut c = Camera { enabled: true, ..Camera::default() };
        c.zoom = Param::new(px(DEFAULT_ZOOM));
        c.zoom.keyframes = vec![
            crate::keyframe::Keyframe::new(Tick(0), px(DEFAULT_ZOOM)),
            crate::keyframe::Keyframe::new(Tick(1000), px(2000.0)),
        ];
        assert!((c.at(Tick(0)).zoom - DEFAULT_ZOOM).abs() < 1e-9);
        assert!((c.at(Tick(1000)).zoom - 2000.0).abs() < 1e-9);
        assert!(c.at(Tick(500)).zoom > DEFAULT_ZOOM && c.at(Tick(500)).zoom < 2000.0);
    }

    #[test]
    fn reset_keeps_the_camera_on() {
        let mut c = Camera { enabled: true, ..Camera::default() };
        c.zoom = Param::new(px(4000.0));
        c.reset();
        assert!(c.enabled);
        assert!((c.at(Tick::ZERO).zoom - DEFAULT_ZOOM).abs() < 1e-9);
    }

    #[test]
    fn a_camera_behind_the_layers_is_clamped_instead_of_dividing_by_zero() {
        let mut c = Camera { enabled: true, ..Camera::default() };
        c.position[2] = Param::new(px(5000.0));
        let (scale, _) = c.at(Tick::ZERO).layer_scale_shift(0.0);
        assert!(scale.is_finite() && scale > 0.0, "scale {scale}");
    }
}
