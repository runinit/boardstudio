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
            for (rect, span) in spec.rects.iter().zip(&spec.rect_spans) {
                push_box(&mut arrays, rect[0], rect[1], span.0, span.0 + span.1);
            }
            if !spec.rects.is_empty() && spec.contact_size_mm > 0.0 {
                let z_lo = spec
                    .rect_spans
                    .iter()
                    .map(|span| span.0)
                    .fold(f64::INFINITY, f64::min);
                let z_hi = spec
                    .rect_spans
                    .iter()
                    .map(|span| span.0 + span.1)
                    .fold(f64::NEG_INFINITY, f64::max);
                if z_hi > z_lo {
                    let half = spec.contact_size_mm / 2.0;
                    for at in &spec.contacts {
                        push_box(
                            &mut arrays,
                            Vec2 {
                                x: at.x - half,
                                y: at.y - half,
                            },
                            Vec2 {
                                x: at.x + half,
                                y: at.y + half,
                            },
                            z_lo,
                            z_hi,
                        );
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
                    push_box(
                        &mut arrays,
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
            }
            for (rect, span) in spec.rects.iter().zip(&spec.rect_spans) {
                push_box(&mut arrays, rect[0], rect[1], span.0, span.0 + span.1);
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
    use boardstudio_model::model::{McuPinPreset, encode_mcu_spec, encode_pcb_spec};

    fn contacts() -> Vec<Vec2> {
        vec![Vec2 { x: -7.62, y: 12.7 }, Vec2 { x: -7.62, y: 10.16 }]
    }

    fn housing() -> Vec<([Vec2; 2], f64, f64)> {
        vec![(
            [Vec2 { x: -8.89, y: 8.89 }, Vec2 { x: -6.35, y: 13.97 }],
            0.0,
            1.8,
        )]
    }

    #[test]
    fn pcb_and_mcu_specs_mesh_with_exact_triangle_counts() {
        // PCB: 1 strip box (12) + 2 female boxes (24) + 2 tail
        // cylinders (2 x 12 segments x 4 tris) = 132 triangles.
        let pcb = encode_pcb_spec(&housing(), &contacts(), (-2.6, 1.0));
        let mesh = mesh_for_spec(&pcb).unwrap();
        assert_eq!(mesh.positions.len(), 132 * 9);
        assert_eq!(mesh.normals.len(), mesh.positions.len());

        // MCU round pins: 2 x 48-tri cylinders = 96 triangles.
        let mcu =
            encode_mcu_spec(McuPinPreset::MachinedRoundPin, (0.0, 5.0), &[], &contacts()).unwrap();
        let mesh = mesh_for_spec(&mcu).unwrap();
        assert_eq!(mesh.positions.len(), 96 * 9);

        // MCU square pins: 2 x 12-tri boxes = 24 triangles.
        let mcu =
            encode_mcu_spec(McuPinPreset::SquareHeaderPin, (0.0, 5.0), &[], &contacts()).unwrap();
        let mesh = mesh_for_spec(&mcu).unwrap();
        assert_eq!(mesh.positions.len(), 24 * 9);
    }

    #[test]
    fn mesh_z_spans_follow_face_relative_datums() {
        let pcb = encode_pcb_spec(&housing(), &contacts(), (-2.6, 1.0));
        let mesh = mesh_for_spec(&pcb).unwrap();
        let zs: Vec<f32> = mesh.positions.iter().skip(2).step_by(3).copied().collect();
        let min = zs.iter().fold(f32::INFINITY, |a, b| a.min(*b));
        let max = zs.iter().fold(f32::NEG_INFINITY, |a, b| a.max(*b));
        assert!((min + 2.6).abs() < 1e-4, "{min}");
        assert!((max - 1.8).abs() < 1e-4, "{max}");

        let mcu = encode_mcu_spec(McuPinPreset::BarePin, (0.0, 4.2), &[], &contacts()).unwrap();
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
        let mcu =
            encode_mcu_spec(McuPinPreset::SquareHeaderPin, (0.0, 5.0), &[], &contacts()).unwrap();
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
        let pcb = encode_pcb_spec(&housing(), &contacts(), (0.0, 0.0));
        let mesh = mesh_for_spec(&pcb).unwrap();
        // Strip (12) + 2 female boxes (24), no tails: 36 triangles.
        assert_eq!(mesh.positions.len(), 36 * 9);
    }
}
