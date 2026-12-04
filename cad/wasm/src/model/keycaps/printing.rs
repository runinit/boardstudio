//! One connected material mesh per printed keycap; display socket fans are excluded.
#[cfg(test)]
use super::mesh_template::KeycapMeshTemplate;
use super::{
    BoundedCache, MeshData, lettering,
    mesh_template::{add_triangle, build_shell_and_stem_meshes},
};
use boardstudio_contracts::KeycapSpec;
use manifold_rust::{
    linalg::{Vec2, Vec3},
    manifold::Manifold,
    types::{BooleanEngine, Error, MeshGL64, Polygons},
};
use std::{cell::RefCell, rc::Rc};

/// A 10 nm simplification tolerance removes the measured near-collinear union slivers where
/// legends graze the dish; retained material and relief are checked for the regression fixtures.
const SIMPLIFY_TOLERANCE_MM: f64 = 1e-5;

const LEGEND_EDGE_MM: f64 = 0.4;
const LEGEND_EXTRUDE_HEIGHT_MM: f64 = 0.01;
const LEGEND_EXTRUDE_MID_Z: f64 = LEGEND_EXTRUDE_HEIGHT_MM * 0.5;
const MAX_CACHED_SHELL_STEM_SOLIDS: usize = 64;
const ESTIMATED_BYTES_PER_MANIFOLD_TRI: usize = 200;
const MAX_CACHED_SHELL_STEM_BYTES: usize = 16 * 1024 * 1024;

thread_local! {
    static SHELL_STEM_CACHE: RefCell<BoundedCache<Rc<Manifold>>> =
        const { RefCell::new(BoundedCache::new(MAX_CACHED_SHELL_STEM_SOLIDS, MAX_CACHED_SHELL_STEM_BYTES)) };
}

#[cfg(any(test, not(target_arch = "wasm32")))]
pub(super) fn clear_caches() {
    SHELL_STEM_CACHE.with(|cache| cache.borrow_mut().clear());
}

fn shell_stem_bytes(solid: &Manifold) -> usize {
    solid
        .num_tri()
        .saturating_mul(ESTIMATED_BYTES_PER_MANIFOLD_TRI)
}

#[cfg(test)]
pub(super) fn mesh(template: &KeycapMeshTemplate, spec: &KeycapSpec) -> Result<MeshData, String> {
    let shell_stem = Rc::new(build_shell_stem(&template.shell, &template.stem)?);
    mesh_from_shell_stem(&shell_stem, spec)
}

#[cfg(test)]
pub(super) fn mesh_cached(
    template: &KeycapMeshTemplate,
    spec: &KeycapSpec,
    geometry_key: &str,
) -> Result<MeshData, String> {
    let shell_stem = cached_shell_stem(geometry_key, || {
        build_shell_stem(&template.shell, &template.stem)
    })?;
    mesh_from_shell_stem(&shell_stem, spec)
}

pub(super) fn mesh_for_spec(spec: &KeycapSpec, geometry_key: &str) -> Result<MeshData, String> {
    let shell_stem = cached_shell_stem(geometry_key, || {
        let (shell, stem) = build_shell_and_stem_meshes(spec)?;
        build_shell_stem(&shell, &stem)
    })?;
    mesh_from_shell_stem(&shell_stem, spec)
}

fn cached_shell_stem(
    geometry_key: &str,
    build: impl FnOnce() -> Result<Manifold, String>,
) -> Result<Rc<Manifold>, String> {
    if let Some(cached) = SHELL_STEM_CACHE.with(|cache| cache.borrow_mut().get_cloned(geometry_key))
    {
        return Ok(cached);
    }
    let built = Rc::new(build()?);
    let cost = shell_stem_bytes(&built);
    SHELL_STEM_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .insert(geometry_key.to_owned(), Rc::clone(&built), cost);
    });
    Ok(built)
}

fn mesh_from_shell_stem(shell_stem: &Manifold, spec: &KeycapSpec) -> Result<MeshData, String> {
    let result = if let Some(legend) = legend_solid(spec)? {
        // Use Auto so Manifold checks self-intersections (cached on shell_stem) before
        // picking Exact; fall back to Robust if Auto/Exact fails or emits fragile f32 triangles.
        let auto = shell_stem.union_with_engine(&legend, BooleanEngine::Auto);
        if auto.status() == Error::NoError && auto.num_tri() > 0 {
            let simplified = auto.simplify(SIMPLIFY_TOLERANCE_MM);
            if let Ok(mesh) = extract_and_validate_mesh(&simplified)
                && !has_fragile_f32_triangle(&mesh)
            {
                return Ok(mesh);
            }
        }
        let robust = shell_stem.union_with_engine(&legend, BooleanEngine::Robust);
        if robust.status() != Error::NoError || robust.num_tri() == 0 {
            return Err(format!("Mesh union failed: {:?}", robust.status()));
        }
        robust.simplify(SIMPLIFY_TOLERANCE_MM)
    } else {
        shell_stem.simplify(SIMPLIFY_TOLERANCE_MM)
    };
    extract_and_validate_mesh(&result)
}

fn has_fragile_f32_triangle(mesh: &MeshData) -> bool {
    // At keyboard extents up to ~512 mm, f32 ULP is ~6e-5 mm (half-ULP ~3e-5 mm);
    // triangles with altitude <= 3.5e-5 mm can flip orientation when placed at f32 precision.
    const MIN_SAFE_ALTITUDE_SQ: f64 = 3.5e-5 * 3.5e-5;
    for tri in mesh.positions.as_chunks::<9>().0 {
        let p = [0, 1, 2].map(|i| {
            [
                f64::from(tri[3 * i]),
                f64::from(tri[3 * i + 1]),
                f64::from(tri[3 * i + 2]),
            ]
        });
        let ab = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let ac = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        let bc = [p[2][0] - p[1][0], p[2][1] - p[1][1], p[2][2] - p[1][2]];
        let normal = [
            ab[1] * ac[2] - ab[2] * ac[1],
            ab[2] * ac[0] - ab[0] * ac[2],
            ab[0] * ac[1] - ab[1] * ac[0],
        ];
        let area2_sq = normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2];
        let max_edge_sq = (ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2])
            .max(ac[0] * ac[0] + ac[1] * ac[1] + ac[2] * ac[2])
            .max(bc[0] * bc[0] + bc[1] * bc[1] + bc[2] * bc[2]);
        if area2_sq <= MIN_SAFE_ALTITUDE_SQ * max_edge_sq {
            return true;
        }
    }
    false
}

fn extract_and_validate_mesh(result: &Manifold) -> Result<MeshData, String> {
    if result.status() != Error::NoError || result.num_tri() == 0 {
        return Err(format!("Mesh union failed: {:?}", result.status()));
    }
    let indexed = result.get_mesh_gl64(-1);
    if !is_single_connected_component(&indexed) {
        return Err("Printable keycap contains disconnected material".into());
    }
    let tri_count = indexed.tri_verts.len() / 3;
    let mut output = MeshData {
        positions: Vec::with_capacity(tri_count * 9),
        normals: Vec::with_capacity(tri_count * 9),
    };
    for triangle in indexed.tri_verts.as_chunks::<3>().0 {
        let points = [0, 1, 2].map(|i| {
            let base = triangle[i] as usize * indexed.num_prop as usize;
            [
                indexed.vert_properties[base],
                indexed.vert_properties[base + 1],
                indexed.vert_properties[base + 2],
            ]
        });
        add_triangle(&mut output, points)?;
    }
    Ok(output)
}

fn build_shell_stem(shell_mesh: &MeshData, stem_mesh: &MeshData) -> Result<Manifold, String> {
    let shell = import(shell_mesh)?;
    let stem = import(stem_mesh)?;
    let result = shell.union_with_engine(&stem, BooleanEngine::Auto);
    if result.status() != Error::NoError || result.num_tri() == 0 {
        return Err(format!("Mesh union failed: {:?}", result.status()));
    }
    Ok(result)
}

fn is_single_connected_component(indexed: &MeshGL64) -> bool {
    let stride = indexed.num_prop as usize;
    if stride < 3 || indexed.tri_verts.is_empty() || !indexed.tri_verts.len().is_multiple_of(3) {
        return false;
    }
    let num_vert = indexed.vert_properties.len() / stride;
    if num_vert == 0 {
        return false;
    }
    let mut parent: Vec<usize> = (0..num_vert).collect();
    let find = |parent: &mut [usize], mut x: usize| -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    };
    let unite = |parent: &mut [usize], a: usize, b: usize| {
        let ra = find(parent, a);
        let rb = find(parent, b);
        if ra != rb {
            parent[rb] = ra;
        }
    };
    for tri in indexed.tri_verts.as_chunks::<3>().0 {
        let [a, b, c] = tri.map(|v| v as usize);
        if a >= num_vert || b >= num_vert || c >= num_vert {
            return false;
        }
        unite(&mut parent, a, b);
        unite(&mut parent, b, c);
    }
    for (&from, &to) in indexed.merge_from_vert.iter().zip(&indexed.merge_to_vert) {
        let (a, b) = (from as usize, to as usize);
        if a < num_vert && b < num_vert {
            unite(&mut parent, a, b);
        }
    }
    let root = find(&mut parent, indexed.tri_verts[0] as usize);
    indexed
        .tri_verts
        .iter()
        .all(|&v| find(&mut parent, v as usize) == root)
}

/// The legend as an extruded outline whose top and bottom follow the roof. The display legend's
/// triangulated caps leave T-junctions at collinear outline points, so it is not a closed operand.
fn legend_solid(spec: &KeycapSpec) -> Result<Option<Manifold>, String> {
    let Some(contours) = lettering::print_contours(spec)? else {
        return Ok(None);
    };
    let polygons: Polygons = contours
        .iter()
        .map(|contour| contour.iter().map(|p| Vec2::new(p[0], p[1])).collect())
        .collect();
    let prism = Manifold::extrude(
        &polygons,
        LEGEND_EXTRUDE_HEIGHT_MM,
        0,
        0.0,
        Vec2::new(1.0, 1.0),
    );
    if prism.status() != Error::NoError || prism.num_tri() == 0 {
        return Err(format!("Invalid legend outline: {:?}", prism.status()));
    }
    // Chords of the outline's coarse caps would stand up to a few tenths of a millimetre above a
    // dished roof; edges of at most 0.4 mm keep the 0.03 mm relief within the roof's own chord error.
    // Flat/tilted planar roofs (`dish_depth == 0.0`) need no cap refinement, and extruding at
    // 0.01 mm height keeps vertical side-wall edges below `LEGEND_EDGE_MM` so they stay unsplit.
    // Cylindrical dishes (`!spec.spherical`) only curve in Y, so scaling X by 1/8 before
    // `refine_to_length` avoids splitting flat X spans while preserving <= 0.4 mm Y chords.
    let (refined, inv_x_scale) = if spec.dish_depth == 0.0 {
        (prism, 1.0)
    } else if !spec.spherical {
        (
            prism
                .scale(Vec3::new(0.125, 1.0, 1.0))
                .refine_to_length(LEGEND_EDGE_MM),
            8.0,
        )
    } else {
        (prism.refine_to_length(LEGEND_EDGE_MM), 1.0)
    };
    let solid = refined.warp(|vertex| {
        vertex.x *= inv_x_scale;
        let roof = lettering::roof_z(spec, vertex.x, vertex.y);
        vertex.z = if vertex.z > LEGEND_EXTRUDE_MID_Z {
            roof + lettering::RAISE_MM
        } else {
            roof - lettering::EMBED_MM
        };
    });
    if solid.status() != Error::NoError || solid.num_tri() == 0 {
        return Err(format!("Invalid legend solid: {:?}", solid.status()));
    }
    Ok(Some(solid))
}

fn import(mesh: &MeshData) -> Result<Manifold, String> {
    if mesh.positions.is_empty()
        || !mesh.positions.len().is_multiple_of(9)
        || mesh.positions.iter().any(|value| !value.is_finite())
    {
        return Err("Print operand must contain finite complete triangles".into());
    }
    let mut index_by_pos =
        std::collections::HashMap::<[u32; 3], u64>::with_capacity(mesh.positions.len() / 6);
    let mut vert_properties = Vec::with_capacity(mesh.positions.len() / 2);
    let mut tri_verts = Vec::with_capacity(mesh.positions.len() / 3);
    for vertex in mesh.positions.as_chunks::<3>().0 {
        let key = vertex.map(|v| if v == 0.0 { 0 } else { v.to_bits() });
        let index = match index_by_pos.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let idx = (vert_properties.len() / 3) as u64;
                vert_properties.extend(vertex.iter().copied().map(f64::from));
                *entry.insert(idx)
            }
        };
        tri_verts.push(index);
    }
    let indexed = MeshGL64 {
        num_prop: 3,
        vert_properties,
        tri_verts,
        ..MeshGL64::default()
    };
    let solid = Manifold::from_mesh_gl64_robust(&indexed);
    if solid.status() != Error::NoError || solid.num_tri() == 0 {
        return Err(format!("Invalid print operand: {:?}", solid.status()));
    }
    Ok(solid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::keycaps::mesh_template::build_keycap_mesh_template;
    use boardstudio_contracts::{KeycapMount, KeycapProfile, Pose2, Vec2};

    fn test_spec(legend: &str) -> KeycapSpec {
        KeycapSpec {
            id: "print-test".into(),
            reference: "K1".into(),
            profile: KeycapProfile::Dcs,
            mount: KeycapMount::Mx,
            row: 3,
            size: Vec2 { x: 18.2, y: 18.2 },
            top_size: Vec2 { x: 13.2, y: 13.2 },
            height: 8.5,
            tilt: 0.0,
            dish_depth: 0.6,
            spherical: false,
            wall_thickness: 1.2,
            pose: Pose2 {
                at: Vec2::default(),
                rotation: 0.0,
            },
            side: boardstudio_contracts::Side::Front,
            z: 0.0,
            travel: 4.0,
            legend: legend.into(),
            color: "#eeeeee".into(),
            legend_color: "#222222".into(),
        }
    }

    #[test]
    fn shell_stem_cache_reuses_geometry_across_legends_bit_identically() {
        clear_caches();
        let spec_a = test_spec("A");
        let spec_b = test_spec("B");
        let geom_key = "dcs-row3-1u";

        let template_a = build_keycap_mesh_template(&spec_a).expect("valid cap A");
        let template_b = build_keycap_mesh_template(&spec_b).expect("valid cap B");

        let uncached_b = mesh(&template_b, &spec_b).expect("uncached cap B");
        let _cached_a = mesh_cached(&template_a, &spec_a, geom_key).expect("cached cap A");
        assert!(SHELL_STEM_CACHE.with(|cache| cache.borrow().contains(geom_key)));
        let cached_b = mesh_cached(&template_b, &spec_b, geom_key).expect("cached cap B");

        assert_eq!(
            cached_b
                .positions
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            uncached_b
                .positions
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
        );
        assert_eq!(
            cached_b
                .normals
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            uncached_b
                .normals
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
        );
    }

    #[test]
    fn connected_component_check_rejects_disconnected_and_empty_meshes() {
        let single = MeshGL64 {
            num_prop: 3,
            vert_properties: vec![0.0; 12],
            tri_verts: vec![0, 1, 2, 1, 2, 3],
            ..MeshGL64::default()
        };
        assert!(is_single_connected_component(&single));

        let disconnected = MeshGL64 {
            num_prop: 3,
            vert_properties: vec![0.0; 18],
            tri_verts: vec![0, 1, 2, 3, 4, 5],
            ..MeshGL64::default()
        };
        assert!(!is_single_connected_component(&disconnected));

        let empty = MeshGL64::default();
        assert!(!is_single_connected_component(&empty));
    }

    #[test]
    fn shell_stem_cache_budgets_estimated_bytes_and_mesh_for_spec_matches_template() {
        clear_caches();
        let spec = test_spec("A");
        let geom_key = "dcs-1u-bytes";
        let from_spec = mesh_for_spec(&spec, geom_key).expect("mesh_for_spec");
        let cached_bytes = SHELL_STEM_CACHE.with(|cache| {
            let borrowed = cache.borrow();
            assert!(borrowed.contains(geom_key));
            borrowed.total_cost()
        });
        assert!(cached_bytes > 0);
        assert_eq!(cached_bytes % ESTIMATED_BYTES_PER_MANIFOLD_TRI, 0);
        assert!(cached_bytes <= MAX_CACHED_SHELL_STEM_BYTES);

        let template = build_keycap_mesh_template(&spec).expect("valid template");
        let from_template = mesh(&template, &spec).expect("mesh from template");
        assert_eq!(from_spec.positions.len(), from_template.positions.len());
    }
}
