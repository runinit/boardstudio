//! Deduplicated blank keycap STL files and key-ID mapping manifest (`keycaps.json`).
use crate::mechanical_package::{
    mechanical_filename_component, mechanical_stl, push_mechanical_file,
};
use boardstudio_model::model::{KeycapMount, KeycapProfile, KeycapSpec, Vec2};
use boardstudio_web_host::cad_jobs::{CadMesh, CadResult};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeycapPackageMember {
    pub id: String,
    pub reference: String,
}

#[derive(Clone, Debug)]
pub(crate) struct KeycapPackageGroup {
    pub representative: KeycapSpec,
    pub keys: Vec<KeycapPackageMember>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct KeycapPackageEntry<'a> {
    id: String,
    name: String,
    file: String,
    count: usize,
    profile: KeycapProfile,
    mount: KeycapMount,
    row: u8,
    size: Vec2,
    keys: &'a [KeycapPackageMember],
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct KeycapPackageManifest<'a> {
    revision: u64,
    units: &'static str,
    total_keys: usize,
    keycaps: Vec<KeycapPackageEntry<'a>>,
}

fn profile_label(profile: KeycapProfile) -> &'static str {
    match profile {
        KeycapProfile::Cherry => "cherry",
        KeycapProfile::Oem => "oem",
        KeycapProfile::Dcs => "dcs",
        KeycapProfile::Dsa => "dsa",
        KeycapProfile::Sa => "sa",
        KeycapProfile::HiPro => "hi-pro",
        KeycapProfile::G20 => "g20",
        KeycapProfile::Choc => "choc",
    }
}

fn mount_label(mount: KeycapMount) -> &'static str {
    match mount {
        KeycapMount::Mx => "mx",
        KeycapMount::ChocV1 => "choc-v1",
        KeycapMount::ChocV2 => "choc-v2",
        KeycapMount::Alps => "alps",
    }
}

fn format_mm(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    let formatted = format!("{rounded:.2}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub(crate) fn files(
    result: CadResult,
    groups: &[KeycapPackageGroup],
) -> Result<Vec<(String, Vec<u8>)>, String> {
    if result.bodies.is_empty() || !result.step.is_empty() || result.bodies.len() != groups.len() {
        return Err("Keycap printing requires fused mesh bodies without STEP data.".into());
    }
    let mut files = Vec::new();
    let mut paths = BTreeSet::new();
    let mut body_ids = BTreeSet::new();
    let mut member_ids = BTreeSet::new();
    let mut manifest = Vec::with_capacity(groups.len());
    let mut total_keys = 0usize;

    for (index, (body, group)) in result.bodies.into_iter().zip(groups).enumerate() {
        let expected_body_id = format!("keycap:{}", group.representative.id);
        if !body.id.starts_with("keycap:")
            || body.id == "keycap:"
            || body.id != expected_body_id
            || !body_ids.insert(body.id.clone())
            || body.name.trim().is_empty()
            || body.positions.is_empty()
            || body
                .positions
                .iter()
                .chain(body.normals.iter())
                .any(|x| !x.is_finite())
            || group.keys.is_empty()
            || group
                .keys
                .iter()
                .any(|member| member.id.trim().is_empty() || !member_ids.insert(member.id.as_str()))
        {
            return Err("Keycap print bodies are missing, duplicated or malformed.".into());
        }
        let spec = &group.representative;
        let count = group.keys.len();
        total_keys += count;
        let profile = profile_label(spec.profile);
        let mount = mount_label(spec.mount);
        let size_label = format!("{}x{}mm", format_mm(spec.size.x), format_mm(spec.size.y));
        let slug = mechanical_filename_component(&format!(
            "{profile}-{mount}-r{}-{size_label}-x{count}",
            spec.row
        ));
        let path = format!("keycaps/{:04}-{slug}.stl", index + 1);
        let mesh = CadMesh {
            positions: body.positions.to_vec(),
            normals: body.normals.to_vec(),
        };
        verify_print_mesh(&mesh)?;
        push_mechanical_file(&mut files, &mut paths, path.clone(), mechanical_stl(&mesh)?)?;
        manifest.push(KeycapPackageEntry {
            id: format!("keycap-type-{:04}", index + 1),
            name: format!("{profile} {mount} R{} {size_label}", spec.row),
            file: path,
            count,
            profile: spec.profile,
            mount: spec.mount,
            row: spec.row,
            size: spec.size,
            keys: &group.keys,
        });
    }
    push_mechanical_file(
        &mut files,
        &mut paths,
        "keycaps.json".into(),
        serde_json::to_vec_pretty(&KeycapPackageManifest {
            revision: result.revision,
            units: "mm",
            total_keys,
            keycaps: manifest,
        })
        .map_err(|error| error.to_string())?,
    )?;
    Ok(files)
}

fn verify_print_mesh(mesh: &CadMesh) -> Result<(), String> {
    let bad = || "Keycap STL requires one closed, outward-oriented material mesh.".to_owned();
    if !mesh.positions.len().is_multiple_of(9) || mesh.positions.len() != mesh.normals.len() {
        return Err(bad());
    }
    let origin = [mesh.positions[0], mesh.positions[1], mesh.positions[2]].map(f64::from);
    let mut edges = BTreeMap::new();
    let mut vertex_stars = BTreeMap::new();
    let key = |point: [f32; 3]| point.map(|x| if x == 0.0 { 0 } else { x.to_bits() });
    let mut volume = 0.0;
    for (index, triangle) in mesh.positions.as_chunks::<9>().0.iter().enumerate() {
        let points = [0, 1, 2].map(|i| [triangle[3 * i], triangle[3 * i + 1], triangle[3 * i + 2]]);
        let keys = points.map(key);
        for edge in 0..3 {
            let a = keys[edge];
            let b = keys[(edge + 1) % 3];
            if a == b || edges.insert((a, b), (index, edge)).is_some() {
                return Err(bad());
            }
            vertex_stars.entry(a).or_insert((b, 0usize)).1 += 1;
        }
        let [a, b, c] = points.map(|p| {
            [
                f64::from(p[0]) - origin[0],
                f64::from(p[1]) - origin[1],
                f64::from(p[2]) - origin[2],
            ]
        });
        volume += a[0] * (b[1] * c[2] - b[2] * c[1])
            + a[1] * (b[2] * c[0] - b[0] * c[2])
            + a[2] * (b[0] * c[1] - b[1] * c[0]);
    }
    if !volume.is_finite() || volume <= 0.0 {
        return Err(bad());
    }
    let count = mesh.positions.len() / 9;
    let mut neighbours = vec![[0; 3]; count];
    for (&(a, b), &(triangle, edge)) in &edges {
        let &(other, _) = edges.get(&(b, a)).ok_or_else(bad)?;
        neighbours[triangle][edge] = other;
    }
    // A closed edge graph can still have two surface fans pinched at one vertex.
    for (&vertex, &(first, degree)) in &vertex_stars {
        let mut next = first;
        for step in 0..degree {
            let &(triangle, edge) = edges.get(&(vertex, next)).ok_or_else(bad)?;
            let base = triangle * 9 + ((edge + 2) % 3) * 3;
            next = key([
                mesh.positions[base],
                mesh.positions[base + 1],
                mesh.positions[base + 2],
            ]);
            if next == first && step + 1 != degree {
                return Err(bad());
            }
        }
        if next != first {
            return Err(bad());
        }
    }
    let mut seen = vec![false; count];
    let mut pending = vec![0];
    while let Some(triangle) = pending.pop() {
        if !seen[triangle] {
            seen[triangle] = true;
            pending.extend(neighbours[triangle]);
        }
    }
    if seen.iter().any(|seen| !seen) {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::{Pose2, Side};
    use boardstudio_web_host::cad_jobs::CadBodyMesh;

    fn sample_spec(id: &str, reference: &str, row: u8, width: f64) -> KeycapSpec {
        KeycapSpec {
            id: id.into(),
            reference: reference.into(),
            profile: KeycapProfile::Cherry,
            mount: KeycapMount::Mx,
            row,
            size: Vec2 { x: width, y: 18.2 },
            top_size: Vec2 {
                x: width - 5.0,
                y: 13.2,
            },
            height: 8.5,
            tilt: 0.0,
            dish_depth: 0.55,
            spherical: false,
            wall_thickness: 1.2,
            pose: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            z: 0.0,
            travel: 4.0,
            legend: String::new(),
            color: "#e8e4dc".into(),
            legend_color: "#202630".into(),
        }
    }

    fn closed_tetrahedron_body(id: &str, name: &str) -> CadBodyMesh {
        CadBodyMesh {
            id: id.into(),
            name: name.into(),
            positions: vec![
                0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0.,
                0., 0., 1., 0., 1., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1.,
            ]
            .into(),
            normals: vec![
                0., 0., -1., 0., 0., -1., 0., 0., -1., 0., -1., 0., 0., -1., 0., 0., -1., 0., -1.,
                0., 0., -1., 0., 0., -1., 0., 0., 0.57735026, 0.57735026, 0.57735026, 0.57735026,
                0.57735026, 0.57735026, 0.57735026, 0.57735026, 0.57735026,
            ]
            .into(),
            edge_starts: None,
            edge_ends: None,
        }
    }

    #[test]
    fn printable_package_retains_ids_units_and_binary_stl_triangles() {
        let group = KeycapPackageGroup {
            representative: sample_spec("key-1", "SW/1", 1, 18.2),
            keys: vec![
                KeycapPackageMember {
                    id: "key-1".into(),
                    reference: "SW/1".into(),
                },
                KeycapPackageMember {
                    id: "key-2".into(),
                    reference: "SW/2".into(),
                },
            ],
        };
        let result = CadResult {
            revision: 7,
            bodies: vec![closed_tetrahedron_body("keycap:key-1", "SW/1")],
            ..CadResult::default()
        };
        let mut open = result.clone();
        open.bodies[0].positions = open.bodies[0].positions[..9].into();
        open.bodies[0].normals = open.bodies[0].normals[..9].into();
        assert!(
            files(open, std::slice::from_ref(&group)).is_err(),
            "open preview triangles must not become printable STL"
        );
        let mut disconnected = result.clone();
        let positions = disconnected.bodies[0]
            .positions
            .iter()
            .enumerate()
            .map(|(i, x)| if i % 3 == 0 { x + 10.0 } else { *x })
            .collect::<Vec<_>>();
        disconnected.bodies[0].positions = disconnected.bodies[0]
            .positions
            .iter()
            .chain(&positions)
            .copied()
            .collect();
        disconnected.bodies[0].normals = disconnected.bodies[0]
            .normals
            .iter()
            .chain(disconnected.bodies[0].normals.iter())
            .copied()
            .collect();
        assert!(
            files(disconnected, std::slice::from_ref(&group)).is_err(),
            "separate closed display components are not one print body"
        );
        let output = files(result, std::slice::from_ref(&group)).unwrap();
        assert_eq!(output.len(), 2);
        assert_eq!(output[0].0, "keycaps/0001-cherry-mx-r1-18-2x18-2mm-x2.stl");
        let bytes = &output[0].1;
        assert_eq!(
            bytes.len(),
            284,
            "84-byte header plus four 50-byte triangles"
        );
        assert_eq!(u32::from_le_bytes(bytes[80..84].try_into().unwrap()), 4);
        assert_eq!(f32::from_le_bytes(bytes[96..100].try_into().unwrap()), 0.0);
        assert_eq!(f32::from_le_bytes(bytes[112..116].try_into().unwrap()), 1.0);
        let manifest: serde_json::Value = serde_json::from_slice(&output[1].1).unwrap();
        assert_eq!(manifest["revision"], 7);
        assert_eq!(manifest["units"], "mm");
        assert_eq!(manifest["totalKeys"], 2);
        assert_eq!(manifest["keycaps"][0]["id"], "keycap-type-0001");
        assert_eq!(manifest["keycaps"][0]["name"], "cherry mx R1 18.2x18.2mm");
        assert_eq!(manifest["keycaps"][0]["file"], output[0].0);
        assert_eq!(manifest["keycaps"][0]["count"], 2);
        assert_eq!(manifest["keycaps"][0]["profile"], "cherry");
        assert_eq!(manifest["keycaps"][0]["mount"], "mx");
        assert_eq!(manifest["keycaps"][0]["row"], 1);
        assert_eq!(manifest["keycaps"][0]["size"]["x"], 18.2);
        assert_eq!(manifest["keycaps"][0]["size"]["y"], 18.2);
        assert_eq!(
            manifest["keycaps"][0]["keys"],
            serde_json::json!([
                {"id": "key-1", "reference": "SW/1"},
                {"id": "key-2", "reference": "SW/2"}
            ])
        );
        assert!(files(CadResult::default(), &[]).is_err());
    }
}
