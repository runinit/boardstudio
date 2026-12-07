use super::*;

/// Full vertical field of view shared by the perspective camera and fit framing.
pub(super) const FOV_Y_DEGREES: f32 = 34.0;

/// Framing distance for a bounding radius, matching the camera projection.
pub(super) fn frame_distance(width: u32, height: u32, radius: f32, margin: f32) -> f32 {
    let vertical = (FOV_Y_DEGREES * 0.5).to_radians();
    let horizontal = (vertical.tan() * width as f32 / height.max(1) as f32).atan();
    radius / vertical.min(horizontal).sin() * margin
}

pub(super) struct CameraRig {
    pub(super) camera: Camera,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) target: Vec3,
    pub(super) yaw: f32,
    pub(super) pitch: f32,
    pub(super) distance: f32,
    pub(super) fov_y_degrees: f32,
    pub(super) bounds_center: Vec3,
    pub(super) bounds_radius: f32,
    /// Set once an explicit pose, preset, orbit, pan or zoom places the camera, so a
    /// `keepCamera` scene that replaces an empty one keeps that pose instead of
    /// re-fitting (the 2D<->3D morph places its pose before the first scene lands).
    pub(super) camera_placed: bool,
}

impl CameraRig {
    pub(super) fn new(viewport: Viewport) -> Self {
        let mut rig = Self {
            camera: Camera::new_perspective(
                viewport,
                Vec3::new(40.0, 40.0, 30.0),
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
                three_d::radians(FOV_Y_DEGREES.to_radians()),
                0.01,
                100_000.0,
            ),
            width: 1,
            height: 1,
            target: Vec3::new(0.0, 0.0, 0.0),
            yaw: 0.78,
            pitch: 0.55,
            distance: 100.0,
            fov_y_degrees: FOV_Y_DEGREES,
            bounds_center: Vec3::new(0.0, 0.0, 0.0),
            bounds_radius: 1.0,
            camera_placed: false,
        };
        rig.update();
        rig
    }

    pub(super) fn update(&mut self) {
        let horizontal = self.pitch.cos();
        let direction = Vec3::new(
            self.yaw.cos() * horizontal,
            self.yaw.sin() * horizontal,
            self.pitch.sin(),
        );
        let [ux, uy, uz] = crate::math::camera_up_for_angles(self.yaw, self.pitch);
        let up = Vec3::new(ux, uy, uz);
        let radius = self.bounds_radius.max(0.1);
        let extent = radius * 1.5 + (self.target - self.bounds_center).magnitude();
        let near = (self.distance - extent).max(radius * 0.001).max(0.01);
        let far = (self.distance + extent).max(near + radius);
        self.camera = Camera::new_perspective(
            Viewport::new_at_origo(self.width, self.height),
            self.target + direction * self.distance,
            self.target,
            up,
            three_d::radians(self.fov_y_degrees.to_radians()),
            near,
            far,
        );
    }

    pub(super) fn ray(&self, x: f32, y: f32) -> (Vec3, Vec3) {
        let inverse = (self.camera.projection() * self.camera.view())
            .invert()
            .unwrap_or_else(Mat4::identity);
        let point = |z| {
            let p = inverse
                * Vec4::new(
                    2. * x / self.width as f32 - 1.,
                    1. - 2. * y / self.height as f32,
                    z,
                    1.,
                );
            p.truncate() / p.w
        };
        let start = point(-1.);
        (start, (point(1.) - start).normalize())
    }

    pub(super) fn set_bounds(&mut self, low: Vec3, high: Vec3) {
        if low.x.is_finite() {
            self.bounds_center = (low + high) / 2.0;
            self.bounds_radius = ((high - low).magnitude() / 2.0).max(0.1);
        }
    }

    pub(super) fn fit_bounds(&mut self, low: Vec3, high: Vec3) {
        self.set_bounds(low, high);
        self.target = self.bounds_center;
        self.distance = frame_distance(self.width, self.height, self.bounds_radius, 1.16);
        self.yaw = 0.78;
        self.pitch = 0.55;
        self.fov_y_degrees = FOV_Y_DEGREES;
        self.update();
    }

    pub(super) fn pose(&self) -> Vec<f32> {
        vec![
            self.target.x,
            self.target.y,
            self.target.z,
            self.yaw,
            self.pitch,
            self.distance,
            self.fov_y_degrees,
        ]
    }

    pub(super) fn apply_view(&mut self, preset: &str) -> bool {
        if let Some((target, yaw, pitch, distance, fov)) =
            crate::math::parse_camera_pose_command(preset)
        {
            self.camera_placed = true;
            self.target = Vec3::new(target[0], target[1], target[2]);
            self.yaw = yaw;
            self.pitch = pitch;
            self.distance = distance;
            self.fov_y_degrees = fov;
            self.update();
            return true;
        }
        match preset {
            "top" => {
                self.yaw = -std::f32::consts::FRAC_PI_2;
                self.pitch = 1.56;
            }
            "bottom" => {
                self.yaw = std::f32::consts::FRAC_PI_2;
                self.pitch = -1.56;
            }
            "isometric" => {
                self.yaw = 0.78;
                self.pitch = 0.55;
            }
            _ => return false,
        }
        self.target = self.bounds_center;
        self.fov_y_degrees = FOV_Y_DEGREES;
        self.camera_placed = true;
        self.update();
        true
    }

    pub(super) fn orbit(&mut self, delta_x: f32, delta_y: f32) {
        self.camera_placed = true;
        self.yaw -= delta_x * 0.006;
        self.pitch = (self.pitch + delta_y * 0.006).clamp(-1.55, 1.55);
        self.update();
    }

    pub(super) fn pan(&mut self, delta_x: f32, delta_y: f32) {
        let delta = camera_pan_delta(
            self.yaw,
            self.pitch,
            self.distance,
            self.fov_y_degrees,
            self.height as f32,
            delta_x,
            delta_y,
        );
        if delta == [0.0; 3] {
            return;
        }
        let target = self.target + Vec3::from(delta);
        let offset = target - self.bounds_center;
        let magnitude = offset.magnitude();
        if !magnitude.is_finite() {
            return;
        }
        let limit = self.bounds_radius.max(1.0) * 50.0;
        self.target = if magnitude > limit {
            self.bounds_center + offset * (limit / magnitude)
        } else {
            target
        };
        self.camera_placed = true;
        self.update();
    }

    pub(super) fn zoom(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.camera_placed = true;
            self.distance = (self.distance * factor)
                .clamp(self.bounds_radius * 0.08, self.bounds_radius * 100.0);
            self.update();
        }
    }

    pub(super) fn reset_warm_bounds(&mut self) {
        self.bounds_center = Vec3::new(0.0, 0.0, 0.0);
        self.bounds_radius = 1.0;
        self.camera_placed = false;
    }
}
