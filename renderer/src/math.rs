use three_d::{Mat4, Rad, SquareMatrix, Vec3, Vec4};

pub fn transform_point(transform: Mat4, point: [f32; 3]) -> [f32; 3] {
    let value = transform * Vec4::new(point[0], point[1], point[2], 1.0);
    [value.x, value.y, value.z]
}

pub fn component_model_transform(
    offset: [f32; 3],
    rotation: [f32; 3],
    scale: [f32; 3],
    back: bool,
) -> Mat4 {
    let side = if back {
        Mat4::from_nonuniform_scale(-1.0, 1.0, -1.0)
    } else {
        Mat4::identity()
    };
    let local = Mat4::from_translation(Vec3::new(offset[0], -offset[1], offset[2]))
        * Mat4::from_angle_z(Rad(rotation[2].to_radians()))
        * Mat4::from_angle_y(Rad(-rotation[1].to_radians()))
        * Mat4::from_angle_x(Rad(-rotation[0].to_radians()))
        * Mat4::from_nonuniform_scale(scale[0], scale[1], scale[2]);
    side * local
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
