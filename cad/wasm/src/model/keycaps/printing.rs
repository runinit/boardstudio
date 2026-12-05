//! One connected blank shell+stem mesh per printed keycap; display sockets and legends are excluded.
#[cfg(test)]
use super::mesh_template::KeycapMeshTemplate;
use super::{
    BoundedCache, MeshData, mesh_bytes,
    mesh_template::{add_triangle, build_shell_and_stem_meshes},
};
use boardstudio_contracts::KeycapSpec;
use manifold_rust::{
    manifold::Manifold,
    types::{BooleanEngine, Error, MeshGL64},
};
use std::{cell::RefCell, rc::Rc};

/// A 10 nm simplification tolerance removes near-collinear slivers from the shell-stem union.
const SIMPLIFY_TOLERANCE_MM: f64 = 1e-5;

const MAX_CACHED_PRINTED_MESHES: usize = 128;
const MAX_CACHED_PRINTED_MESH_BYTES: usize = 16 * 1024 * 1024;

thread_local! {
    static PRINTED_MESH_CACHE: RefCell<BoundedCache<Rc<MeshData>>> =
        const { RefCell::new(BoundedCache::new(MAX_CACHED_PRINTED_MESHES, MAX_CACHED_PRINTED_MESH_BYTES)) };
}

#[cfg(test)]
pub(super) fn clear_caches() {
    PRINTED_MESH_CACHE.with(|cache| cache.borrow_mut().clear());
}

#[cfg(test)]
pub(super) fn cache_contains(key: &str) -> bool {
    PRINTED_MESH_CACHE.with(|cache| cache.borrow().contains(key))
}

#[cfg(test)]
pub(super) fn cache_len() -> usize {
    PRINTED_MESH_CACHE.with(|cache| cache.borrow().len())
}

#[cfg(test)]
pub(super) fn mesh(template: &KeycapMeshTemplate) -> Result<MeshData, String> {
    let shell_stem = build_shell_stem(&template.shell, &template.stem)?;
    extract_and_validate_mesh(&shell_stem)
}

#[cfg(test)]
pub(super) fn mesh_cached(
    template: &KeycapMeshTemplate,
    geometry_key: &str,
) -> Result<Rc<MeshData>, String> {
    cached_printed_mesh(geometry_key, || {
        let shell_stem = build_shell_stem(&template.shell, &template.stem)?;
        extract_and_validate_mesh(&shell_stem)
    })
}

pub(super) fn mesh_for_spec(spec: &KeycapSpec, geometry_key: &str) -> Result<Rc<MeshData>, String> {
    cached_printed_mesh(geometry_key, || {
        let (shell, stem) = build_shell_and_stem_meshes(spec)?;
        let shell_stem = build_shell_stem(&shell, &stem)?;
        extract_and_validate_mesh(&shell_stem)
    })
}

fn cached_printed_mesh(
    geometry_key: &str,
    build: impl FnOnce() -> Result<MeshData, String>,
) -> Result<Rc<MeshData>, String> {
    if let Some(cached) =
        PRINTED_MESH_CACHE.with(|cache| cache.borrow_mut().get_cloned(geometry_key))
    {
        return Ok(cached);
    }
    let built = Rc::new(build()?);
    let bytes = mesh_bytes(&built);
    PRINTED_MESH_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .insert(geometry_key.to_owned(), Rc::clone(&built), bytes);
    });
    Ok(built)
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
        edge_starts: None,
        edge_ends: None,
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
    let result = shell
        .union_with_engine(&stem, BooleanEngine::Auto)
        .simplify(SIMPLIFY_TOLERANCE_MM);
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
    fn printed_mesh_cache_reuses_geometry_across_legends_bit_identically() {
        clear_caches();
        let spec_a = test_spec("A");
        let spec_b = test_spec("B");
        let geom_key = "dcs-row3-1u";

        let template_a = build_keycap_mesh_template(&spec_a).expect("valid cap A");
        let template_b = build_keycap_mesh_template(&spec_b).expect("valid cap B");

        let uncached_b = mesh(&template_b).expect("uncached cap B");
        let _cached_a = mesh_cached(&template_a, geom_key).expect("cached cap A");
        assert!(PRINTED_MESH_CACHE.with(|cache| cache.borrow().contains(geom_key)));
        let cached_b = mesh_cached(&template_b, geom_key).expect("cached cap B");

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
        let spec_blank = test_spec("");
        let for_a = mesh_for_spec(&spec_a, geom_key).expect("mesh_for_spec A");
        let for_blank = mesh_for_spec(&spec_blank, geom_key).expect("mesh_for_spec blank");
        assert_eq!(
            for_a
                .positions
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            for_blank
                .positions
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
    fn printed_mesh_cache_budgets_bytes_and_mesh_for_spec_matches_template() {
        clear_caches();
        let spec = test_spec("A");
        let geom_key = "dcs-1u-bytes";
        let from_spec = mesh_for_spec(&spec, geom_key).expect("mesh_for_spec");
        let cached_bytes = PRINTED_MESH_CACHE.with(|cache| {
            let borrowed = cache.borrow();
            assert!(borrowed.contains(geom_key));
            borrowed.total_cost()
        });
        assert_eq!(cached_bytes, mesh_bytes(&from_spec));
        assert!(cached_bytes > 0);
        assert!(cached_bytes <= MAX_CACHED_PRINTED_MESH_BYTES);

        let template = build_keycap_mesh_template(&spec).expect("valid template");
        let from_template = mesh(&template).expect("mesh from template");
        assert_eq!(from_spec.positions.len(), from_template.positions.len());
    }
}
