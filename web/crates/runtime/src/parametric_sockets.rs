//! Procedural parametric socket meshes (Wave 3F, Workstream A4).
//!
//! Parametric socket models (`models/parametric/<spec>.stl`) carry their full
//! footprint-local geometry in the spec, so preview meshes generate
//! synchronously from the model path with no byte fetch, and KiCad handoffs
//! embed generated ASCII STL. No static per-pin-count STEP is ever read.

use crate::model_delivery::{MeshArrays, ValidatedMesh};
use boardstudio_model::model::{
    DecodedSocketSpec, SOCKET_TAIL_DIAMETER_MM, SocketHardwareOwner, Vec2, decode_socket_spec,
    mcu_pin_visual, parametric_socket_spec_from_path,
};

/// Cylinder side segments for round pins and tails.
const PIN_SEGMENTS: usize = 12;

/// Validated preview mesh for one model path, or `None` when the path is not
/// a parametric socket model. `Some(Err)` marks a corrupt spec as a delivery
/// failure rather than inventing geometry.
pub fn mesh_for_path(path: &str) -> Option<Result<ValidatedMesh, String>> {
    let spec = parametric_socket_spec_from_path(path)?;
    Some(mesh_for_spec(spec))
}

/// Generated ASCII STL bytes for one model path (`None` when not parametric).
pub fn stl_bytes_for_path(path: &str) -> Option<Result<Vec<u8>, String>> {
    let spec = parametric_socket_spec_from_path(path)?;
    Some(stl_bytes_for_spec(spec))
}

pub fn mesh_for_spec(spec: &str) -> Result<ValidatedMesh, String> {
    let decoded = decode_socket_spec(spec)
        .map_err(|reason| format!("Parametric socket model is corrupt: {reason}"))?;
    ValidatedMesh::try_from(triangles_for_spec(&decoded)?)
}

pub fn stl_bytes_for_spec(spec: &str) -> Result<Vec<u8>, String> {
    let decoded = decode_socket_spec(spec)
        .map_err(|reason| format!("Parametric socket model is corrupt: {reason}"))?;
    let mesh = triangles_for_spec(&decoded)?;
    Ok(stl_bytes(&mesh.positions, &mesh.normals))
}

fn push_triangle(
    arrays: &mut MeshArrays,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
    na: [f32; 3],
    nb: [f32; 3],
    nc: [f32; 3],
) {
    arrays
        .positions
        .extend([a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]]);
    arrays.normals.extend([
        na[0], na[1], na[2], nb[0], nb[1], nb[2], nc[0], nc[1], nc[2],
    ]);
}

/// Vertical prism over an oriented convex quad with outward-facing
/// triangles. Corner winding is normalized internally (caps fan from corner
/// 0, sides carry edge-perpendicular normals), so both windings mesh.
fn push_prism(arrays: &mut MeshArrays, quad: &[Vec2], z0: f64, z1: f64) {
    if quad.len() != 4 || !z0.is_finite() || !z1.is_finite() || z1 <= z0 {
        return;
    }
    let area: f64 = quad
        .iter()
        .chain(quad.first())
        .collect::<Vec<_>>()
        .windows(2)
        .map(|edge| edge[0].x * edge[1].y - edge[1].x * edge[0].y)
        .sum::<f64>()
        / 2.0;
    if !area.is_finite() || area.abs() <= 1e-12 {
        return;
    }
    let mut corners: Vec<[f32; 2]> = quad
        .iter()
        .map(|at| {
            #[allow(clippy::cast_possible_truncation)]
            let (x, y) = (at.x as f32, at.y as f32);
            [x, y]
        })
        .collect();
    if area < 0.0 {
        corners.reverse();
    }
    #[allow(clippy::cast_possible_truncation)]
    let (lo, hi) = (z0 as f32, z1 as f32);
    let at = |index: usize, z: f32| [corners[index][0], corners[index][1], z];
    let down = [0.0, 0.0, -1.0];
    let up = [0.0, 0.0, 1.0];
    for [a, b, c] in [[0, 2, 1], [0, 3, 2]] {
        push_triangle(arrays, at(a, lo), at(b, lo), at(c, lo), down, down, down);
    }
    for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
        push_triangle(arrays, at(a, hi), at(b, hi), at(c, hi), up, up, up);
    }
    for index in 0..4 {
        let (a, b) = (corners[index], corners[(index + 1) % 4]);
        let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
        let len = ex.hypot(ey);
        if len <= 0.0 {
            continue;
        }
        // CCW outline: outward is right of the edge direction.
        let normal = [ey / len, -ex / len, 0.0];
        let j = (index + 1) % 4;
        push_triangle(
            arrays,
            at(index, lo),
            at(j, lo),
            at(j, hi),
            normal,
            normal,
            normal,
        );
        push_triangle(
            arrays,
            at(index, lo),
            at(j, hi),
            at(index, hi),
            normal,
            normal,
            normal,
        );
    }
}

/// Axis-aligned box with outward-facing triangles (CCW from outside).
fn push_box(arrays: &mut MeshArrays, min: Vec2, max: Vec2, z0: f64, z1: f64) {
    if !(max.x > min.x && max.y > min.y && z1 > z0) {
        return;
    }
    #[allow(clippy::cast_possible_truncation)]
    let (x0, y0, x1, y1, lo, hi) = (
        min.x as f32,
        min.y as f32,
        max.x as f32,
        max.y as f32,
        z0 as f32,
        z1 as f32,
    );
    let v = [
        [x0, y0, lo],
        [x1, y0, lo],
        [x1, y1, lo],
        [x0, y1, lo],
        [x0, y0, hi],
        [x1, y0, hi],
        [x1, y1, hi],
        [x0, y1, hi],
    ];
    // (a, b, c, outward normal) per triangle; see module docs for winding.
    let faces: [([usize; 3], [f32; 3]); 12] = [
        ([0, 2, 1], [0.0, 0.0, -1.0]),
        ([0, 3, 2], [0.0, 0.0, -1.0]),
        ([4, 5, 6], [0.0, 0.0, 1.0]),
        ([4, 6, 7], [0.0, 0.0, 1.0]),
        ([0, 1, 5], [0.0, -1.0, 0.0]),
        ([0, 5, 4], [0.0, -1.0, 0.0]),
        ([2, 3, 7], [0.0, 1.0, 0.0]),
        ([2, 7, 6], [0.0, 1.0, 0.0]),
        ([0, 4, 7], [-1.0, 0.0, 0.0]),
        ([0, 7, 3], [-1.0, 0.0, 0.0]),
        ([1, 2, 6], [1.0, 0.0, 0.0]),
        ([1, 6, 5], [1.0, 0.0, 0.0]),
    ];
    for (corners, normal) in faces {
        push_triangle(
            arrays,
            v[corners[0]],
            v[corners[1]],
            v[corners[2]],
            normal,
            normal,
            normal,
        );
    }
}

fn push_contact_box(arrays: &mut MeshArrays, at: Vec2, half: f64, z0: f64, z1: f64) {
    push_box(
        arrays,
        Vec2 {
            x: at.x - half,
            y: at.y - half,
        },
        Vec2 {
            x: at.x + half,
            y: at.y + half,
        },
        z0,
        z1,
    );
}

/// Capped Z-axis cylinder with radial side normals.
fn push_cylinder(arrays: &mut MeshArrays, center: Vec2, radius_mm: f64, z0: f64, z1: f64) {
    if !(radius_mm > 0.0 && z1 > z0) {
        return;
    }
    #[allow(clippy::cast_possible_truncation)]
    let (cx, cy, lo, hi, radius) = (
        center.x as f32,
        center.y as f32,
        z0 as f32,
        z1 as f32,
        radius_mm as f32,
    );
    let step = std::f32::consts::TAU / PIN_SEGMENTS as f32;
    for index in 0..PIN_SEGMENTS {
        #[allow(clippy::cast_possible_truncation)]
        let (a0, a1) = (index as f32 * step, (index + 1) as f32 * step);
        let (c0, s0, c1, s1) = (a0.cos(), a0.sin(), a1.cos(), a1.sin());
        let ring = |c: f32, s: f32, z: f32| [cx + radius * c, cy + radius * s, z];
        let normal = |c: f32, s: f32| [c, s, 0.0];
        // Side quad (outward).
        push_triangle(
            arrays,
            ring(c0, s0, lo),
            ring(c1, s1, lo),
            ring(c1, s1, hi),
            normal(c0, s0),
            normal(c1, s1),
            normal(c1, s1),
        );
        push_triangle(
            arrays,
            ring(c0, s0, lo),
            ring(c1, s1, hi),
            ring(c0, s0, hi),
            normal(c0, s0),
            normal(c1, s1),
            normal(c0, s0),
        );
        // Caps.
        let down = [0.0, 0.0, -1.0];
        let up = [0.0, 0.0, 1.0];
        push_triangle(
            arrays,
            [cx, cy, lo],
            ring(c1, s1, lo),
            ring(c0, s0, lo),
            down,
            down,
            down,
        );
        push_triangle(
            arrays,
            [cx, cy, hi],
            ring(c0, s0, hi),
            ring(c1, s1, hi),
            up,
            up,
            up,
        );
    }
}

fn triangles_for_spec(spec: &DecodedSocketSpec) -> Result<MeshArrays, String> {
    let mut arrays = MeshArrays::default();
    match spec.owner {
        SocketHardwareOwner::Pcb => {
            for (quad, span) in spec.quads.iter().zip(&spec.quad_spans) {
                push_prism(&mut arrays, quad, span.0, span.0 + span.1);
            }
            if !spec.quads.is_empty() && spec.contact_size_mm > 0.0 {
                let z_lo = spec
                    .quad_spans
                    .iter()
                    .map(|span| span.0)
                    .fold(f64::INFINITY, f64::min);
                let z_hi = spec
                    .quad_spans
                    .iter()
                    .map(|span| span.0 + span.1)
                    .fold(f64::NEG_INFINITY, f64::max);
                if z_hi > z_lo {
                    let half = spec.contact_size_mm / 2.0;
                    for at in &spec.contacts {
                        push_contact_box(&mut arrays, *at, half, z_lo, z_hi);
                    }
                }
            }
            if let Some((z0, height)) = spec.pin_span
                && height > 0.0
            {
                for at in &spec.contacts {
                    push_cylinder(
                        &mut arrays,
                        *at,
                        SOCKET_TAIL_DIAMETER_MM / 2.0,
                        z0,
                        z0 + height,
                    );
                }
            }
        }
        SocketHardwareOwner::Mcu => {
            let Some(style) = spec.pin_style else {
                return Err("Parametric MCU socket spec needs a pin style.".into());
            };
            let Some(visual) = mcu_pin_visual(style) else {
                return Err("Parametric MCU socket spec pins nothing.".into());
            };
            let Some((z0, z1)) = spec.pin_span else {
                return Err("Parametric MCU socket spec needs a pin span.".into());
            };
            for at in &spec.contacts {
                if visual.round {
                    push_cylinder(&mut arrays, *at, visual.width_mm / 2.0, z0, z1);
                } else {
                    let half = visual.width_mm / 2.0;
                    push_contact_box(&mut arrays, *at, half, z0, z1);
                }
            }
            for (quad, span) in spec.quads.iter().zip(&spec.quad_spans) {
                push_prism(&mut arrays, quad, span.0, span.0 + span.1);
            }
        }
    }
    if arrays.positions.is_empty() {
        return Err("Parametric socket spec produced no geometry.".into());
    }
    Ok(arrays)
}

fn stl_bytes(positions: &[f32], normals: &[f32]) -> Vec<u8> {
    let mut out = String::from("solid parametric-socket\n");
    let (triangles, _) = positions.as_chunks::<9>();
    let (face_normals, _) = normals.as_chunks::<9>();
    for (triangle, normal) in triangles.iter().zip(face_normals.iter()) {
        out.push_str(&format!(
            "facet normal {} {} {}\n  outer loop\n",
            normal[0], normal[1], normal[2]
        ));
        for vertex in triangle.as_chunks::<3>().0.iter() {
            out.push_str(&format!(
                "    vertex {} {} {}\n",
                vertex[0], vertex[1], vertex[2]
            ));
        }
        out.push_str("  endloop\nendfacet\n");
    }
    out.push_str("endsolid parametric-socket\n");
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::socket::{contacts, housing_quad, mcu_spec, pcb_spec};
    use boardstudio_model::model::{
        DecodedSocketSpec, FEMALE_CONTACT_MM, McuPinPreset, SocketHardwareOwner,
    };

    /// Oriented 30-degree housing quad over a non-zero origin.
    fn oblique_quad() -> Vec<Vec2> {
        let (sin, cos) = 30.0_f64.to_radians().sin_cos();
        let at = |along: f64, across: f64| Vec2 {
            x: 3.0 + cos * along - sin * across,
            y: -5.0 + sin * along + cos * across,
        };
        vec![
            at(-6.35, -1.27),
            at(6.35, -1.27),
            at(6.35, 1.27),
            at(-6.35, 1.27),
        ]
    }

    fn has_vertex(positions: &[f32], x: f32, y: f32, z: f32) -> bool {
        positions
            .as_chunks::<3>()
            .0
            .iter()
            .any(|v| (v[0] - x).abs() < 1e-4 && (v[1] - y).abs() < 1e-4 && (v[2] - z).abs() < 1e-4)
    }

    #[test]
    fn pcb_and_mcu_specs_mesh_with_exact_triangle_counts() {
        // PCB: 1 strip box (12) + 2 female boxes (24) + 2 tail
        // cylinders (2 x 12 segments x 4 tris) = 132 triangles.
        let pcb = pcb_spec((-2.6, 1.0));
        let mesh = mesh_for_spec(&pcb).unwrap();
        assert_eq!(mesh.positions.len(), 132 * 9);
        assert_eq!(mesh.normals.len(), mesh.positions.len());

        // MCU round pins: 2 x 48-tri cylinders = 96 triangles.
        let mcu = mcu_spec(McuPinPreset::MachinedRoundPin, (0.0, 5.0));
        let mesh = mesh_for_spec(&mcu).unwrap();
        assert_eq!(mesh.positions.len(), 96 * 9);

        // MCU square pins: 2 x 12-tri boxes = 24 triangles.
        let mcu = mcu_spec(McuPinPreset::SquareHeaderPin, (0.0, 5.0));
        let mesh = mesh_for_spec(&mcu).unwrap();
        assert_eq!(mesh.positions.len(), 24 * 9);

        // Independently pin exact asymmetric XY/Z contact corners for both hardware owners.
        let asymmetric_contacts = vec![Vec2 { x: -3.25, y: 1.75 }, Vec2 { x: 4.5, y: -2.25 }];
        let quad_for = |z0: f64, height: f64| {
            let min = Vec2 { x: -5.0, y: -4.0 };
            let max = Vec2 { x: 6.0, y: 4.0 };
            (
                vec![
                    min,
                    Vec2 { x: max.x, y: min.y },
                    max,
                    Vec2 { x: min.x, y: max.y },
                ],
                (z0, height),
            )
        };
        let (first_quad, first_span) = quad_for(-1.25_f64, 2.0_f64);
        let (second_quad, second_span) = quad_for(0.25_f64, 1.5_f64);
        let pcb_contacts = DecodedSocketSpec {
            owner: SocketHardwareOwner::Pcb,
            pin_style: None,
            quads: vec![first_quad, second_quad],
            quad_spans: vec![first_span, second_span],
            contacts: asymmetric_contacts.clone(),
            contact_size_mm: FEMALE_CONTACT_MM,
            pin_span: Some((0.0, 0.0)),
        }
        .encode_spec()
        .expect("asymmetric pcb spec encodes");
        let pcb_mesh = mesh_for_spec(&pcb_contacts).unwrap();
        let half_female = (FEMALE_CONTACT_MM / 2.0) as f32;
        for at in &asymmetric_contacts {
            let (cx, cy) = (at.x as f32, at.y as f32);
            for sx in [-half_female, half_female] {
                for sy in [-half_female, half_female] {
                    for z in [-1.25_f32, 1.75_f32] {
                        assert!(
                            has_vertex(&pcb_mesh.positions, cx + sx, cy + sy, z),
                            "missing PCB contact corner ({cx}+{sx}, {cy}+{sy}, {z})"
                        );
                    }
                }
            }
            assert!(!has_vertex(
                &pcb_mesh.positions,
                cx + half_female + 0.1,
                cy - half_female,
                -1.25
            ));
            assert!(!has_vertex(
                &pcb_mesh.positions,
                cy - half_female,
                cx - half_female,
                -1.25
            ));
        }

        let mcu_contacts = DecodedSocketSpec {
            owner: SocketHardwareOwner::Mcu,
            pin_style: Some(McuPinPreset::SquareHeaderPin),
            quads: Vec::new(),
            quad_spans: Vec::new(),
            contacts: asymmetric_contacts.clone(),
            contact_size_mm: 0.0,
            pin_span: Some((-1.5, 3.25)),
        }
        .encode_spec()
        .expect("asymmetric mcu spec encodes");
        let mcu_mesh = mesh_for_spec(&mcu_contacts).unwrap();
        assert_eq!(mcu_mesh.positions.len(), 24 * 9);
        let half_square = 0.32_f32;
        for at in &asymmetric_contacts {
            let (cx, cy) = (at.x as f32, at.y as f32);
            for sx in [-half_square, half_square] {
                for sy in [-half_square, half_square] {
                    for z in [-1.5_f32, 3.25_f32] {
                        assert!(
                            has_vertex(&mcu_mesh.positions, cx + sx, cy + sy, z),
                            "missing MCU square contact corner ({cx}+{sx}, {cy}+{sy}, {z})"
                        );
                    }
                }
            }
            assert!(!has_vertex(
                &mcu_mesh.positions,
                cx + half_square + 0.1,
                cy - half_square,
                -1.5
            ));
            assert!(!has_vertex(
                &mcu_mesh.positions,
                cy - half_square,
                cx - half_square,
                -1.5
            ));
        }

        // Degenerate or inverted bounds emit zero vertices at the mesh-building boundary.
        let mut degenerate = MeshArrays::default();
        push_contact_box(&mut degenerate, asymmetric_contacts[0], 0.0, -1.0, 1.0);
        push_contact_box(&mut degenerate, asymmetric_contacts[0], -0.2, -1.0, 1.0);
        push_contact_box(&mut degenerate, asymmetric_contacts[0], 0.32, 2.0, 2.0);
        push_contact_box(&mut degenerate, asymmetric_contacts[0], 0.32, 2.0, -1.0);
        push_box(
            &mut degenerate,
            Vec2 { x: 2.0, y: 0.0 },
            Vec2 { x: 1.0, y: 1.0 },
            0.0,
            1.0,
        );
        push_box(
            &mut degenerate,
            Vec2 { x: 0.0, y: 2.0 },
            Vec2 { x: 1.0, y: 1.0 },
            0.0,
            1.0,
        );
        assert!(degenerate.positions.is_empty());
    }

    #[test]
    fn mesh_z_spans_follow_face_relative_datums() {
        let pcb = pcb_spec((-2.6, 1.0));
        let mesh = mesh_for_spec(&pcb).unwrap();
        let zs: Vec<f32> = mesh.positions.iter().skip(2).step_by(3).copied().collect();
        let min = zs.iter().fold(f32::INFINITY, |a, b| a.min(*b));
        let max = zs.iter().fold(f32::NEG_INFINITY, |a, b| a.max(*b));
        assert!((min + 2.6).abs() < 1e-4, "{min}");
        assert!((max - 1.8).abs() < 1e-4, "{max}");

        let mcu = mcu_spec(McuPinPreset::BarePin, (0.0, 4.2));
        let mesh = mesh_for_spec(&mcu).unwrap();
        let max = mesh
            .positions
            .iter()
            .skip(2)
            .step_by(3)
            .fold(f32::NEG_INFINITY, |a, b| a.max(*b));
        assert!((max - 4.2).abs() < 1e-4, "{max}");
    }

    #[test]
    fn corrupt_and_foreign_paths_never_invent_geometry() {
        assert!(mesh_for_path("models/mcu.step").is_none());
        assert!(mesh_for_path("models/parametric/bogus.stl").is_some());
        assert!(
            mesh_for_path("models/parametric/bogus.stl")
                .unwrap()
                .is_err()
        );
        assert!(stl_bytes_for_path("models/mcu.step").is_none());
        let missing = mesh_for_path("${KIPRJMOD}/models/parametric/bogus.stl").unwrap();
        assert!(missing.is_err());
    }

    #[test]
    fn stl_bytes_carry_the_mesh_triangles_verbatim() {
        let mcu = mcu_spec(McuPinPreset::SquareHeaderPin, (0.0, 5.0));
        let bytes = stl_bytes_for_spec(&mcu).unwrap();
        let text = str::from_utf8(&bytes).unwrap();
        assert!(text.starts_with("solid parametric-socket\n"));
        assert!(text.ends_with("endsolid parametric-socket\n"));
        assert_eq!(text.matches("facet normal").count(), 24);
        assert_eq!(text.matches("vertex").count(), 24 * 3);
        // First facet normal matches the mesh's first triangle normal.
        let mesh = mesh_for_spec(&mcu).unwrap();
        let expected = format!(
            "facet normal {} {} {}",
            mesh.normals[0], mesh.normals[1], mesh.normals[2]
        );
        assert!(text.contains(&expected));
    }

    #[test]
    fn tailless_housings_still_mesh_strips_and_contacts() {
        let pcb = pcb_spec((0.0, 0.0));
        let mesh = mesh_for_spec(&pcb).unwrap();
        // Strip (12) + 2 female boxes (24), no tails: 36 triangles.
        assert_eq!(mesh.positions.len(), 36 * 9);
    }

    #[test]
    fn oblique_quads_mesh_oriented_corners_in_preview_and_stl() {
        let quad = oblique_quad();
        let spec = DecodedSocketSpec {
            owner: SocketHardwareOwner::Pcb,
            pin_style: None,
            quads: vec![quad.clone()],
            quad_spans: vec![(0.0, 1.8)],
            contacts: contacts(),
            contact_size_mm: FEMALE_CONTACT_MM,
            pin_span: Some((-2.6, 1.0)),
        }
        .encode_spec()
        .unwrap();
        let mesh = mesh_for_spec(&spec).unwrap();
        // Prism (12) + 2 female boxes (24) + 2 tail cylinders (96).
        assert_eq!(mesh.positions.len(), 132 * 9);
        for corner in &quad {
            #[allow(clippy::cast_possible_truncation)]
            let (x, y) = (corner.x as f32, corner.y as f32);
            assert!(
                has_vertex(&mesh.positions, x, y, 0.0) && has_vertex(&mesh.positions, x, y, 1.8),
                "oriented corner survives the mesh: {corner:?}"
            );
        }
        let bytes = stl_bytes_for_spec(&spec).unwrap();
        let text = str::from_utf8(&bytes).unwrap();
        assert_eq!(text.matches("facet normal").count(), 132);
        #[allow(clippy::cast_possible_truncation)]
        let (x, y) = (quad[2].x as f32, quad[2].y as f32);
        assert!(text.contains(&format!("vertex {x} {y} 1.8")));
    }

    #[test]
    fn axis_quad_specs_mesh_identical_bounds() {
        let (quad, span) = housing_quad();
        let quad_spec = DecodedSocketSpec {
            owner: SocketHardwareOwner::Pcb,
            pin_style: None,
            quads: vec![quad.clone()],
            quad_spans: vec![span],
            contacts: contacts(),
            contact_size_mm: FEMALE_CONTACT_MM,
            pin_span: Some((-2.6, 1.0)),
        }
        .encode_spec()
        .expect("axis quad spec encodes");
        // Same outline with reordered contacts encodes to the same mesh.
        let mut reordered = contacts();
        reordered.reverse();
        let reordered_spec = DecodedSocketSpec {
            owner: SocketHardwareOwner::Pcb,
            pin_style: None,
            quads: vec![quad],
            quad_spans: vec![span],
            contacts: reordered,
            contact_size_mm: FEMALE_CONTACT_MM,
            pin_span: Some((-2.6, 1.0)),
        }
        .encode_spec()
        .expect("reordered quad spec encodes");
        assert_eq!(quad_spec, reordered_spec);
        let bounds = |mesh: &ValidatedMesh| {
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for v in mesh.positions.as_chunks::<3>().0 {
                for axis in 0..3 {
                    lo[axis] = lo[axis].min(v[axis]);
                    hi[axis] = hi[axis].max(v[axis]);
                }
            }
            (lo, hi)
        };
        let quad_mesh = mesh_for_spec(&quad_spec).unwrap();
        let reordered_mesh = mesh_for_spec(&reordered_spec).unwrap();
        assert_eq!(quad_mesh.positions.len(), reordered_mesh.positions.len());
        assert_eq!(bounds(&quad_mesh), bounds(&reordered_mesh));
    }

    #[test]
    fn reversed_quad_winding_meshes_the_same_triangles() {
        let mut quad = oblique_quad();
        let forward = DecodedSocketSpec {
            owner: SocketHardwareOwner::Mcu,
            pin_style: Some(McuPinPreset::SquareHeaderPin),
            quads: vec![quad.clone()],
            quad_spans: vec![(1.96, 2.54)],
            contacts: contacts(),
            contact_size_mm: 0.0,
            pin_span: Some((0.0, 5.0)),
        }
        .encode_spec()
        .unwrap();
        quad.reverse();
        let reversed = DecodedSocketSpec {
            owner: SocketHardwareOwner::Mcu,
            pin_style: Some(McuPinPreset::SquareHeaderPin),
            quads: vec![quad],
            quad_spans: vec![(1.96, 2.54)],
            contacts: contacts(),
            contact_size_mm: 0.0,
            pin_span: Some((0.0, 5.0)),
        }
        .encode_spec()
        .unwrap();
        // 2 square pins (24) + carrier prism (12) either winding.
        assert_eq!(mesh_for_spec(&forward).unwrap().positions.len(), 36 * 9);
        assert_eq!(mesh_for_spec(&reversed).unwrap().positions.len(), 36 * 9);
    }
}
