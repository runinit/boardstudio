use three_d::{Mat4, Rad, SquareMatrix, Vec3, Vec4};

pub fn transform_point(transform: Mat4, point: [f32; 3]) -> [f32; 3] {
    let value = transform * Vec4::new(point[0], point[1], point[2], 1.0);
    [value.x, value.y, value.z]
}

pub fn physical_pcb_transform(
    reference_pose_xy_deg: Option<([f32; 2], f32, f32)>,
    board_thickness: f32,
    has_mechanical_stack: bool,
) -> Mat4 {
    let base_z_delta = -if has_mechanical_stack {
        board_thickness
    } else {
        0.0
    };
    let reference_transform = reference_pose_xy_deg
        .map(|([x, y], rotation_deg, elevation)| {
            Mat4::from_translation(Vec3::new(x, y, elevation))
                * Mat4::from_angle_z(Rad(rotation_deg.to_radians()))
        })
        .unwrap_or_else(Mat4::identity);
    reference_transform * Mat4::from_translation(Vec3::new(0.0, 0.0, base_z_delta))
}

pub fn mat4_to_f64_cols(matrix: Mat4) -> [f64; 16] {
    [
        f64::from(matrix.x.x),
        f64::from(matrix.x.y),
        f64::from(matrix.x.z),
        f64::from(matrix.x.w),
        f64::from(matrix.y.x),
        f64::from(matrix.y.y),
        f64::from(matrix.y.z),
        f64::from(matrix.y.w),
        f64::from(matrix.z.x),
        f64::from(matrix.z.y),
        f64::from(matrix.z.z),
        f64::from(matrix.z.w),
        f64::from(matrix.w.x),
        f64::from(matrix.w.y),
        f64::from(matrix.w.z),
        f64::from(matrix.w.w),
    ]
}

pub fn pcb_model_transform(
    pose: [f32; 3],
    pose_rotation: f32,
    back: bool,
    offset: [f32; 3],
    rotation: [f32; 3],
    scale: [f32; 3],
) -> Mat4 {
    let side = if back {
        Mat4::from_angle_y(Rad(std::f32::consts::PI))
            * Mat4::from_angle_z(Rad(std::f32::consts::PI))
    } else {
        Mat4::identity()
    };
    Mat4::from_translation(Vec3::new(pose[0], pose[1], pose[2]))
        * Mat4::from_angle_z(Rad(pose_rotation.to_radians()))
        * side
        * Mat4::from_translation(Vec3::new(offset[0], offset[1], offset[2]))
        * Mat4::from_angle_z(Rad(-rotation[2].to_radians()))
        * Mat4::from_angle_y(Rad(-rotation[1].to_radians()))
        * Mat4::from_angle_x(Rad(-rotation[0].to_radians()))
        * Mat4::from_nonuniform_scale(scale[0], scale[1], scale[2])
}

/// The local handle mesh is retained while its physical frame moves.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn handle_pose(at: [f32; 3], tangent: [f32; 2], normal: [f32; 2]) -> Mat4 {
    Mat4::from_cols(
        Vec4::new(tangent[0], tangent[1], 0., 0.),
        Vec4::new(normal[0], normal[1], 0., 0.),
        Vec4::new(0., 0., 1., 0.),
        Vec4::new(at[0], at[1], at[2], 1.),
    )
}

/// Project one world-space 3D point into top-left origin viewport pixels `[x, y, visible]`.
///
/// `visible` is `1.0` when the point lies in front of the camera (`w > 1e-6` and NDC `z`
/// within the `[-1.0, 1.0]` clip range) and all coordinates are finite; otherwise `[0.0, 0.0, 0.0]`.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn project_point(
    view_projection: Mat4,
    viewport_width: f32,
    viewport_height: f32,
    point: [f32; 3],
) -> [f32; 3] {
    if !viewport_width.is_finite()
        || !viewport_height.is_finite()
        || viewport_width <= 0.0
        || viewport_height <= 0.0
        || !point.iter().all(|v| v.is_finite())
    {
        return [0.0, 0.0, 0.0];
    }
    let clip = view_projection * Vec4::new(point[0], point[1], point[2], 1.0);
    if !clip.x.is_finite()
        || !clip.y.is_finite()
        || !clip.z.is_finite()
        || !clip.w.is_finite()
        || clip.w <= 1e-6
    {
        return [0.0, 0.0, 0.0];
    }
    let inv_w = 1.0 / clip.w;
    let ndc_x = clip.x * inv_w;
    let ndc_y = clip.y * inv_w;
    let ndc_z = clip.z * inv_w;
    if !ndc_x.is_finite()
        || !ndc_y.is_finite()
        || !ndc_z.is_finite()
        || !(-1.0 - 1e-5..=1.0 + 1e-5).contains(&ndc_z)
    {
        return [0.0, 0.0, 0.0];
    }
    let x = (ndc_x * 0.5 + 0.5) * viewport_width;
    let y = (0.5 - ndc_y * 0.5) * viewport_height;
    if !x.is_finite() || !y.is_finite() {
        return [0.0, 0.0, 0.0];
    }
    [x, y, 1.0]
}

/// Intersect a camera ray with the horizontal plane `Z = z`, rejecting parallel rays
/// and hits behind the camera (`t <= 0`).
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn intersect_horizontal_plane(
    origin: [f32; 3],
    direction: [f32; 3],
    z: f32,
) -> Option<[f32; 3]> {
    if !origin.iter().all(|v| v.is_finite())
        || !direction.iter().all(|v| v.is_finite())
        || !z.is_finite()
        || direction[2].abs() < 1e-5
    {
        return None;
    }
    let t = (z - origin[2]) / direction[2];
    if !t.is_finite() || t <= 0.0 {
        return None;
    }
    let hit = [
        origin[0] + direction[0] * t,
        origin[1] + direction[1] * t,
        z,
    ];
    hit.iter().all(|v| v.is_finite()).then_some(hit)
}

/// Project packed `[x0, y0, z0, ...]` world points into packed `[x0_px, y0_px, vis0, ...]`.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn project_points_with_matrix(
    view_projection: Mat4,
    viewport_width: f32,
    viewport_height: f32,
    coords: &[f32],
) -> Vec<f32> {
    let mut out = Vec::with_capacity((coords.len() / 3) * 3);
    for chunk in coords.as_chunks::<3>().0 {
        let projected = project_point(
            view_projection,
            viewport_width,
            viewport_height,
            [chunk[0], chunk[1], chunk[2]],
        );
        out.extend_from_slice(&projected);
    }
    out
}

/// Parse a camera pose command `"pose:tx,ty,tz,yaw,pitch,distance,fov_y_degrees"`.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn parse_camera_pose_command(preset: &str) -> Option<([f32; 3], f32, f32, f32, f32)> {
    let payload = preset.strip_prefix("pose:")?;
    let mut parts = payload.split(',');
    let mut next = || {
        parts
            .next()?
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
    };
    let max_pitch = std::f32::consts::FRAC_PI_2 - 1e-4;
    let pose = (
        [next()?, next()?, next()?],
        next()?,
        next()?.clamp(-max_pitch, max_pitch),
        next()?.max(0.1),
        next()?.clamp(1.0, 120.0),
    );
    parts.next().is_none().then_some(pose)
}

/// `(yaw, pitch)` for a named camera preset, or `None` for unknown names.
/// `Front` looks along `+Y` from `-Y`; `Side` looks along `-X` from `+X`.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn camera_view_preset_angles(preset: &str) -> Option<(f32, f32)> {
    match preset {
        "top" => Some((-std::f32::consts::FRAC_PI_2, 1.56)),
        "bottom" => Some((std::f32::consts::FRAC_PI_2, -1.56)),
        "isometric" => Some((0.78, 0.55)),
        "front" => Some((-std::f32::consts::FRAC_PI_2, 0.0)),
        "side" => Some((0.0, 0.0)),
        _ => None,
    }
}

/// Smooth Z-up camera up vector derived from `(yaw, pitch)`, matching `look_at(_, _, +Z)`
/// away from the poles and staying continuous at `pitch = ±PI/2`.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn camera_up_for_angles(yaw: f32, pitch: f32) -> [f32; 3] {
    let (sin_y, cos_y) = yaw.sin_cos();
    let (sin_p, cos_p) = pitch.sin_cos();
    [-cos_y * sin_p, -sin_y * sin_p, cos_p]
}

/// Translate the camera parallel to its target plane for a grab drag in device pixels.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn camera_pan_delta(
    yaw: f32,
    pitch: f32,
    distance: f32,
    fov_y_degrees: f32,
    viewport_height: f32,
    delta_x: f32,
    delta_y: f32,
) -> [f32; 3] {
    if ![
        yaw,
        pitch,
        distance,
        fov_y_degrees,
        viewport_height,
        delta_x,
        delta_y,
    ]
    .into_iter()
    .all(f32::is_finite)
    {
        return [0.0; 3];
    }
    let up = camera_up_for_angles(yaw, pitch);
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let right = [-sin_yaw, cos_yaw, 0.0];
    let half_fov = (fov_y_degrees.clamp(1.0, 120.0) * 0.5).to_radians();
    let units_per_px = 2.0 * distance.max(0.1) * half_fov.tan() / viewport_height.max(1.0);
    std::array::from_fn(|axis| {
        (-delta_x * units_per_px) * right[axis] + (delta_y * units_per_px) * up[axis]
    })
}

/// One exploded-view rank step (mm) between a socketed MCU assembly and its PCB.
///
/// Socketed controller source models and their mating MCU pins/carriers ride
/// `mcu:<part_id>` and lift one full rank off the shared PCB offset so they
/// separate physically during explosion; PCB strips and every other board
/// model keep lift `0` and ride the PCB rank exactly as before.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) const MCU_EXPLODE_LIFT_MM: f32 = 12.0;

/// Lift direction for a board model from its socket ownership group and
/// rendered side: `+1` above the PCB (front), `-1` below it (back, whose
/// `pcb_model_transform` side flip reverses Z), `0` for PCB strips, ungrouped
/// models and retained stubs (whose accepted lift is preserved on reuse).
/// Mirrored companion halves keep their half-local side, so the same rule
/// applies per half.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn mcu_model_lift_dir(explosion_group: Option<&str>, back: bool) -> i8 {
    match explosion_group {
        Some(group) if group.starts_with("mcu:") || group.starts_with("mcu-reversed:") => {
            if back ^ group.starts_with("mcu-reversed:") {
                -1
            } else {
                1
            }
        }
        _ => 0,
    }
}

/// Exploded-view offset for a board model: the shared PCB rank plus the MCU
/// lift. Assembled views ignore all offsets (`exploded_view_offset` returns
/// zero), so this only separates socketed assemblies during explosion.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn model_explode_with_mcu_lift(pcb_explode: f32, lift_dir: i8) -> f32 {
    pcb_explode + f32::from(lift_dir) * MCU_EXPLODE_LIFT_MM
}

/// Copper, mask and silkscreen print layers, batched under the board's `"pcb"` id.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn is_print_layer(groups: &[String]) -> bool {
    groups
        .iter()
        .any(|g| matches!(g.as_str(), "Copper" | "Mask" | "Silkscreen"))
}

/// The board body and its selection outline: the objects a transient live
/// board outline replaces while it is shown.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn is_board_body(id: &str, groups: &[String]) -> bool {
    (id == "pcb" && !is_print_layer(groups)) || id == "pcb-selection"
}

/// One column-major rigid pose per live preview id. Rejects a buffer that is
/// not exactly sixteen finite floats per id, so a bad packet never moves a part.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn live_pose_matrices(id_count: usize, matrices: &[f32]) -> Result<Vec<Mat4>, String> {
    if matrices.len() != id_count.saturating_mul(16) {
        return Err(format!(
            "Live preview needs 16 matrix values per id ({id_count} ids, {} values)",
            matrices.len()
        ));
    }
    if matrices.iter().any(|value| !value.is_finite()) {
        return Err("Live preview matrices must be finite".into());
    }
    Ok(matrices
        .as_chunks::<16>()
        .0
        .iter()
        .map(|m| {
            Mat4::new(
                m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9], m[10], m[11], m[12],
                m[13], m[14], m[15],
            )
        })
        .collect())
}

/// The eight corners of an axis-aligned bounding box `[min, max]`.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn aabb_corners(min: Vec3, max: Vec3) -> [Vec3; 8] {
    [
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(max.x, min.y, min.z),
        Vec3::new(min.x, max.y, min.z),
        Vec3::new(max.x, max.y, min.z),
        Vec3::new(min.x, min.y, max.z),
        Vec3::new(max.x, min.y, max.z),
        Vec3::new(min.x, max.y, max.z),
        Vec3::new(max.x, max.y, max.z),
    ]
}

/// Slab intersection test between ray `origin + t * direction` (`0 <= t <= max_t`)
/// and axis-aligned bounding box `[min, max]`. Pads each slab slightly so flat
/// axis-aligned triangles never suffer false-negative culls from float rounding.
/// Returns the entry distance `t_min` along the ray where it intersects the
/// axis-aligned bounding box `[min, max]` within `[0, max_t]`, or `None` on miss.
/// Pads each slab slightly so flat axis-aligned triangles never suffer
/// false-negative culls from float rounding.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn ray_aabb_t_min(
    origin: Vec3,
    direction: Vec3,
    min: Vec3,
    max: Vec3,
    max_t: f32,
) -> Option<f32> {
    const EPS: f32 = 1e-4;
    let mut t_min = 0.0_f32;
    let mut t_max = max_t;
    for (o, d, lo, hi) in [
        (origin.x, direction.x, min.x - EPS, max.x + EPS),
        (origin.y, direction.y, min.y - EPS, max.y + EPS),
        (origin.z, direction.z, min.z - EPS, max.z + EPS),
    ] {
        if d.abs() < 1e-12 {
            if o < lo || o > hi {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t0 = (lo - o) * inv;
            let mut t1 = (hi - o) * inv;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            t_min = t_min.max(t0);
            t_max = t_max.min(t1);
            if t_min > t_max {
                return None;
            }
        }
    }
    Some(t_min)
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn ray_intersects_aabb(
    origin: Vec3,
    direction: Vec3,
    min: Vec3,
    max: Vec3,
    max_t: f32,
) -> bool {
    ray_aabb_t_min(origin, direction, min, max, max_t).is_some()
}

/// Fold transformed points into an axis-aligned bounding box.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn bounds_of(points: impl IntoIterator<Item = Vec3>) -> (Vec3, Vec3) {
    let mut low = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
    let mut high = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for point in points {
        low.x = low.x.min(point.x);
        low.y = low.y.min(point.y);
        low.z = low.z.min(point.z);
        high.x = high.x.max(point.x);
        high.y = high.y.max(point.y);
        high.z = high.z.max(point.z);
    }
    (low, high)
}

#[cfg(test)]
mod live_preview_tests {
    use super::*;

    #[test]
    fn live_pose_matrices_are_column_major_and_validated() {
        let mut moved = [0.0_f32; 16];
        moved[0] = 1.0;
        moved[5] = 1.0;
        moved[10] = 1.0;
        moved[15] = 1.0;
        moved[12] = 3.0;
        moved[13] = -2.0;
        let poses = live_pose_matrices(1, &moved).unwrap();
        assert_eq!(transform_point(poses[0], [1.0, 1.0, 1.0]), [4.0, -1.0, 1.0]);
        assert!(live_pose_matrices(0, &[]).unwrap().is_empty());
        assert!(live_pose_matrices(2, &moved).is_err(), "short buffer");
        assert!(live_pose_matrices(0, &moved).is_err(), "extra values");
        assert!(
            live_pose_matrices(usize::MAX, &moved).is_err(),
            "overflowing count"
        );
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut invalid = moved;
            invalid[7] = bad;
            assert!(live_pose_matrices(1, &invalid).is_err(), "{bad}");
        }
    }

    #[test]
    fn board_body_excludes_print_layers_batched_under_the_pcb_id() {
        let groups = |items: &[&str]| items.iter().map(|g| (*g).to_owned()).collect::<Vec<_>>();
        assert!(is_board_body("pcb", &groups(&["pcb", "PCB"])));
        assert!(is_board_body(
            "pcb-selection",
            &groups(&["pcb-selection", "PCB"])
        ));
        for layer in ["Copper", "Mask", "Silkscreen"] {
            let print = groups(&["PCB", layer, "F.Cu"]);
            assert!(!is_board_body("pcb", &print));
            assert!(is_print_layer(&print));
        }
        assert!(!is_board_body("left/U1", &groups(&["left/U1"])));
        assert!(!is_print_layer(&groups(&["pcb", "PCB"])));
    }
}

#[cfg(test)]
mod handle_tests {
    use super::*;
    #[test]
    fn moved_rotated_handle_can_be_picked_in_its_local_frame() {
        let pose = handle_pose([12., 24., 7.], [0., 1.], [-1., 0.]);
        let world = transform_point(pose, [2., 0.5, 0.3]);
        assert_eq!(world, [11.5, 26., 7.3]);
        let local = transform_point(pose.invert().unwrap(), world);
        for (a, b) in local.into_iter().zip([2., 0.5, 0.3]) {
            assert!((a - b).abs() < 0.00001);
        }
        let ray = pose.invert().unwrap() * Vec4::new(0., 0., -1., 0.);
        assert_eq!(ray, Vec4::new(0., 0., -1., 0.));
    }
    #[test]
    fn degenerate_matrix_maps_without_an_inverse() {
        let singular = Mat4::from_nonuniform_scale(0.0, 1.0, 1.0);
        assert!(singular.invert().is_none());
        assert_eq!(transform_point(singular, [2.0, 3.0, 4.0]), [0.0, 3.0, 4.0]);
    }
}

#[cfg(test)]
mod projection_tests {
    use super::*;
    use three_d::{Camera, Viewport, Zero};

    #[test]
    fn camera_pan_matches_perspective_projection_at_the_target_plane() {
        use std::f32::consts::FRAC_PI_2;
        use three_d::InnerSpace;

        let close = |actual: f32, expected: f32| {
            assert!((actual - expected).abs() < 1e-4, "{actual} != {expected}");
        };
        for (yaw, pitch) in [
            (-FRAC_PI_2, 1.56_f32),
            (FRAC_PI_2, -1.56),
            (0.78, 0.55),
            (2.25, -0.85),
        ] {
            let ray = Vec3::new(
                yaw.cos() * pitch.cos(),
                yaw.sin() * pitch.cos(),
                pitch.sin(),
            );
            let up = Vec3::from(camera_up_for_angles(yaw, pitch));
            let distance = 100.0;
            let height = 600.0;
            let fov = 34.0;
            for (dx, dy) in [(28.0, 0.0), (0.0, 19.0), (-25.0, -21.0)] {
                let pan = |distance, fov, height| {
                    Vec3::from(camera_pan_delta(yaw, pitch, distance, fov, height, dx, dy))
                };
                let delta = pan(distance, fov, height);
                close(delta.dot(ray), 0.0);
                let camera = Camera::new_perspective(
                    Viewport::new_at_origo(800, 600),
                    delta + ray * distance,
                    delta,
                    up,
                    three_d::degrees(fov),
                    1.0,
                    500.0,
                );
                let point =
                    project_point(camera.projection() * camera.view(), 800.0, height, [0.0; 3]);
                close(point[0], 400.0 + dx);
                close(point[1], 300.0 + dy);
                assert_eq!(pan(distance * 2.0, fov, height), delta * 2.0);
                assert_eq!(pan(distance, fov, height * 2.0), delta * 0.5);
                let tan_ratio = 34.0_f32.to_radians().tan() / 17.0_f32.to_radians().tan();
                close(
                    (pan(distance, fov * 2.0, height) - delta * tan_ratio).magnitude(),
                    0.0,
                );
            }
        }
        let top_right = camera_pan_delta(-FRAC_PI_2, 1.56, 100.0, 34.0, 600.0, 1.0, 0.0);
        assert!(top_right[0] < 0.0 && top_right[1].abs() < 1e-6 && top_right[2] == 0.0);
    }

    #[test]
    fn camera_pan_rejects_non_finite_inputs() {
        for axis in 0..7 {
            for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let mut args = [0.78, 0.55, 100.0, 34.0, 600.0, 28.0, 19.0];
                args[axis] = invalid;
                let [yaw, pitch, distance, fov, height, dx, dy] = args;
                assert_eq!(
                    camera_pan_delta(yaw, pitch, distance, fov, height, dx, dy),
                    [0.0; 3]
                );
            }
        }
    }

    fn test_camera() -> Camera {
        Camera::new_perspective(
            Viewport::new_at_origo(800, 600),
            Vec3::new(0.0, 0.0, 100.0),
            Vec3::zero(),
            Vec3::new(0.0, 1.0, 0.0),
            three_d::degrees(34.0),
            1.0,
            500.0,
        )
    }

    #[test]
    fn projects_centered_and_offcenter_points_with_top_left_y_inversion() {
        let camera = test_camera();
        let vp = camera.projection() * camera.view();

        let center = project_point(vp, 800.0, 600.0, [0.0, 0.0, 0.0]);
        assert_eq!(center[2], 1.0);
        assert!((center[0] - 400.0).abs() < 1e-3);
        assert!((center[1] - 300.0).abs() < 1e-3);

        // Positive world Y is up in camera space, so top-left CSS Y must be smaller (< 300).
        // Positive world X is right, so CSS X must be larger (> 400).
        let upper_right = project_point(vp, 800.0, 600.0, [10.0, 10.0, 0.0]);
        assert_eq!(upper_right[2], 1.0);
        assert!(upper_right[0] > 400.0);
        assert!(upper_right[1] < 300.0);

        let lower_left = project_point(vp, 800.0, 600.0, [-10.0, -10.0, 0.0]);
        assert_eq!(lower_left[2], 1.0);
        assert!(lower_left[0] < 400.0);
        assert!(lower_left[1] > 300.0);
    }

    #[test]
    fn hides_behind_camera_near_clipped_degenerate_and_non_finite_points() {
        let camera = test_camera();
        let vp = camera.projection() * camera.view();

        // Behind the camera (eye at z=100 looking toward z=0).
        let behind = project_point(vp, 800.0, 600.0, [0.0, 0.0, 150.0]);
        assert_eq!(behind, [0.0, 0.0, 0.0]);

        // At the camera eye plane (w == 0).
        let at_eye = project_point(vp, 800.0, 600.0, [0.0, 0.0, 100.0]);
        assert_eq!(at_eye, [0.0, 0.0, 0.0]);

        // Between eye and near plane (near = 1.0 -> z_world = 99.5 is in front of near).
        let in_front_of_near = project_point(vp, 800.0, 600.0, [0.0, 0.0, 99.5]);
        assert_eq!(in_front_of_near, [0.0, 0.0, 0.0]);

        // Exactly on the near plane (z_world = 99.0).
        let on_near = project_point(vp, 800.0, 600.0, [0.0, 0.0, 99.0]);
        assert_eq!(on_near[2], 1.0);
        assert!((on_near[0] - 400.0).abs() < 1e-2);
        assert!((on_near[1] - 300.0).abs() < 1e-2);

        // Non-finite inputs and degenerate viewport.
        assert_eq!(
            project_point(vp, 800.0, 600.0, [f32::NAN, 0.0, 0.0]),
            [0.0, 0.0, 0.0]
        );
        assert_eq!(
            project_point(vp, 800.0, 600.0, [f32::INFINITY, 0.0, 0.0]),
            [0.0, 0.0, 0.0]
        );
        assert_eq!(
            project_point(vp, 0.0, 600.0, [0.0, 0.0, 0.0]),
            [0.0, 0.0, 0.0]
        );
        assert_eq!(
            project_point(Mat4::zero(), 800.0, 600.0, [0.0, 0.0, 0.0]),
            [0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn projects_packed_coordinate_triplets() {
        let camera = test_camera();
        let vp = camera.projection() * camera.view();
        let packed =
            project_points_with_matrix(vp, 400.0, 300.0, &[0.0, 0.0, 0.0, 0.0, 0.0, 200.0, 1.0]);
        assert_eq!(packed.len(), 6);
        assert!((packed[0] - 200.0).abs() < 1e-3);
        assert!((packed[1] - 150.0).abs() < 1e-3);
        assert_eq!(packed[2], 1.0);
        assert_eq!(&packed[3..6], &[0.0, 0.0, 0.0]);
    }

    #[test]
    fn rejects_behind_camera_and_parallel_plane_intersections() {
        // Forward downward ray from z=50 hitting z=1.6.
        let hit = intersect_horizontal_plane([10.0, 20.0, 50.0], [0.0, 0.0, -1.0], 1.6);
        assert_eq!(hit, Some([10.0, 20.0, 1.6]));

        // Ray pointing upward (above horizon) — plane z=1.6 is behind the eye (t < 0).
        assert_eq!(
            intersect_horizontal_plane([10.0, 20.0, 50.0], [0.0, 1.0, 0.2], 1.6),
            None
        );

        // Ray origin already on the plane (t == 0).
        assert_eq!(
            intersect_horizontal_plane([0.0, 0.0, 1.6], [0.0, 0.0, -1.0], 1.6),
            None
        );

        // Parallel to the plane.
        assert_eq!(
            intersect_horizontal_plane([0.0, 0.0, 50.0], [1.0, 0.0, 0.0], 1.6),
            None
        );
    }

    #[test]
    fn parses_camera_pose_command_and_computes_continuous_up_vector() {
        let parsed = parse_camera_pose_command("pose:12.5,-8.0,1.6,-1.570796,1.570296,350.0,8.0")
            .expect("valid pose");
        assert_eq!(parsed.0, [12.5, -8.0, 1.6]);
        assert!((parsed.1 + std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        assert!((parsed.2 - 1.570296).abs() < 1e-4);
        assert_eq!(parsed.3, 350.0);
        assert_eq!(parsed.4, 8.0);
        assert!(parse_camera_pose_command("isometric").is_none());
        assert!(parse_camera_pose_command("pose:1,2,3,4,5,6").is_none());
        assert!(parse_camera_pose_command("pose:1,2,3,4,5,NaN,34").is_none());

        // Front/Side are axis-aligned elevations (pitch 0) orthogonal to Top/Bottom.
        assert_eq!(
            camera_view_preset_angles("front"),
            Some((-std::f32::consts::FRAC_PI_2, 0.0))
        );
        assert_eq!(camera_view_preset_angles("side"), Some((0.0, 0.0)));
        assert_eq!(camera_view_preset_angles("unknown"), None);
        for name in ["top", "bottom", "isometric", "front", "side"] {
            assert!(camera_view_preset_angles(name).is_some(), "{name}");
        }

        let top_up =
            camera_up_for_angles(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
        assert!(top_up[0].abs() < 1e-5);
        assert!((top_up[1] - 1.0).abs() < 1e-5);
        assert!(top_up[2].abs() < 1e-5);
    }
}

#[cfg(test)]
mod aabb_tests {
    use super::*;

    #[test]
    fn aabb_corners_enumerate_all_eight_extrema() {
        let min = Vec3::new(-2.0, 3.0, -5.0);
        let max = Vec3::new(4.0, 7.0, 1.0);
        let corners = aabb_corners(min, max);
        assert_eq!(corners.len(), 8);
        let mut lo = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
        let mut hi = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        for c in corners {
            lo.x = lo.x.min(c.x);
            lo.y = lo.y.min(c.y);
            lo.z = lo.z.min(c.z);
            hi.x = hi.x.max(c.x);
            hi.y = hi.y.max(c.y);
            hi.z = hi.z.max(c.z);
        }
        assert_eq!(lo, min);
        assert_eq!(hi, max);
    }

    #[test]
    fn ray_aabb_early_out_handles_hits_misses_flat_boxes_and_max_t() {
        let min = Vec3::new(-1.0, -2.0, 3.0);
        let max = Vec3::new(1.0, 2.0, 3.0); // Zero-thickness flat triangle slab at z=3.

        // Straight-down parallel ray hitting flat slab.
        assert!(ray_intersects_aabb(
            Vec3::new(0.0, 0.0, 10.0),
            Vec3::new(0.0, 0.0, -1.0),
            min,
            max,
            f32::INFINITY,
        ));
        // Straight-down ray missing in X.
        assert!(!ray_intersects_aabb(
            Vec3::new(2.0, 0.0, 10.0),
            Vec3::new(0.0, 0.0, -1.0),
            min,
            max,
            f32::INFINITY,
        ));
        // Closer hit already recorded at max_t = 5.0 (slab is at t = 7.0).
        assert!(!ray_intersects_aabb(
            Vec3::new(0.0, 0.0, 10.0),
            Vec3::new(0.0, 0.0, -1.0),
            min,
            max,
            5.0,
        ));
        // Slab behind ray origin.
        assert!(!ray_intersects_aabb(
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, -1.0),
            min,
            max,
            f32::INFINITY,
        ));
        // Ray starting inside a volumetric box.
        assert!(ray_intersects_aabb(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(-1.0, -1.0, -1.0),
            Vec3::new(1.0, 1.0, 1.0),
            0.5,
        ));
        // Grazing hit on an edge boundary.
        assert!(ray_intersects_aabb(
            Vec3::new(1.0, 2.0, 10.0),
            Vec3::new(0.0, 0.0, -1.0),
            min,
            max,
            f32::INFINITY,
        ));
    }
}

#[cfg(test)]
mod socket_explode_tests {
    use super::*;

    #[test]
    fn socketed_mcu_assemblies_lift_one_rank_off_the_pcb_toward_their_face() {
        // Representative PCB ranks: stacked rank 2 (-24) and unstacked (0).
        // Front MCUs (source + pins) lift +12 above the PCB; backside MCUs
        // drop -12 below it; strips and every other row ride the PCB rank.
        let cases: [(Option<&str>, bool, f32, f32); 14] = [
            (Some("mcu-reversed:left/U1"), false, 0.0, -12.0),
            (Some("mcu-reversed:left/U1"), true, 0.0, 12.0),
            (Some("mcu:left/U1"), false, -24.0, -12.0),
            (Some("mcu:left/U1"), true, -24.0, -36.0),
            (Some("mcu:mirror/left/U1"), true, -24.0, -36.0),
            (Some("mcu:left/U1"), false, 0.0, 12.0),
            (Some("mcu:left/U1"), true, 0.0, -12.0),
            (Some("pcb"), false, -24.0, -24.0),
            (Some("pcb"), true, -24.0, -24.0),
            (None, false, -24.0, -24.0),
            (None, true, 0.0, 0.0),
            // Decoys that must never lift: bare `mcu`, near-miss prefixes,
            // and empty groups ride the PCB rank on both faces.
            (Some("mcu"), false, -24.0, -24.0),
            (Some("mcux:left/U1"), true, -24.0, -24.0),
            (Some(""), true, 0.0, 0.0),
        ];
        for (group, back, pcb_explode, expected) in cases {
            let lift = mcu_model_lift_dir(group, back);
            assert_eq!(
                model_explode_with_mcu_lift(pcb_explode, lift),
                expected,
                "group {group:?} back={back} on PCB rank {pcb_explode}"
            );
        }
        assert_eq!(MCU_EXPLODE_LIFT_MM, 12.0);
        // One full rank of physical separation each way from the PCB.
        assert_eq!(model_explode_with_mcu_lift(-24.0, 1) - -24.0, 12.0,);
        assert_eq!(-24.0 - model_explode_with_mcu_lift(-24.0, -1), 12.0,);
    }
}
