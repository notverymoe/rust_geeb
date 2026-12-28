//! The fly camera: a free-flying eye in a right-handed, Z-up world, like
//! TrenchBroom's.
//!
//! The view is two angles. Yaw turns about +Z, counter-clockwise seen from
//! above, so zero looks along +X and a quarter turn along +Y; with Z up that
//! turns left, which is the direction Tilt's positive x asks for. Pitch is
//! the elevation above the XY plane. Moving forward follows the view, pitch
//! included, as a noclip camera does; rising and sinking follow world Z.
//! GEEB hands the right stick's movement over already as an angle for the
//! tick (its `Tilt`), so turning needs no scaling by the frame's time.
//!
//! # From the world to the screen
//!
//! A camera is a transform, `view_proj`, taking world positions to *clip
//! space*: the view moves the world so the eye sits at the origin looking
//! down an axis, and the *perspective projection* divides by distance, so
//! far things shrink. After the divide, x and y give the place on screen,
//! and z gives the *depth*, a number from 0 to 1 the GPU stores per pixel
//! in the *depth buffer*. Each new fragment is compared with the depth
//! already there (the *depth test*), so a surface behind another is hidden
//! whatever order they're drawn in. Shadow volumes count on that same
//! comparison (`volumes`).
//!
//! Two choices shape the depth here:
//!
//! - **Reversed Z:** near maps to 1 and far to 0, so "in front" is
//!   `Greater`, not `Less`, in every depth test of the cart. Float depth
//!   is finest near 0, and reversing puts that precision where
//!   perspective spends the least: far away.
//! - **An infinite far plane:** nothing is ever too far to draw. The GPU's
//!   shadow volumes have corners at infinity, which land at depth 0 rather
//!   than being clipped away.
//!
//! The *near plane* can't be at the eye, as depth there would divide by
//! zero, so it sits 0.1 m ahead, and anything nearer is cut away. A shadow
//! volume the near plane cuts, or one around the eye, would count wrongly
//! with z-pass, so the camera also gives the corners of its near-plane
//! rectangle and the pyramid from the eye to them, for the cart to test
//! volumes against.

use crate::geometry::hull::{ConvexHull, Plane};
use geeb::input::Controller;
use glam::{DVec3, Mat4};

/// Flying speed with no speed steps taken, in world units a second.
const BASE_SPEED: f64 = 6.0;

/// Each speed step multiplies the speed by this.
const SPEED_STEP: f64 = 1.25;

/// The most speed steps either way: about 15 times faster or slower.
const MAX_SPEED_STEPS: i32 = 12;

/// How much faster the boost flies.
const BOOST: f64 = 3.0;

/// What the left trigger, fully held, scales turning and flying by, for
/// lining up a close look. A partial pull scales by less.
const PRECISE: f64 = 0.25;

/// How far up or down the view can pitch. Short of straight up or down, so
/// the view's right vector stays defined.
const PITCH_LIMIT: f64 = 89.0_f64.to_radians();

/// A free-flying perspective camera.
#[derive(Clone, Copy)]
pub(crate) struct FlyCamera {
    /// Where the eye is.
    pub(crate) eye: DVec3,
    /// Turn about +Z from +X, in radians.
    yaw: f64,
    /// Elevation above the XY plane, in radians: positive looks up.
    pitch: f64,
    /// The vertical field of view, in radians.
    vertical_fov: f64,
    /// The near plane's distance from the eye.
    near: f64,
    /// Speed steps taken, positive for faster.
    speed_steps: i32,
}

impl FlyCamera {
    /// A camera at `eye` looking at `target`.
    pub(crate) fn looking_at(eye: DVec3, target: DVec3, vertical_fov: f64) -> Self {
        let direction = (target - eye).normalize();
        Self {
            eye,
            yaw: direction.y.atan2(direction.x),
            pitch: direction.z.asin().clamp(-PITCH_LIMIT, PITCH_LIMIT),
            vertical_fov,
            near: 0.1,
            speed_steps: 0,
        }
    }

    /// The view as six numbers separated by commas: the eye's x, y and z,
    /// then yaw, pitch and the vertical field of view in degrees. Logged
    /// on request, and read back by frame capture (`SHADOWS_CAMERA`).
    pub(crate) fn pose(&self) -> String {
        let DVec3 { x, y, z } = self.eye;
        let [yaw, pitch, fov] = [self.yaw, self.pitch, self.vertical_fov].map(f64::to_degrees);
        format!("{x:.4},{y:.4},{z:.4},{yaw:.3},{pitch:.3},{fov:.1}")
    }

    /// A camera with the view `pose` describes, as [`pose`](Self::pose)
    /// writes it, or `None` if it doesn't parse or its field of view isn't
    /// from 1° to 179°.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn from_pose(pose: &str) -> Option<Self> {
        let numbers: Vec<f64> =
            pose.split(',').map(|n| n.trim().parse().ok().filter(|n: &f64| n.is_finite())).collect::<Option<_>>()?;
        let &[x, y, z, yaw, pitch, fov] = numbers.as_slice() else {
            return None;
        };
        if !(1.0..=179.0).contains(&fov) {
            return None;
        }
        Some(Self {
            eye: DVec3::new(x, y, z),
            yaw: yaw.to_radians().rem_euclid(std::f64::consts::TAU),
            pitch: pitch.to_radians().clamp(-PITCH_LIMIT, PITCH_LIMIT),
            vertical_fov: fov.to_radians(),
            near: 0.1,
            speed_steps: 0,
        })
    }

    /// Moves this camera to `other`'s view, keeping its speed.
    pub(crate) const fn jump_to(&mut self, other: Self) {
        let speed_steps = self.speed_steps;
        *self = Self { speed_steps, ..other };
    }

    /// The unit vector the camera looks along.
    pub(crate) fn forward(&self) -> DVec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        DVec3::new(cos_pitch * cos_yaw, cos_pitch * sin_yaw, sin_pitch)
    }

    /// The unit vector to the camera's right, level with the XY plane.
    fn right(&self) -> DVec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        DVec3::new(sin_yaw, -cos_yaw, 0.0)
    }

    /// Flies the camera by one tick of `controller`, lasting `dt` seconds.
    ///
    /// Tilt turns and pitches the view; it's already an angle for this tick,
    /// so it isn't scaled by `dt`. The left stick moves along the view and
    /// to its right, the shoulders sink and rise, the left stick's click
    /// boosts, and the d-pad's north and south step the speed up and down.
    /// The left trigger slows turning and flying, as far as it's pulled.
    /// The right stick's click logs the pose.
    pub(crate) fn fly(&mut self, controller: &Controller, dt: f64) {
        if controller.r_click.presses > 0 {
            log::info!("shadows: camera at SHADOWS_CAMERA={}", self.pose());
        }
        let precise = 1.0 - (1.0 - PRECISE) * f64::from(controller.l_trigger.value);
        if let Some(tilt) = controller.r_analog.tilt() {
            let tilt = tilt.as_dvec2() * precise;
            self.yaw = (self.yaw + tilt.x).rem_euclid(std::f64::consts::TAU);
            self.pitch = (self.pitch + tilt.y).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        }

        let steps = i32::from(controller.dir.north.presses) - i32::from(controller.dir.south.presses);
        if steps != 0 {
            self.speed_steps = (self.speed_steps + steps).clamp(-MAX_SPEED_STEPS, MAX_SPEED_STEPS);
            log::info!("shadows: speed {:.2} units/s", self.speed());
        }

        let stick = controller.l_analog.value.as_dvec2();
        let rise = f64::from(u8::from(controller.r_shoulder.down)) - f64::from(u8::from(controller.l_shoulder.down));
        // Clamped so diagonals, and rising while moving, are no faster than
        // a straight line.
        let direction = (self.forward() * stick.y + self.right() * stick.x + DVec3::Z * rise).clamp_length_max(1.0);
        let boost = if controller.l_click.down { BOOST } else { 1.0 };
        self.eye += direction * self.speed() * boost * precise * dt;
    }

    /// The flying speed, in world units a second.
    fn speed(&self) -> f64 {
        BASE_SPEED * SPEED_STEP.powi(self.speed_steps)
    }

    /// World to clip space, for an image `aspect` wide per unit of height.
    ///
    /// wgpu drives the projection choice: its clip space keeps depth in
    /// 0..1 like Direct3D, so the `directx` projections are the ones that
    /// fit. On top of that this uses reversed Z (near maps to 1, infinity
    /// to 0) with an infinite far plane. The still shadow volumes are closed
    /// by each light's box, and the moving ones, extruded to infinity, need
    /// it: their far corners land on it rather than past it.
    pub(crate) fn view_proj(&self, aspect: f64) -> Mat4 {
        let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(
            self.vertical_fov as f32,
            aspect as f32,
            self.near as f32,
        );
        let eye = self.eye.as_vec3();
        let view = glam::camera::rh::view::look_at_mat4(eye, eye + self.forward().as_vec3(), glam::Vec3::Z);
        projection * view
    }

    /// How far past the near plane the near rectangle is taken, as a
    /// multiple of its distance: slightly oversized, so volumes grazing the
    /// near plane stay safe.
    const NEAR_MARGIN: f64 = 1.05;

    /// The corners of the near-plane rectangle, for an image `aspect` wide
    /// per unit of height, a little past the near plane. With the eye, they
    /// span the pyramid a shadow volume must stay out of for z-pass to count
    /// it correctly: the CPU tests the still volumes against
    /// [`near_pyramid`](Self::near_pyramid), and the GPU the moving ones
    /// against the region they give `z_fail_region` in `volumes/still.rs`.
    pub(crate) fn near_corners(&self, aspect: f64) -> [DVec3; 4] {
        let forward = self.forward();
        let right = forward.cross(DVec3::Z).normalize();
        let up = right.cross(forward);
        let half_height = self.near * Self::NEAR_MARGIN * (self.vertical_fov * 0.5).tan();
        let half_width = half_height * aspect;
        let centre = self.eye + forward * self.near * Self::NEAR_MARGIN;
        [
            centre - right * half_width - up * half_height,
            centre + right * half_width - up * half_height,
            centre + right * half_width + up * half_height,
            centre - right * half_width + up * half_height,
        ]
    }

    /// The pyramid from the eye to the near-plane rectangle, for an image
    /// `aspect` wide per unit of height. A shadow volume that touches it may
    /// contain the eye or be cut open by the near plane, so z-pass would
    /// miscount and it must use z-fail.
    pub(crate) fn near_pyramid(&self, aspect: f64) -> ConvexHull {
        let forward = self.forward();
        let corners = self.near_corners(aspect);
        let centre = corners.iter().copied().sum::<DVec3>() / 4.0;
        let inside = self.eye + forward * self.near * Self::NEAR_MARGIN * 0.5;
        let mut planes = vec![Plane::new(forward, centre)];
        for i in 0..4 {
            let a = corners[i];
            let b = corners[(i + 1) % 4];
            let mut plane = Plane::new((b - a).cross(self.eye - a), a);
            if plane.signed_distance(inside) > 0.0 {
                plane = Plane::new((a - b).cross(self.eye - a), a);
            }
            planes.push(plane);
        }
        ConvexHull::from_planes(&planes).expect("near pyramid")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Z-up and right-handed: from yaw zero, a quarter turn left looks
    /// along +Y, and right is -Y.
    #[test]
    fn axes_are_z_up_right_handed() {
        let camera = FlyCamera::looking_at(DVec3::ZERO, DVec3::X, 1.0);
        assert!((camera.forward() - DVec3::X).length() < 1e-12);
        assert!((camera.right() - DVec3::NEG_Y).length() < 1e-12);

        let turned = FlyCamera::looking_at(DVec3::ZERO, DVec3::Y, 1.0);
        assert!((turned.forward() - DVec3::Y).length() < 1e-12);
    }

    #[test]
    fn looking_at_round_trips() {
        let eye = DVec3::new(-9.0, -13.0, 7.0);
        let target = DVec3::new(0.0, 0.0, 1.0);
        let camera = FlyCamera::looking_at(eye, target, 1.0);
        assert!((camera.forward() - (target - eye).normalize()).length() < 1e-12);
    }

    /// The eye sits at the pyramid's apex, and a point just past the near
    /// plane lies outside it.
    #[test]
    fn near_pyramid_contains_the_eye_only_up_to_the_near_plane() {
        let camera = FlyCamera::looking_at(DVec3::new(1.0, 2.0, 3.0), DVec3::new(4.0, 0.0, 3.0), 1.2);
        let pyramid = camera.near_pyramid(16.0 / 9.0);
        // Larger than the weld distance, or the boxes would collapse.
        let tiny = DVec3::splat(0.01);
        let at_eye = ConvexHull::from_box(camera.eye - tiny, camera.eye + tiny);
        let past = camera.eye + camera.forward() * camera.near * 2.0;
        let beyond = ConvexHull::from_box(past - tiny, past + tiny);
        assert!(pyramid.intersects(&at_eye));
        assert!(!pyramid.intersects(&beyond));
    }

    /// A pose with a field of view no projection could use is refused, rather
    /// than failing once it's drawn with.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_pose_needs_a_usable_field_of_view() {
        assert!(FlyCamera::from_pose("0,0,1,0,0,60").is_some());
        for fov in ["0", "-60", "180"] {
            assert!(FlyCamera::from_pose(&format!("0,0,1,0,0,{fov}")).is_none(), "{fov}");
        }
    }
}
