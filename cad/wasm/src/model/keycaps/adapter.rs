// Existing preview IDs, placement and bounded cache around local mesh templates.

use super::super::common::{BodyMeshData, MeshData};
use super::{
    BoundedCache, empty_mesh,
    mesh_template::{KeycapMeshTemplate, add_triangle, build_keycap_mesh_template},
    validate,
};
use boardstudio_contracts::{KeycapSpec as Spec, Side};
use std::{cell::RefCell, rc::Rc};

const MAX_KEYCAPS_PER_REQUEST: usize = 4096;
const MAX_CACHED_TEMPLATES: usize = 64;
const MAX_CACHED_MESH_BYTES: usize = 8 * 1024 * 1024;
const MAX_CACHED_PRINTED_MESHES: usize = 128;
const MAX_CACHED_PRINTED_MESH_BYTES: usize = 16 * 1024 * 1024;

thread_local! {
    static CACHE: RefCell<BoundedCache<KeycapMeshTemplate>> =
        const { RefCell::new(BoundedCache::new(MAX_CACHED_TEMPLATES, MAX_CACHED_MESH_BYTES)) };
    static PRINTED_MESH_CACHE: RefCell<BoundedCache<Rc<MeshData>>> =
        const { RefCell::new(BoundedCache::new(MAX_CACHED_PRINTED_MESHES, MAX_CACHED_PRINTED_MESH_BYTES)) };
}

#[cfg(test)]
pub(super) fn clear_caches() {
    CACHE.with(|cache| cache.borrow_mut().clear());
    PRINTED_MESH_CACHE.with(|cache| cache.borrow_mut().clear());
    super::printing::clear_caches();
}

pub(super) fn build(specs: &[Spec]) -> Result<Vec<BodyMeshData>, String> {
    build_mode(specs, false)
}

pub(super) fn build_printable(specs: &[Spec]) -> Result<Vec<BodyMeshData>, String> {
    if specs.is_empty() {
        return Err("Printing requires at least one keycap".into());
    }
    build_mode(specs, true)
}

fn build_mode(specs: &[Spec], printable: bool) -> Result<Vec<BodyMeshData>, String> {
    if specs.len() > MAX_KEYCAPS_PER_REQUEST {
        return Err("At most 4096 keycaps can be built per request".into());
    }
    let mut bodies = Vec::new();
    for spec in specs {
        validate(spec)?;
        let geom_key = geometry_key(spec);

        if printable {
            let printed =
                match PRINTED_MESH_CACHE.with(|cache| cache.borrow_mut().get_cloned(&geom_key)) {
                    Some(cached) => cached,
                    None => {
                        let built =
                            Rc::new(super::printing::mesh_for_spec(spec, &geom_key).map_err(
                                |error| format!("Keycap '{}' print failed: {error}", spec.id),
                            )?);
                        let bytes = mesh_bytes(&built);
                        PRINTED_MESH_CACHE.with(|cache| {
                            cache
                                .borrow_mut()
                                .insert(geom_key.clone(), Rc::clone(&built), bytes)
                        });
                        built
                    }
                };
            let cap_mesh = placed_mesh(&printed, spec)?;
            bodies.push(BodyMeshData {
                id: format!("keycap:{}", spec.id),
                name: spec.reference.clone(),
                mesh: Rc::new(cap_mesh),
            });
            continue;
        }

        let key = template_key_for(&geom_key, spec);

        let template = match CACHE.with(|cache| cache.borrow_mut().take(&key)) {
            Some(template) => template,
            None => build_keycap_mesh_template(spec)?,
        };

        let placed = (|| -> Result<(MeshData, Option<MeshData>), String> {
            let cap_mesh = placed_mesh(&display_cap_mesh(&template), spec)?;
            let legend = template
                .legend
                .as_ref()
                .map(|legend| placed_mesh(legend, spec))
                .transpose()?;
            Ok((cap_mesh, legend))
        })();
        let (cap_mesh, legend_mesh) = match placed {
            Ok(meshes) => meshes,
            Err(error) => {
                // The red/cache-retention-red.log regression pins this cache reinsert.
                cache_template(key, template);
                return Err(error);
            }
        };

        bodies.push(BodyMeshData {
            id: format!("keycap:{}", spec.id),
            name: spec.reference.clone(),
            mesh: Rc::new(cap_mesh),
        });
        if let Some(legend) = legend_mesh {
            bodies.push(BodyMeshData {
                id: format!("keycap-legend:{}", spec.id),
                name: format!("{} legend", spec.reference),
                mesh: Rc::new(legend),
            });
        }

        cache_template(key, template);
    }
    Ok(bodies)
}

pub fn geometry_key(spec: &Spec) -> String {
    format!(
        "{:?}",
        (
            &spec.mount,
            &spec.size,
            &spec.top_size,
            spec.height,
            spec.tilt,
            spec.dish_depth,
            spec.spherical,
            spec.wall_thickness,
        )
    )
}

fn template_key_for(geom_key: &str, spec: &Spec) -> String {
    format!("{geom_key}|{:?}", spec.legend)
}

#[cfg(test)]
fn template_key(spec: &Spec) -> String {
    let geom_key = geometry_key(spec);
    template_key_for(&geom_key, spec)
}

fn mesh_bytes(mesh: &MeshData) -> usize {
    (mesh.positions.len() + mesh.normals.len()) * 4
}

fn template_bytes(template: &KeycapMeshTemplate) -> usize {
    mesh_bytes(&template.shell)
        + mesh_bytes(&template.stem)
        + mesh_bytes(&template.socket)
        + template.legend.as_ref().map(mesh_bytes).unwrap_or(0)
}

fn cache_template(key: String, template: KeycapMeshTemplate) {
    let bytes = template_bytes(&template);
    CACHE.with(|cache| cache.borrow_mut().insert(key, template, bytes));
}

/// Keep shell, stems and socket floors as separate triangle components. They
/// share one existing preview body identity, but are never joined as a print mesh.
fn display_cap_mesh(template: &KeycapMeshTemplate) -> MeshData {
    let mut output = empty_mesh();
    append_mesh(&mut output, &template.shell);
    append_mesh(&mut output, &template.stem);
    append_mesh(&mut output, &template.socket);
    output
}

fn append_mesh(output: &mut MeshData, input: &MeshData) {
    output.positions.extend_from_slice(&input.positions);
    output.normals.extend_from_slice(&input.normals);
}

fn placed_mesh(mesh: &MeshData, spec: &Spec) -> Result<MeshData, String> {
    if mesh.positions.len() != mesh.normals.len() {
        return Err("Placed keycap mesh has mismatched position and normal buffers".into());
    }
    if !mesh.positions.len().is_multiple_of(9) {
        return Err("Placed keycap mesh does not contain complete triangles".into());
    }

    let angle = spec.pose.rotation.to_radians();
    let (sin, cos) = angle.sin_cos();
    let side_sign = if spec.side == Side::Back { -1.0 } else { 1.0 };
    let transform = |point: [f32; 3], normal: bool| {
        let x = f64::from(point[0]);
        let y = f64::from(point[1]) * side_sign;
        let z = f64::from(point[2]) * side_sign;
        [
            x * cos - y * sin + if normal { 0.0 } else { spec.pose.at.x },
            x * sin + y * cos + if normal { 0.0 } else { spec.pose.at.y },
            z + if normal { 0.0 } else { spec.z },
        ]
    };

    let mut output = MeshData {
        positions: Vec::with_capacity(mesh.positions.len()),
        normals: Vec::with_capacity(mesh.normals.len()),
    };
    let mut checked = empty_mesh();
    for (positions, normals) in mesh
        .positions
        .as_chunks::<9>()
        .0
        .iter()
        .zip(mesh.normals.as_chunks::<9>().0.iter())
    {
        let points = [0, 1, 2].map(|vertex| {
            let start = vertex * 3;
            transform(
                [positions[start], positions[start + 1], positions[start + 2]],
                false,
            )
        });
        checked.positions.clear();
        checked.normals.clear();
        add_triangle(&mut checked, points).map_err(|error| {
            format!("Placed keycap geometry is unusable at f32 render precision: {error}")
        })?;
        output.positions.extend_from_slice(&checked.positions);

        for vertex in 0..3 {
            let start = vertex * 3;
            let normal = transform(
                [normals[start], normals[start + 1], normals[start + 2]],
                true,
            )
            .map(|coordinate| coordinate as f32);
            output.normals.extend_from_slice(&normal);
        }
    }

    if output
        .positions
        .iter()
        .chain(&output.normals)
        .any(|coordinate| !coordinate.is_finite())
    {
        return Err("Placed keycap mesh contains non-finite f32 values".into());
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::super::test_support::assert_finite_mesh;
    use super::*;
    use boardstudio_contracts::{KeycapMount, KeycapProfile, Pose2, Vec2};

    fn spec() -> Spec {
        Spec {
            id: "adapter".into(),
            reference: "A1".into(),
            profile: KeycapProfile::Dsa,
            mount: KeycapMount::Mx,
            row: 3,
            size: Vec2 { x: 18.2, y: 18.2 },
            top_size: Vec2 { x: 13.2, y: 13.2 },
            height: 7.5,
            tilt: 0.0,
            dish_depth: 0.5,
            spherical: true,
            wall_thickness: 1.2,
            pose: Pose2 {
                at: Vec2::default(),
                rotation: 0.0,
            },
            side: Side::Front,
            z: 10.0,
            travel: 4.0,
            legend: "O".into(),
            color: "#eeeeee".into(),
            legend_color: "#222222".into(),
        }
    }

    fn flat_g20() -> Spec {
        let mut spec = spec();
        spec.profile = KeycapProfile::G20;
        spec.height = 6.5;
        spec.dish_depth = 0.0;
        spec.spherical = false;
        spec.legend = "A1".into();
        spec
    }

    #[test]
    fn preview_keeps_cap_and_legend_ids_and_cached_local_geometry() {
        let mut first = spec();
        first.pose.at.x = 30.0;
        let first_bodies = build(&[first.clone()]).expect("valid preview");
        assert_eq!(first_bodies.len(), 2);
        assert_eq!(first_bodies[0].id, "keycap:adapter");
        assert_eq!(first_bodies[1].id, "keycap-legend:adapter");
        assert_eq!(first_bodies[0].name, "A1");
        assert_eq!(first_bodies[1].name, "A1 legend");
        assert!(!first_bodies[0].mesh.positions.is_empty());
        assert_eq!(
            first_bodies[0].mesh.positions.len(),
            first_bodies[0].mesh.normals.len()
        );

        let original_x = first_bodies[0].mesh.positions[0];
        let mut moved = first;
        moved.pose.at.x += 10.0;
        moved.z += 2.0;
        let moved_bodies = build(&[moved]).expect("cached local template remains reusable");
        assert!((moved_bodies[0].mesh.positions[0] - original_x - 10.0).abs() < 1e-5);
        assert!(
            (moved_bodies[1].mesh.positions[2] - first_bodies[1].mesh.positions[2] - 2.0).abs()
                < 1e-5
        );
    }

    #[test]
    fn preview_applies_back_side_rotation_and_translation_to_points_and_normals() {
        let mut keycap = spec();
        keycap.pose = Pose2 {
            at: Vec2 { x: 7.0, y: -4.0 },
            rotation: 90.0,
        };
        keycap.side = Side::Back;
        keycap.z = 3.0;
        let local = build_keycap_mesh_template(&keycap).expect("valid local template");
        let mut local_cap = display_cap_mesh(&local);
        let preview = build(&[keycap.clone()]).expect("valid placed preview");
        let (sin, cos) = keycap.pose.rotation.to_radians().sin_cos();
        let sign = -1.0;
        let point = [
            f64::from(local_cap.positions[0]),
            f64::from(local_cap.positions[1]) * sign,
            f64::from(local_cap.positions[2]) * sign,
        ];
        let expected = [
            (point[0] * cos - point[1] * sin + keycap.pose.at.x) as f32,
            (point[0] * sin + point[1] * cos + keycap.pose.at.y) as f32,
            (point[2] + keycap.z) as f32,
        ];
        assert_eq!(&preview[0].mesh.positions[..3], &expected);

        let normal = [
            f64::from(local_cap.normals[0]),
            f64::from(local_cap.normals[1]) * sign,
            f64::from(local_cap.normals[2]) * sign,
        ];
        let expected_normal = [
            (normal[0] * cos - normal[1] * sin) as f32,
            (normal[0] * sin + normal[1] * cos) as f32,
            normal[2] as f32,
        ];
        assert_eq!(&preview[0].mesh.normals[..3], &expected_normal);
        local_cap.positions.clear();
    }

    #[test]
    fn preview_rejects_over_limit_and_preserves_mount_components_in_cap_payload() {
        let mut cap = spec();
        cap.legend.clear();
        let template = build_keycap_mesh_template(&cap).expect("valid cap template");
        let shell_vertices = template.shell.positions.len();
        let mount_vertices = template.stem.positions.len() + template.socket.positions.len();
        let bodies = build(std::slice::from_ref(&cap)).expect("valid preview");
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0].id, "keycap:adapter");
        assert_eq!(
            bodies[0].mesh.positions.len(),
            shell_vertices + mount_vertices
        );

        let too_many = vec![cap; MAX_KEYCAPS_PER_REQUEST + 1];
        assert!(matches!(
            build(&too_many),
            Err(ref message) if message.contains("At most 4096")
        ));
    }

    #[test]
    fn cache_hit_revalidates_pose_and_travel_and_returns_finite_meshes() {
        let mut valid = spec();
        valid.size.x = 19.31;
        valid.top_size.x = 14.31;
        valid.height = 8.21;
        valid.legend = "A1".into();
        let warmed = build(std::slice::from_ref(&valid)).expect("warm valid template");
        assert_eq!(warmed.len(), 2);

        let mut invalid_pose = valid.clone();
        invalid_pose.pose.at.x = f64::NAN;
        assert_eq!(template_key(&valid), template_key(&invalid_pose));
        let pose_result = build(&[invalid_pose]);

        let mut invalid_travel = valid.clone();
        invalid_travel.travel = f64::NAN;
        assert_eq!(template_key(&valid), template_key(&invalid_travel));
        let travel_result = build(&[invalid_travel]);

        assert!(
            pose_result.is_err(),
            "a cached keycap must reject non-finite placement before returning meshes"
        );
        assert!(
            travel_result.is_err(),
            "a cached keycap must reject non-finite travel before returning meshes"
        );

        let mut moved = valid;
        moved.pose.at.x = 17.0;
        moved.pose.at.y = -4.0;
        moved.pose.rotation = 31.0;
        moved.z = 2.25;
        let cached = build(&[moved]).expect("valid moved cache hit");
        assert_eq!(cached.len(), 2);
        for body in &cached {
            assert_finite_mesh(&body.mesh);
        }
    }

    #[test]
    fn placement_rejects_f32_overflow_and_render_precision_collapse() {
        let mut overflow = flat_g20();
        overflow.pose.at.x = 1.0e300;
        let overflow_result = build(&[overflow]);

        let valid = flat_g20();
        let warmed = build(std::slice::from_ref(&valid)).expect("warm valid template");
        assert_eq!(warmed.len(), 2);
        for body in &warmed {
            assert_finite_mesh(&body.mesh);
        }

        let mut collapsed = valid.clone();
        collapsed.pose.at.x = 1.0e10;
        let key = template_key(&valid);
        assert_eq!(key, template_key(&collapsed));
        let collapse_result = build(&[collapsed]);
        let cached_after_rejection = CACHE.with(|cache| cache.borrow().contains(&key));

        assert!(
            matches!(overflow_result, Err(ref message) if message.contains("render precision")),
            "finite placement that overflows f32 must be rejected"
        );
        assert!(
            matches!(collapse_result, Err(ref message) if message.contains("render precision")),
            "finite placement that collapses a triangle at f32 precision must be rejected"
        );
        assert!(
            cached_after_rejection,
            "a failed placement must preserve the valid local template in cache"
        );
    }

    #[test]
    fn printable_cache_reuses_identical_cap_across_poses_and_legends_and_clears() {
        clear_caches();
        let first = flat_g20();
        let mut second = first.clone();
        second.id = "adapter-2".into();
        second.reference = "A2".into();
        second.legend = "Esc".into();
        second.color = "#111111".into();
        second.legend_color = "#ffffff".into();
        second.pose.at.x = 19.05;
        second.pose.at.y = -19.05;
        second.pose.rotation = 90.0;
        second.z = 5.0;

        let batch = build_printable(&[first.clone(), second.clone()]).expect("printable batch");
        assert_eq!(batch.len(), 2);
        let key = geometry_key(&first);
        assert!(PRINTED_MESH_CACHE.with(|cache| cache.borrow().contains(&key)));
        assert_eq!(PRINTED_MESH_CACHE.with(|cache| cache.borrow().len()), 1);

        clear_caches();
        assert!(!PRINTED_MESH_CACHE.with(|cache| cache.borrow().contains(&key)));
        let uncached_second = build_printable(&[second]).expect("uncached second cap");
        assert_eq!(
            batch[1]
                .mesh
                .positions
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            uncached_second[0]
                .mesh
                .positions
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
        );
        assert_eq!(
            batch[1]
                .mesh
                .normals
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            uncached_second[0]
                .mesh
                .normals
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
        );
    }

    #[test]
    fn geometry_key_ignores_unused_profile_and_row_metadata() {
        let first = spec();
        let mut second = first.clone();
        second.profile = KeycapProfile::Sa;
        second.row = 1;
        assert_eq!(geometry_key(&first), geometry_key(&second));
        assert_eq!(template_key(&first), template_key(&second));
    }
}
