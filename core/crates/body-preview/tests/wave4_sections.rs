//! Wave 4 section parity: real generated overlap/USB/wedge/seam/Sandwich bodies
//! must prepare and preview with matching sections (rigid/gasket skirts, tilted
//! wedge clip, seam seat, Sandwich open notch vs raised roof).

use boardstudio_body_preview::{PreviewMesh, PreviewOptions, mesh_body};
use boardstudio_contracts::{BodyOp, CaseBody, polygon_contains};
use boardstudio_core_kernel::{
    case::prepare as prepare_case, generators::catalogue, geometry2d::point_ring_distance,
};
use boardstudio_core_mechanical::mechanical::{dfm, placement, resolve};
use boardstudio_model::model::*;
use serde_json::json;

fn rect_contour(x0: f64, y0: f64, x1: f64, y1: f64) -> Contour {
    Contour {
        hole: false,
        points: vec![
            Vec2 { x: x0, y: y0 },
            Vec2 { x: x1, y: y0 },
            Vec2 { x: x1, y: y1 },
            Vec2 { x: x0, y: y1 },
        ],
    }
}

fn board(id: &str, part_ids: Vec<String>, thickness: f64) -> Board {
    Board {
        id: id.into(),
        name: id.into(),
        outline_ids: vec![],
        part_ids,
        net_ids: vec![],
        thickness,
        traces: vec![],
        vias: vec![],
    }
}

fn part_at(id: &str, definition_id: &str, x: f64, y: f64) -> Part {
    Part {
        anchor: None,
        id: id.into(),
        definition_id: definition_id.into(),
        reference: id.into(),
        pose: Pose2 {
            at: Vec2 { x, y },
            rotation: 0.0,
        },
        side: Side::Front,
        locked: None,
        keycap: None,
        outline: None,
        properties: None,
        generator_parameters: None,
    }
}

fn definition(
    id: &str,
    kind: &str,
    generator: Option<(&str, serde_json::Value)>,
) -> PartDefinition {
    let mut definition = json!({
        "id": id, "name": id, "kind": kind, "courtyard": [], "pads": []
    });
    if let Some((source, parameters)) = generator {
        definition["generator"] =
            json!({ "source": source, "version": "1", "parameters": parameters });
    }
    serde_json::from_value(definition).unwrap()
}

fn switch_doc(parts: Vec<Part>, definitions: Vec<PartDefinition>) -> ProjectDoc {
    let mut doc = ProjectDoc::empty("wave4", "wave4");
    doc.boards.push(board(
        "board",
        parts.iter().map(|part| part.id.clone()).collect(),
        1.6,
    ));
    doc.parts = parts;
    doc.definitions = definitions;
    doc
}

fn base_config(board_id: &str) -> MechanicalConfiguration {
    // Authored empty mounts/closures: section parity owns skirt/USB/wedge/seam/
    // roof, not mount placement, so keep fasteners out of these fixtures. The
    // mount-avoidance regression below is the exception: it deliberately mounts
    // the case (automatic closures + plate mounts) and owns placement.
    serde_json::from_value(json!({
        "boardId": board_id,
        "method": "printed",
        "architecture": { "kind": "tray", "profile": "recessed" },
        "plateThickness": 1.5,
        "plateFoamThickness": 0.0,
        "pcbThickness": 1.6,
        "bottomFoamThickness": 0.0,
        "bottomThickness": 2.0,
        "plateToPcb": 3.5,
        "wallThickness": 2.0,
        "clearance": 0.2,
        "mounts": [],
        "closureMounts": [],
        "profiles": []
    }))
    .unwrap()
}

fn catalogue_definition(source: &str) -> PartDefinition {
    catalogue()
        .unwrap()
        .into_iter()
        .find(|entry| {
            entry
                .generator
                .as_ref()
                .is_some_and(|generator| generator.source == source)
        })
        .unwrap_or_else(|| panic!("catalogue missing {source}"))
}

fn mesh_volume_and_bounds(mesh: &PreviewMesh) -> (f64, [[f64; 3]; 2]) {
    let mut volume = 0.0;
    let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    for tri in mesh.positions.as_chunks::<9>().0 {
        let [a, b, c] = [[0, 1, 2], [3, 4, 5], [6, 7, 8]].map(|k| k.map(|i| f64::from(tri[i])));
        volume += a[0] * (b[1] * c[2] - b[2] * c[1])
            + a[1] * (b[2] * c[0] - b[0] * c[2])
            + a[2] * (b[0] * c[1] - b[1] * c[0]);
        for p in [a, b, c] {
            for axis in 0..3 {
                bounds[0][axis] = bounds[0][axis].min(p[axis]);
                bounds[1][axis] = bounds[1][axis].max(p[axis]);
            }
        }
    }
    (volume / 6.0, bounds)
}

fn mesh_winding(mesh: &PreviewMesh, point: [f64; 3]) -> f64 {
    let mut angle = 0.0;
    for tri in mesh.positions.as_chunks::<9>().0 {
        let [a, b, c] = [[0, 1, 2], [3, 4, 5], [6, 7, 8]].map(|k| {
            let p = k.map(|i| f64::from(tri[i]));
            [p[0] - point[0], p[1] - point[1], p[2] - point[2]]
        });
        let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
        let cross = |u: [f64; 3], v: [f64; 3]| {
            [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ]
        };
        let mag = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let denom =
            mag(a) * mag(b) * mag(c) + dot(a, b) * mag(c) + dot(b, c) * mag(a) + dot(c, a) * mag(b);
        angle += 2.0 * dot(a, cross(b, c)).atan2(denom);
    }
    angle / (4.0 * std::f64::consts::PI)
}

fn assert_material(mesh: &PreviewMesh, point: [f64; 3], inside: bool, context: &str) {
    let target = if inside { 1.0 } else { 0.0 };
    let winding = mesh_winding(mesh, point);
    assert!(
        (winding - target).abs() < 1e-6,
        "{context}: point {point:?} winding {winding} != {target}"
    );
}

fn port_cuts(body: &CaseBody) -> Vec<(&ExactRing, f64, f64)> {
    body.ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractPrism {
                ring,
                z_min,
                z_max,
                semantic: Some(FeatureSemantic::PortCutout),
                ..
            } => Some((ring, *z_min, *z_max)),
            _ => None,
        })
        .collect()
}

fn preview_body(body: &CaseBody) -> PreviewMesh {
    mesh_body(body, &PreviewOptions::default())
        .unwrap_or_else(|e| panic!("preview {}: {e}", body.id))
}

fn assert_closed_positive(id: &str, mesh: &PreviewMesh) -> (f64, [[f64; 3]; 2]) {
    assert!(
        !mesh.positions.is_empty() && mesh.positions.len().is_multiple_of(9),
        "{id}: empty preview"
    );
    let (volume, bounds) = mesh_volume_and_bounds(mesh);
    assert!(volume > 0.0, "{id}: non-positive preview volume {volume}");
    (volume, bounds)
}

fn overlap_spec(seam: Option<SeamGasketSpec>) -> ShellOverlapSpec {
    ShellOverlapSpec {
        drop_mm: 4.0,
        skirt_thickness_mm: 2.0,
        radial_clearance_mm: 0.3,
        edge_clearance_mm: 0.5,
        seam_gasket: seam,
    }
}

fn usb_connector_definition() -> PartDefinition {
    let mut def = definition("usb-c", "connector", None);
    def.port_interfaces = vec![PortInterface {
        cable_access: Some(CableAccessSpec::usb_c_default()),
        id: "usb-c".into(),
        label: "USB-C".into(),
        at: Vec2 { x: 0.0, y: 16.51 },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 9.0,
        z_bottom: 1.5,
        height: 4.5,
        corner_radius: 1.2,
        max_reach: None,
    }];
    def
}

fn resolve_two_piece_usb(overlap: Option<ShellOverlapSpec>) -> MechanicalAssembly {
    let contours = vec![rect_contour(0.0, 0.0, 73.0, 52.0)];
    let mut doc = switch_doc(
        vec![part_at("jack", "usb-c", 36.0, 30.0)],
        vec![usb_connector_definition()],
    );
    let mut config = base_config("board");
    config.architecture = EnclosureArchitecture::TwoPiece {
        spec: TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 2.0,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
            overlap,
        },
    };
    doc.mechanical = Some(config);
    resolve(&doc, &contours)
}

#[test]
fn rigid_overlap_skirt_carries_usb_cut_and_previews_closed() {
    for seam in [
        None,
        Some(SeamGasketSpec {
            thickness_mm: 0.8,
            width_mm: 1.0,
        }),
    ] {
        let label = if seam.is_some() { "seamed" } else { "plain" };
        let assembly = resolve_two_piece_usb(Some(overlap_spec(seam)));
        assert!(
            !assembly.generation_blocked,
            "{label}: {:?}",
            assembly.diagnostics
        );
        let prepared = prepare_case(&assembly.case).expect("prepare overlap");
        assert_eq!(prepared.bodies.len(), assembly.case.bodies.len());
        let top = assembly
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "top-case" || b.body.role == BodyRole::TopCase)
            .unwrap_or_else(|| panic!("{label}: no top-case"));
        assert!(
            top.body.ops.iter().any(|op| matches!(op,
                BodyOp::Extrude { id, holes, .. } if id == "overlap-skirt:0" && holes.len() == 1)),
            "{label}: missing skirt ring"
        );
        let cuts = port_cuts(&top.body);
        assert!(
            !cuts.is_empty(),
            "{label}: top skirt carries no USB PortCutout"
        );
        // Every prepared body previews closed with positive volume.
        for entry in &assembly.case.bodies {
            let mesh = preview_body(&entry.body);
            let (volume, bounds) = assert_closed_positive(&entry.body.id, &mesh);
            assert!(
                volume.is_finite() && volume > 1.0,
                "{} volume {volume}",
                entry.body.id
            );
            // Preview Z span matches the ops Z span within tessellation tolerance.
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for op in &entry.body.ops {
                let (z0, z1) = match op {
                    BodyOp::Extrude { z_min, z_max, .. }
                    | BodyOp::UnionPrism { z_min, z_max, .. }
                    | BodyOp::UnionCylinder { z_min, z_max, .. } => (*z_min, *z_max),
                    _ => continue,
                };
                lo = lo.min(z0);
                hi = hi.max(z1);
            }
            if lo.is_finite() {
                // Wedge clips lower the shallow side; the deep side keeps the band top.
                assert!(
                    (bounds[1][2] - hi).abs() < 0.6,
                    "{} top {} vs {hi}",
                    entry.body.id,
                    bounds[1][2]
                );
            }
        }
        // USB wall band through the skirt is air in the preview (1 mm inside
        // the outer face; the ring center falls in opening air either way).
        let mesh = preview_body(&top.body);
        let (ring, z0, z1) = cuts[0];
        let mut pts = vec![ring.start];
        for seg in &ring.segments {
            match seg {
                RingSegment::Line { end } | RingSegment::Arc { end, .. } => pts.push(*end),
            }
        }
        let cx = pts.iter().map(|p| p.x).sum::<f64>() / pts.len() as f64;
        let wall_y = pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max) - 1.0;
        let cz = (z0 + z1) / 2.0;
        assert_material(
            &mesh,
            [cx, wall_y, cz],
            false,
            &format!("{label} usb corridor"),
        );
    }
}

fn resolve_gasket_usb(overlap: Option<ShellOverlapSpec>) -> MechanicalAssembly {
    let contours = vec![rect_contour(0.0, 0.0, 73.0, 52.0)];
    // Gasket shelf + skirt push the exterior out (~15 mm reach); allow a longer
    // custom cable so the resolve exercises the skirt USB section, not the
    // recess validator (outside preview ownership).
    let mut def = usb_connector_definition();
    if let Some(cable) = def.port_interfaces[0].cable_access.as_mut() {
        cable.max_recess_mm = 20.0;
    }
    let mut doc = switch_doc(vec![part_at("jack", "usb-c", 36.0, 33.0)], vec![def]);
    let mut config = base_config("board");
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_magnetic_rails(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: Some(TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 2.0,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
            overlap,
        }),
    };
    doc.mechanical = Some(config);
    resolve(&doc, &contours)
}

#[test]
fn gasket_overlap_skirt_usb_matches_rigid_section() {
    let rigid = resolve_two_piece_usb(Some(overlap_spec(None)));
    let gasket = resolve_gasket_usb(Some(overlap_spec(None)));
    assert!(!rigid.generation_blocked, "{:?}", rigid.diagnostics);
    assert!(!gasket.generation_blocked, "{:?}", gasket.diagnostics);
    for (label, assembly) in [("rigid", rigid), ("gasket", gasket)] {
        let prepared = prepare_case(&assembly.case).expect("prepare");
        assert_eq!(prepared.bodies.len(), assembly.case.bodies.len());
        let top = assembly
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "top-case" || b.body.role == BodyRole::TopCase)
            .unwrap_or_else(|| panic!("{label}: no top-case"));
        let skirt = top
            .body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::Extrude {
                    id, z_min, z_max, ..
                } if id == "overlap-skirt:0" => Some((*z_min, *z_max)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label}: no skirt band"));
        assert!(
            (skirt.1 - skirt.0 - 4.0).abs() < 1e-6,
            "{label}: skirt band {skirt:?}"
        );
        let cuts = port_cuts(&top.body);
        assert!(!cuts.is_empty(), "{label}: no USB cut on skirt");
        // Skirt USB width settles to the finished overmold (13.35 mm).
        let (ring, _, _) = cuts[0];
        let mut pts = vec![ring.start];
        for seg in &ring.segments {
            match seg {
                RingSegment::Line { end } | RingSegment::Arc { end, .. } => pts.push(*end),
            }
        }
        let width = pts.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max)
            - pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        assert!(
            (width - 13.35).abs() < 0.6,
            "{label}: skirt USB width {width}"
        );
        let mesh = preview_body(&top.body);
        let (volume, _) = assert_closed_positive(&top.body.id, &mesh);
        assert!(volume > 100.0, "{label}: skirt preview volume {volume}");
    }
}

#[test]
fn tilted_wedge_clips_overlap_skirt_with_edge_clearance() {
    let contours = vec![rect_contour(0.0, 0.0, 73.0, 52.0)];
    let mut doc = switch_doc(
        vec![part_at("jack", "usb-c", 36.0, 30.0)],
        vec![usb_connector_definition()],
    );
    let mut config = base_config("board");
    config.exterior_profile.typing_angle_deg = 6.0;
    config.architecture = EnclosureArchitecture::TwoPiece {
        spec: TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 2.0,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
            overlap: Some(overlap_spec(None)),
        },
    };
    doc.mechanical = Some(config);
    let assembly = resolve(&doc, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    prepare_case(&assembly.case).expect("prepare wedged overlap");
    let top = assembly
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "top-case" || b.body.role == BodyRole::TopCase)
        .expect("wedged top-case");
    assert!(
        top.body.ops.iter().any(
            |op| matches!(op, BodyOp::ClipPlane { id, .. } if id.contains("overlap-skirt-clip"))
        ),
        "wedged skirt carries no XY-varying ClipPlane trim"
    );
    let mesh = preview_body(&top.body);
    let (_, bounds) = assert_closed_positive(&top.body.id, &mesh);
    // 6° over 52 mm depth drops the rear ~5.5 mm; the skirt follows the wedge.
    assert!(
        bounds[0][2] < bounds[1][2] - 4.0,
        "wedge preview Z span {:?} too shallow",
        bounds
    );
    // USB still cuts the clipped skirt.
    assert!(
        !port_cuts(&top.body).is_empty(),
        "wedged skirt lost USB cut"
    );
}

#[test]
fn seam_gasket_groove_cuts_wall_and_previews_as_air() {
    let assembly = resolve_two_piece_usb(Some(overlap_spec(Some(SeamGasketSpec {
        thickness_mm: 0.8,
        width_mm: 1.0,
    }))));
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    prepare_case(&assembly.case).expect("prepare seamed");
    let bottom = assembly
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "bottom" || b.body.role == BodyRole::BottomCase)
        .expect("seamed bottom");
    let seats: Vec<_> = bottom
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractPrism {
                ring,
                z_min,
                z_max,
                semantic: Some(FeatureSemantic::GasketSeat),
                ..
            } => Some((ring, *z_min, *z_max)),
            _ => None,
        })
        .collect();
    assert!(!seats.is_empty(), "bottom carries no GasketSeat groove");
    // No union restore refills the groove.
    assert!(
        !bottom.body.ops.iter().any(|op| matches!(op,
            BodyOp::UnionPrism { id, .. } if id.contains("seam"))),
        "seat must not emit restores"
    );
    let mesh = preview_body(&bottom.body);
    assert_closed_positive(&bottom.body.id, &mesh);
    // Each seat wall band at mid-Z is air (centroids fall in cavity air).
    for (ring, z0, z1) in &seats {
        let mut pts = vec![ring.start];
        for seg in &ring.segments {
            match seg {
                RingSegment::Line { end } | RingSegment::Arc { end, .. } => pts.push(*end),
            }
        }
        let (mut x0, mut y0, mut x1, mut y1) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for p in &pts {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        let cx = (x0 + x1) / 2.0;
        let wall_y = if y1 > 50.0 { y1 - 0.5 } else { y0 + 0.5 };
        assert_material(&mesh, [cx, wall_y, (z0 + z1) / 2.0], false, "seam groove");
    }
}

fn sandwich_layers(bezel_thickness: f64) -> Vec<StackLayerSpec> {
    vec![
        StackLayerSpec {
            id: "base".into(),
            name: "Base".into(),
            kind: StackLayerKind::ClosedPlate,
            thickness: 3.0,
            inset: None,
        },
        StackLayerSpec {
            id: "mid".into(),
            name: "Mid frame".into(),
            kind: StackLayerKind::OpenMidFrame,
            thickness: 8.1,
            inset: None,
        },
        StackLayerSpec {
            id: "plate".into(),
            name: "Switch plate".into(),
            kind: StackLayerKind::SwitchPlate,
            thickness: 1.5,
            inset: None,
        },
        StackLayerSpec {
            id: "bezel".into(),
            name: "Top bezel".into(),
            kind: StackLayerKind::OpenMidFrame,
            thickness: bezel_thickness,
            inset: None,
        },
    ]
}

fn resolve_sandwich_usb(bezel_thickness: f64) -> MechanicalAssembly {
    let contours = vec![rect_contour(0.0, 0.0, 73.0, 52.0)];
    let mut doc = switch_doc(
        vec![part_at("jack", "usb-c", 36.0, 30.0)],
        vec![usb_connector_definition()],
    );
    let mut config = base_config("board");
    config.architecture = EnclosureArchitecture::Sandwich {
        layers: sandwich_layers(bezel_thickness),
    };
    doc.mechanical = Some(config);
    resolve(&doc, &contours)
}

#[test]
fn sandwich_keep_height_notch_vs_raised_roof() {
    let low = resolve_sandwich_usb(3.0);
    let raised = resolve_sandwich_usb(10.0);
    assert!(!low.generation_blocked, "{:?}", low.diagnostics);
    assert!(!raised.generation_blocked, "{:?}", raised.diagnostics);
    for (label, assembly) in [("low", &low), ("raised", &raised)] {
        prepare_case(&assembly.case).expect("prepare sandwich");
        for entry in &assembly.case.bodies {
            let mesh = preview_body(&entry.body);
            assert_closed_positive(&entry.body.id, &mesh);
        }
        let _ = label;
    }
    // The low bezel keeps its profile: the USB corridor breaches the top edge,
    // so its PortCutout snaps to the bezel top (open notch, no roof film).
    let low_bezel = low
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "layer:bezel")
        .expect("low bezel");
    let low_cuts = port_cuts(&low_bezel.body);
    let raised_bezel = raised
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "layer:bezel")
        .expect("raised bezel");
    let raised_cuts = port_cuts(&raised_bezel.body);
    // At least one configuration carries the USB cut on the bezel; when the
    // corridor sits fully below a tall bezel the mid frame carries it instead.
    // Either way, the low profile must not leave a thin roof film.
    let low_span = low_bezel.body.z.zip(Some(low_bezel.body.thickness));
    if let (Some((z, thickness)), Some((_, cz0, cz1))) = (low_span, low_cuts.first().copied()) {
        let top = z + thickness;
        // Open notch: cut reaches the bezel top (snapped, no sub-floor film).
        assert!(
            (cz1 - top).abs() < 0.05 || cz1 >= top - 0.05,
            "low bezel cut {cz0}..{cz1} vs top {top}: must open to the top edge"
        );
        let mesh = preview_body(&low_bezel.body);
        // Wall-band probe (not hole center): 1 mm inside the outer face, so the
        // sample sits in the 2 mm top wall, inside the port XY span.
        let (ring, _, _) = low_cuts[0];
        let mut pts = vec![ring.start];
        for seg in &ring.segments {
            match seg {
                RingSegment::Line { end } | RingSegment::Arc { end, .. } => pts.push(*end),
            }
        }
        let cx = pts.iter().map(|p| p.x).sum::<f64>() / pts.len() as f64;
        let wall_y = pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max) - 1.0;
        assert_material(&mesh, [cx, wall_y, top - 0.1], false, "low open notch");
    }
    if let Some((ring, cz0, cz1)) = raised_cuts.first().copied() {
        let (z, thickness) = (raised_bezel.body.z.unwrap(), raised_bezel.body.thickness);
        let top = z + thickness;
        // Raised roof: cut stays below the top with printable roof stock.
        if cz1 < top - 0.05 {
            let mesh = preview_body(&raised_bezel.body);
            let mut pts = vec![ring.start];
            for seg in &ring.segments {
                match seg {
                    RingSegment::Line { end } | RingSegment::Arc { end, .. } => pts.push(*end),
                }
            }
            let cx = pts.iter().map(|p| p.x).sum::<f64>() / pts.len() as f64;
            let wall_y = pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max) - 1.0;
            assert_material(&mesh, [cx, wall_y, (cz1 + top) / 2.0], true, "raised roof");
        }
        let _ = cz0;
    }
}

#[test]
#[ignore]
fn dump_wave4_cad_fixtures() {
    wave4_cad_fixtures(true);
}

#[test]
fn exact_cad_fixtures_match_live_preparation() {
    wave4_cad_fixtures(false);
}

fn wave4_cad_fixtures(update: bool) {
    let out_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join("cad/core/tests/fixtures/layered/wave4");
    if update {
        std::fs::create_dir_all(&out_dir).unwrap();
    }
    let dump = |name: &str, assembly: &MechanicalAssembly| {
        let prepared = prepare_case(&assembly.case).expect("prepare dump");
        let path = out_dir.join(format!("{name}.prepared.json"));
        let bytes = serde_json::to_vec_pretty(&prepared).unwrap();
        if update {
            std::fs::write(&path, bytes).unwrap();
        } else {
            assert!(
                std::fs::read(&path).unwrap() == bytes,
                "{name} differs from live preparation. Review geometry before running dump_wave4_cad_fixtures."
            );
        }
    };
    dump(
        "rigid-overlap-usb",
        &resolve_two_piece_usb(Some(overlap_spec(None))),
    );
    dump(
        "seam-overlap-usb",
        &resolve_two_piece_usb(Some(overlap_spec(Some(SeamGasketSpec {
            thickness_mm: 0.8,
            width_mm: 1.0,
        })))),
    );
    dump(
        "gasket-overlap-usb",
        &resolve_gasket_usb(Some(overlap_spec(None))),
    );
    // Wedged overlap.
    {
        let contours = vec![rect_contour(0.0, 0.0, 73.0, 52.0)];
        let mut doc = switch_doc(
            vec![part_at("jack", "usb-c", 36.0, 30.0)],
            vec![usb_connector_definition()],
        );
        let mut config = base_config("board");
        config.exterior_profile.typing_angle_deg = 6.0;
        config.architecture = EnclosureArchitecture::TwoPiece {
            spec: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 2.0,
                bezel_overhang: 0.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
                overlap: Some(overlap_spec(None)),
            },
        };
        doc.mechanical = Some(config);
        dump("wedge-overlap-usb", &resolve(&doc, &contours));
    }
    dump("sandwich-low-notch", &resolve_sandwich_usb(3.0));
    dump("sandwich-raised-roof", &resolve_sandwich_usb(10.0));
    // MCU socket datums (with one switch so the plate opening differs from the
    // interior cavity; otherwise the redundant coincident hole/cavity pair trips
    // exact CAD band caps).
    {
        let mut nano = catalogue_definition("ceoloide/mcu_nice_nano");
        nano.id = "nano".into();
        let mut mx = catalogue_definition("ceoloide/switch_mx");
        mx.id = "mx".into();
        let contours = vec![rect_contour(0.0, 0.0, 73.0, 52.0)];
        for (name, socket) in [
            ("mcu-direct", SocketKind::Direct),
            ("mcu-header", SocketKind::Custom { height_mm: 5.0 }),
        ] {
            let mut part = part_at("mcu", "nano", 36.0, 30.0);
            part.set_socket_kind(Some(socket));
            let mut doc = switch_doc(
                vec![part, part_at("sw", "mx", 20.0, 20.0)],
                vec![nano.clone(), mx.clone()],
            );
            let mut config = base_config("board");
            config.architecture = EnclosureArchitecture::TwoPiece {
                spec: TwoPieceSpec {
                    bezel_top_height: 8.0,
                    bezel_margin: 2.0,
                    bezel_overhang: 0.0,
                    parting_seam_z: None,
                    lip: None,
                    blocker: None,
                    overlap: Some(overlap_spec(None)),
                },
            };
            doc.mechanical = Some(config);
            dump(name, &resolve(&doc, &contours));
        }
    }
}

#[test]
fn socketed_mcu_usb_datum_follows_resolved_stack_not_hardcoded_5mm() {
    let mut nano = catalogue_definition("ceoloide/mcu_nice_nano");
    nano.id = "nano".into();
    let mut mx = catalogue_definition("ceoloide/switch_mx");
    mx.id = "mx".into();
    let contours = vec![rect_contour(0.0, 0.0, 73.0, 52.0)];
    let resolve_with_socket = |socket: Option<SocketKind>| {
        let mut part = part_at("mcu", "nano", 36.0, 30.0);
        part.set_socket_kind(socket);
        let mut doc = switch_doc(
            vec![part, part_at("sw", "mx", 20.0, 20.0)],
            vec![nano.clone(), mx.clone()],
        );
        let mut config = base_config("board");
        // Overlap skirt (flush shell-stock hole/cavity coincide exactly and trip
        // exact CAD band caps; overlap carries no redundant cavity).
        config.architecture = EnclosureArchitecture::TwoPiece {
            spec: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 2.0,
                bezel_overhang: 0.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
                overlap: Some(overlap_spec(None)),
            },
        };
        doc.mechanical = Some(config);
        resolve(&doc, &contours)
    };
    let direct = resolve_with_socket(Some(SocketKind::Direct));
    let header = resolve_with_socket(Some(SocketKind::Custom { height_mm: 5.0 }));
    assert!(!direct.generation_blocked, "{:?}", direct.diagnostics);
    assert!(!header.generation_blocked, "{:?}", header.diagnostics);
    let usb_z = |assembly: &MechanicalAssembly| {
        assembly
            .case
            .bodies
            .iter()
            .flat_map(|b| {
                port_cuts(&b.body)
                    .into_iter()
                    .map(|(_, z0, z1)| (z0 + z1) / 2.0)
            })
            .next()
            .expect("mcu usb cut")
    };
    let (z_direct, z_header) = (usb_z(&direct), usb_z(&header));
    // The 5.0 mm custom socket elevates the MCU + USB 5 mm above Direct; a hardcoded 5 mm
    // model offset (or a 0 mm datum) collapses this to ~0 and must fail.
    assert!(
        (z_header - z_direct - 5.0).abs() < 0.35,
        "socket USB datum {z_direct} vs {z_header} must differ by 5 mm"
    );
    for (label, assembly) in [("direct", direct), ("header", header)] {
        prepare_case(&assembly.case).expect("prepare mcu");
        for entry in &assembly.case.bodies {
            let mesh = preview_body(&entry.body);
            assert_closed_positive(&entry.body.id, &mesh);
        }
        let _ = label;
    }
}

fn resolve_bottom_mount_usb_auto() -> (MechanicalAssembly, MechanicalConfiguration) {
    let contours = vec![rect_contour(0.0, 0.0, 73.0, 52.0)];
    // Jack X sits on the automatic closure search's 45-degree ideal ray, so the
    // top-right closure wants the USB corridor's outward path through the rim
    // band and fitted shroud. A frame-wall-only reservation clears it past the
    // keepout end; the fitted cut then severs the boss into floating islands.
    let mut def = usb_connector_definition();
    if let Some(cable) = def.port_interfaces[0].cable_access.as_mut() {
        // Custom recess so the resolve exercises mount/corridor avoidance, not
        // the recess validator (outside mount ownership).
        cable.max_recess_mm = 25.0;
    }
    let mut doc = switch_doc(vec![part_at("jack", "usb-c", 66.0, 30.0)], vec![def]);
    let mut config = base_config("board");
    // Automatic mounts: unauthored closures seed from the keepouts, and empty
    // suspension mounts resolve outboard on precision architectures.
    config.closure_mounts = None;
    config.architecture = EnclosureArchitecture::BottomMount {
        two_piece: TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 2.0,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
            overlap: Some(overlap_spec(None)),
        },
    };
    doc.mechanical = Some(config.clone());
    (resolve(&doc, &contours), config)
}

#[test]
fn automatic_mounts_avoid_fitted_usb_corridor_plus_web() {
    let (assembly, config) = resolve_bottom_mount_usb_auto();
    let web = dfm::minimum_web(&config);
    let radial_wall = placement::radial_wall(&config);
    // Every automatic screw boss as a disc: closures carry their boss diameter,
    // while plate holes rebuild the nominal boss (hole + radial wall) exactly
    // as the compiler sizes BottomMount receivers.
    let mut mounts: Vec<(String, Vec2, f64)> = assembly
        .suggested_mounts
        .iter()
        .map(|closure| {
            let mount = &closure.mount;
            let boss = mount
                .boss_diameter
                .unwrap_or(mount.hole_diameter + 2.0 * radial_wall)
                / 2.0;
            (mount.id.clone(), mount.at, boss)
        })
        .collect();
    let mut plate_mounts = 0;
    for entry in &assembly.case.bodies {
        if entry.body.id != "plate" {
            continue;
        }
        for op in &entry.body.ops {
            if let BodyOp::SubtractCylinder { id, at, radius, .. } = op
                && let Some(name) = id.strip_prefix("hole:")
            {
                plate_mounts += 1;
                mounts.push((name.into(), *at, radius + radial_wall));
            }
        }
    }
    // Avoidance relocates mounts around the corridor; it must not starve
    // placement or drop the USB cut (raised recess clears the shroud wall).
    assert!(
        assembly.suggested_mounts.len() >= 2,
        "closures starved: {:?}",
        assembly.diagnostics
    );
    assert!(
        plate_mounts >= 2,
        "plate mounts starved: {:?}",
        assembly.diagnostics
    );
    let mut cuts = 0;
    let mut violations = Vec::new();
    for entry in &assembly.case.bodies {
        for (ring, _, _) in port_cuts(&entry.body) {
            cuts += 1;
            let mut pts = vec![ring.start];
            for seg in &ring.segments {
                match seg {
                    RingSegment::Line { end } | RingSegment::Arc { end, .. } => pts.push(*end),
                }
            }
            for (id, at, boss) in &mounts {
                let inside = polygon_contains(&pts, *at);
                let edge = point_ring_distance(*at, &pts);
                let clearance = if inside { -edge } else { edge } - boss;
                if clearance < web - 1e-6 {
                    violations.push(format!(
                        "{} mount {id} at ({:.2}, {:.2}) clears the USB cut by {clearance:.2} mm, need {web:.2}",
                        entry.body.id, at.x, at.y
                    ));
                }
            }
        }
    }
    assert!(cuts > 0, "mounted overlap lost its USB cut");
    assert!(
        violations.is_empty(),
        "screw boss severed by swept USB:\n{}",
        violations.join("\n")
    );
    assert!(
        !assembly.generation_blocked,
        "avoidance must relocate, not block: {:?}",
        assembly.diagnostics
    );
    prepare_case(&assembly.case).expect("prepare mounted");
    for entry in &assembly.case.bodies {
        let mesh = preview_body(&entry.body);
        assert_closed_positive(&entry.body.id, &mesh);
    }
}
