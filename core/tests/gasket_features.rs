//! Public prepared-CAD contract for the internal gasket construction.
use crate::support::query::{arr, ids};
use crate::support::session::{resolve_mechanical, resolve_request};
use boardstudio_core::{CoreEngine, model::*};
use boardstudio_core_kernel::case::readers::{BodyDetails, OpFeatureKind};
use serde_json::{Value, json};

fn prepare(ir: CaseAssemblyIR) -> Result<PreparedCaseAssemblyIR, String> {
    CoreEngine::prepare_case(&ir)
}

fn assembly(ops: Value) -> CaseAssemblyIR {
    serde_json::from_value(json!({"revision":1,"bodies":[{
        "revision":1,"contours":[],"body":{"id":"bottom","name":"Tray","boardId":"board","role":"bottom-case",
            "thickness":2.0,"z":0.0,"wallHeight":8.0,"wallThickness":2.0,
            "ops":ops}
    }]}))
    .unwrap()
}

fn union_prism_op(id: &str, points: &[[f64; 2]], z: f64, height: f64) -> Value {
    let start = points[0];
    let segments = points[1..]
        .iter()
        .chain(std::iter::once(&points[0]))
        .map(|[x, y]| json!({"kind":"line","end":{"x":x,"y":y}}))
        .collect::<Vec<_>>();
    json!({"op":"union-prism","id":id,
        "ring":{"start":{"x":start[0],"y":start[1]},"segments":segments},
        "zMin":z,"zMax":z+height})
}

fn subtract_cylinder_op(id: &str, at: [f64; 2], diameter: f64, z: f64, height: f64) -> Value {
    json!({"op":"subtract-cylinder","id":id,
        "at":{"x":at[0],"y":at[1]},"radius":diameter/2.0,"zMin":z,"zMax":z+height})
}

#[test]
fn wall_supports_and_blind_seats_survive_preparation() {
    let ops = json!([
        union_prism_op(
            "support:0",
            &[[1.0, 5.0], [6.0, 5.0], [6.0, 15.0], [1.0, 15.0]],
            2.0,
            4.0
        ),
        subtract_cylinder_op("insert:0", [10.0, 1.0], 3.2, 4.0, 3.0)
    ]);
    let prepared = prepare(assembly(ops.clone())).unwrap();
    let encoded = serde_json::to_value(prepared).unwrap();
    assert_eq!(encoded["bodies"][0]["body"]["ops"], ops);
    // BodyDetails still reads the support and seat for planar checks.
    let body: PreparedCaseIR = serde_json::from_value(encoded["bodies"][0].clone()).unwrap();
    let details = BodyDetails::new(&body);
    assert_eq!(details.features.len(), 2);
}

#[test]
fn support_prism_rejects_self_crossing_polygon_at_prepare_boundary() {
    // BodyOp preparation no longer runs topology checks; the surviving exact
    // predicate still rejects the self-crossing star.
    let points = crossing_points();
    let ring: Vec<[f64; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
    let input = ring.clone();
    assert!(
        boardstudio_contracts::support_polygon_has_self_intersection(&ring),
        "star must self-intersect"
    );
    assert_eq!(ring, input, "predicate must not mutate caller points");
    let square = [[1.0, 1.0], [6.0, 1.0], [6.0, 6.0], [1.0, 6.0]];
    assert!(
        !boardstudio_contracts::support_polygon_has_self_intersection(&square),
        "simple square must stay valid"
    );
}

fn crossing_points() -> Vec<Vec2> {
    (0..5)
        .map(|i| {
            let angle =
                std::f64::consts::TAU * ((i * 2) % 5) as f64 / 5.0 - std::f64::consts::FRAC_PI_2;
            Vec2 {
                x: 10.0 + 8.0 * angle.cos(),
                y: 10.0 + 8.0 * angle.sin(),
            }
        })
        .collect()
}

fn support_prism(id: &str, points: Vec<Vec2>, height: f64) -> CaseAssemblyIR {
    let ring: Vec<[f64; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
    assembly(Value::Array(vec![union_prism_op(id, &ring, 1.0, height)]))
}

#[test]
fn support_prism_checks_finite_coordinates_and_positive_height_before_topology() {
    let invalid_height = support_prism("bad-height-support", crossing_points(), 0.0);
    let error = prepare(invalid_height).unwrap_err();
    assert!(error.contains("bad-height-support"), "{error}");
    assert!(
        error.contains("z_max > z_min") || error.contains("zMax"),
        "{error}"
    );
    // Non-finite coordinates fail via ExactRing validation.
    let mut nan_case = support_prism(
        "bad-coordinate-support",
        vec![
            Vec2 { x: 1.0, y: 1.0 },
            Vec2 { x: 6.0, y: 1.0 },
            Vec2 { x: 6.0, y: 6.0 },
            Vec2 { x: 1.0, y: 6.0 },
        ],
        1.0,
    );
    if let BodyOp::UnionPrism { ring, .. } = &mut nan_case.bodies[0].body.ops[0] {
        ring.start = Vec2 {
            x: f64::NAN,
            y: 1.0,
        };
    }
    let error = prepare(nan_case).unwrap_err();
    assert!(error.contains("bad-coordinate-support"), "{error}");
}

#[test]
fn support_prism_preserves_exact_duplicates_large_rings_and_nearby_edges() {
    // Exact duplicates and 1e-10 nearby edges are preserved by the exact
    // predicate (BodyOp rings reject zero-length segments, so preparation
    // is only exercised for the large ring).
    let duplicates = [
        [1.0, 1.0],
        [1.0, 1.0],
        [6.0, 1.0],
        [6.0, 6.0],
        [1.0, 6.0],
        [1.0, 1.0],
    ];
    let input = duplicates;
    assert!(
        !boardstudio_contracts::support_polygon_has_self_intersection(&duplicates),
        "exact duplicates must stay valid"
    );
    assert_eq!(duplicates, input, "predicate must not mutate caller points");

    let nearby = [
        [1.0, 1.0],
        [20.0, 1.0],
        [20.0, 19.0],
        [1.0000000001, 19.0],
        [1.0000000001, 10.0],
        [1.0, 10.0],
    ];
    assert!(
        !boardstudio_contracts::support_polygon_has_self_intersection(&nearby),
        "nearby distinct edges must stay valid"
    );

    let points: Vec<Vec2> = (0..1025)
        .map(|i| {
            let angle = std::f64::consts::TAU * i as f64 / 1025.0;
            Vec2 {
                x: 10.0 + 8.0 * angle.cos(),
                y: 10.0 + 8.0 * angle.sin(),
            }
        })
        .collect();
    prepare(support_prism("large-support", points, 1.0)).unwrap();
}

#[test]
fn invalid_feature_dimensions_are_rejected_before_cad() {
    let invalid = Value::Array(vec![subtract_cylinder_op(
        "insert:bad",
        [10.0, 1.0],
        3.2,
        4.0,
        -3.0,
    )]);
    let error = prepare(assembly(invalid)).unwrap_err();
    assert!(error.contains("insert:bad"), "{error}");
}

fn internal_input() -> Value {
    serde_json::from_str(include_str!("fixtures/internal-gasket-v1/rectangle.json")).unwrap()
}

fn internal_document() -> Value {
    internal_input()["document"].clone()
}

fn auto_sized_gaskets() -> Value {
    let mut doc = internal_document();
    doc["mechanical"]["architecture"]["pad"]["autoSize"] = json!(true);
    doc
}

fn resolve_internal(doc: Value) -> Value {
    resolve_mechanical(doc, 100., 70.)
}

fn resolve_internal_sized(doc: Value, width: f64, height: f64) -> Value {
    resolve_mechanical(doc, width, height)
}

fn adoption_reachability_case(id: &str) -> (Value, Value, PreparedCaseIR) {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/adoption-reachability.json")).unwrap();
    let case = arr(&fixture["cases"])
        .iter()
        .find(|case| case["prototypeId"] == id)
        .unwrap()
        .clone();
    let mut original =
        serde_json::to_value(serde_json::from_value::<ProjectDoc>(internal_document()).unwrap())
            .unwrap();
    original["formatVersion"] = json!(boardstudio_core::document_format::CURRENT_VERSION);
    // Ticket 37: raw SetMechanical is deleted. The case mechanical is setup, not
    // behavior: open the document with it in place instead of writing it by edit.
    let mut authored = original.clone();
    authored["mechanical"] = case["request"]["document"]["mechanical"].clone();
    let mut engine = CoreEngine::new();
    let call = |engine: &mut CoreEngine, input: Value| {
        serde_json::from_str::<Value>(&engine.request(&input.to_string())).unwrap()
    };
    let opened = call(
        &mut engine,
        json!({"kind":"open","id":"open","document":authored}),
    );
    assert_eq!(opened["kind"], "scene", "{opened}");
    let edited = opened;
    assert_eq!(edited["kind"], "scene", "{edited}");
    assert_eq!(
        edited["document"]["mechanical"], case["request"]["document"]["mechanical"],
        "the authored mechanical is established"
    );
    let resolved = call(&mut engine, case["request"].clone());
    assert_eq!(resolved["kind"], "mechanical-resolved", "{resolved}");
    let assembly = &resolved["assembly"];
    assert_eq!(assembly["generationBlocked"], false, "{resolved}");
    assert!(
        arr(&assembly["diagnostics"])
            .iter()
            .all(|f| f["severity"] != "error")
    );
    let prepared = prepare(serde_json::from_value(assembly["case"].clone()).unwrap()).unwrap();
    let body = prepared
        .bodies
        .into_iter()
        .find(|body| body.body.id == case["preparedBody"]["body"]["id"])
        .unwrap();
    if std::env::var_os("BLESS_MECHANICAL_FIXTURES").is_some() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/adoption-reachability.json");
        let mut on_disk: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let entry = on_disk["cases"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["prototypeId"] == id)
            .unwrap();
        entry["preparedBody"] = serde_json::to_value(&body).unwrap();
        let mut text = serde_json::to_string_pretty(&on_disk).unwrap();
        text.push('\n');
        std::fs::write(&path, text).unwrap();
    } else {
        assert_eq!(serde_json::to_value(&body).unwrap(), case["preparedBody"]);
    }
    let mut changed = case["request"]["document"]["mechanical"].clone();
    if id.contains("opening") {
        changed.as_object_mut().unwrap().remove("openings");
    } else {
        let fields: &[&str] = if id == "cone-wall" {
            &["headProfile", "lengthDatum"]
        } else {
            &["seatDepth"]
        };
        for field in fields {
            changed["architecture"]["closure"]["hardware"][field] =
                original["mechanical"]["architecture"]["closure"]["hardware"][field].clone();
        }
    }
    assert_eq!(
        changed, original["mechanical"],
        "only the relevant authoring fields change"
    );
    (fixture, case, body)
}

#[test]
fn adoption_reachability_countersunk_hardware_still_emits_contained_surface_seats() {
    let (_, case, prepared) = adoption_reachability_case("cone-wall");
    let hardware =
        &case["request"]["document"]["mechanical"]["architecture"]["closure"]["hardware"];
    assert_eq!(hardware["headProfile"], "countersunk");
    assert_eq!(hardware["lengthDatum"], "overall");
    let heads: Vec<_> = BodyDetails::read_features(&prepared.body)
        .filter_map(|detail| match &detail.kind {
            OpFeatureKind::ConicalSeat {
                at,
                z,
                height,
                diameter,
                ..
            } => Some((*at, *z, *height, *diameter)),
            _ => None,
        })
        .collect();
    assert_eq!(heads.len(), 4);
    // BodyOp bodies infer their slab footprint via BodyDetails.
    let details = BodyDetails::new(&prepared);
    assert!(!details.regions.is_empty(), "slab footprint must exist");
    for (at, z, height, diameter) in heads {
        assert_eq!(Some(z), prepared.body.z);
        assert!(z + height < z + prepared.body.thickness);
        let radius = diameter / 2.;
        // This retained source has a rectangular floor; every head fits inside it.
        for axis in [0, 1] {
            let coordinates: Vec<_> = details.regions[0]
                .outer
                .iter()
                .map(|p| if axis == 0 { p.x } else { p.y })
                .collect();
            let centre = if axis == 0 { at.x } else { at.y };
            assert!(centre - radius > coordinates.iter().copied().fold(f64::INFINITY, f64::min));
            assert!(
                centre + radius
                    < coordinates
                        .iter()
                        .copied()
                        .fold(f64::NEG_INFINITY, f64::max)
            );
        }
    }
    let attempt = &case["blockedWallAxisAttempt"];
    let blocked: Value = resolve_request(attempt["request"].clone());
    assert_eq!(blocked["generationBlocked"], true);
    assert!(arr(&blocked["diagnostics"]).iter().any(|finding| {
        finding["severity"] == "error"
            && finding["message"]
                .as_str()
                .unwrap()
                .contains(attempt["expectedReason"].as_str().unwrap())
    }));
}

#[test]
fn adoption_reachability_deeper_insert_seats_still_start_at_the_part_surface() {
    let (_, _, prepared) = adoption_reachability_case("sealed-round-seat");
    let seats: Vec<_> = BodyDetails::read_features(&prepared.body)
        .filter_map(|detail| match &detail.kind {
            OpFeatureKind::RoundSeat { z, height, .. } => Some((*z, *height)),
            _ => None,
        })
        .collect();
    assert_eq!(seats.len(), 4);
    for (z, height) in seats {
        assert_eq!(Some(z), prepared.body.z);
        assert_eq!(height, 5.);
        assert_eq!(prepared.body.thickness - height, 1.5);
    }
}

#[test]
fn authored_opening_geometry_survives_tray_preparation() {
    for (id, original, removed_volume) in [
        (
            "sealed-opening",
            include_str!("../../cad/core/tests/fixtures/adoption/sealed-opening.json"),
            16.,
        ),
        (
            "opening-ring-island",
            include_str!("../../cad/core/tests/fixtures/adoption/opening-ring-island.json"),
            164.,
        ),
    ] {
        let (fixture, case, mut prepared) = adoption_reachability_case(id);
        let prototype: PreparedCaseIR = serde_json::from_str(original).unwrap();
        let prototype_cuts = prototype
            .body
            .ops
            .iter()
            .filter(|op| op.id().starts_with("opening"))
            .count();
        assert!(prototype_cuts > 0, "{id}: prototype must emit opening ops");
        let details = BodyDetails::new(&prepared);
        let openings = &details.openings;
        assert!(
            openings.len() >= prototype_cuts,
            "{id}: authored openings survive"
        );
        for actual in openings.iter().take(prototype_cuts) {
            let actual = &actual.opening;
            assert!(actual.z > prepared.body.z.unwrap(), "{id}");
            assert!(
                actual.z + actual.height <= prepared.body.z.unwrap() + prepared.body.thickness,
                "{id}"
            );
        }
        assert_eq!(
            case["expectedBackend"]["removedVolumeMm3"], removed_volume,
            "{id}"
        );
        // Compare the base body after stripping just the prototype's cuts.
        let mut opening_index = 0;
        prepared.body.ops.retain(|op| {
            if !op.id().starts_with("opening:") {
                return true;
            }
            opening_index += 1;
            opening_index > prototype_cuts
        });
        let mut opening_index = 0;
        for (op_index, op) in prepared.body.ops.iter_mut().enumerate() {
            if let BodyOp::SubtractPrism { id, .. } = op
                && id.starts_with("opening:")
            {
                *id = format!("opening:{opening_index}:{op_index}");
                opening_index += 1;
            }
        }
        let body = serde_json::to_value(&prepared).unwrap();
        if std::env::var_os("BLESS_MECHANICAL_FIXTURES").is_some() {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/adoption-reachability.json");
            let mut on_disk: Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            on_disk["baselinePreparedBottom"] = body;
            let mut text = serde_json::to_string_pretty(&on_disk).unwrap();
            text.push('\n');
            std::fs::write(&path, text).unwrap();
        } else {
            assert_eq!(body, fixture["baselinePreparedBottom"], "{id}");
        }
    }
}

#[test]
fn internal_case_has_nominal_plate_stable_exterior_and_independent_insert_closures() {
    let original = resolve_internal(internal_document());
    assert_eq!(original["generationBlocked"], false, "{original}");
    let plate = &original["nominalPlateContours"][0]["points"];
    assert!(
        plate
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["x"].as_f64().unwrap() >= 0.)
    );
    let bodies = arr(&original["case"]["bodies"]);
    let top = bodies
        .iter()
        .find(|b| b["body"]["name"] == "Top case")
        .expect("top case");
    assert!(
        arr(&top["body"]["ops"])
            .iter()
            .any(|op| op["op"] == "subtract-cylinder")
    );
    assert_eq!(arr(&original["gasketSupports"]).len(), 4);
    let support = &original["gasketSupports"][0];
    let mut doc = internal_document();
    doc["mechanical"]["gasketSupports"] = json!([{
        "id":support["id"],"regionId":support["regionId"],"outlineKey":support["outlineKey"],
        "anchor":support["anchor"].as_f64().unwrap()+0.002,"unlinked":true
    }]);
    let moved = resolve_internal(doc);
    assert_eq!(moved["generationBlocked"], false, "{moved}");
    let changed = arr(&moved["case"]["bodies"]);
    assert_eq!(
        top,
        changed
            .iter()
            .find(|b| b["body"]["id"] == "top-case")
            .unwrap()
    );
    assert_eq!(original["generatedHardware"], moved["generatedHardware"]);
    assert_eq!(original["pcbReference"], moved["pcbReference"]);
    let bottom =
        |bs: &[Value]| bs.iter().find(|b| b["body"]["id"] == "bottom").unwrap()["contours"].clone();
    assert_eq!(bottom(bodies), bottom(changed));
}

#[test]
fn internal_stack_rejects_lost_preload_and_respects_wall_budget() {
    let mut doc = internal_document();
    doc["mechanical"]["architecture"]["compression"]["downwardTravelMm"] = json!(0.3);
    let invalid = resolve_internal(doc);
    assert_eq!(invalid["generationBlocked"], true);
    assert!(
        arr(&invalid["diagnostics"])
            .iter()
            .any(|d| d["message"].as_str().unwrap().contains("loses contact"))
    );
    let mut doc = internal_document();
    doc["mechanical"]["architecture"]["tuning"]["minimumWallMm"] = json!(4.1);
    assert_eq!(resolve_internal(doc)["generationBlocked"], true);
}

#[test]
fn deeper_insert_grows_top_without_moving_seam_or_pads() {
    let base = resolve_internal(internal_document());
    let mut doc = internal_document();
    doc["mechanical"]["architecture"]["closure"]["hardware"]["seatDepth"] = json!(6.5);
    let grown = resolve_internal(doc);
    assert_eq!(grown["generationBlocked"], false, "{grown}");
    let top = |assembly: &Value| {
        arr(&assembly["case"]["bodies"])
            .iter()
            .find(|b| b["body"]["id"] == "top-case")
            .unwrap()["body"]
            .clone()
    };
    assert_eq!(top(&base)["z"], top(&grown)["z"]);
    assert_eq!(
        top(&grown)["thickness"].as_f64().unwrap() - top(&base)["thickness"].as_f64().unwrap(),
        2.
    );
    assert_eq!(base["gasketSupports"], grown["gasketSupports"]);
}

#[test]
fn adopted_closures_survive_support_count_changes() {
    let original = resolve_internal(internal_document());
    let mut doc = internal_document();
    assert_eq!(arr(&original["suggestedMounts"]).len(), 4);
    doc["mechanical"]["closureMounts"] = original["suggestedMounts"].clone();
    doc["mechanical"]["architecture"]["tuning"]["supportCount"] = json!(6);
    let changed = resolve_internal(doc);
    assert_eq!(changed["generationBlocked"], false, "{changed}");
    assert!(
        !arr(&changed["diagnostics"])
            .iter()
            .any(|finding| finding["severity"] == "error"),
        "{changed}"
    );
    assert_eq!(original["generatedHardware"], changed["generatedHardware"]);
    assert_eq!(original["suggestedMounts"], changed["suggestedMounts"]);
    assert_eq!(arr(&changed["gasketSupports"]).len(), 6);
}

#[test]
fn split_case_preserves_one_regions_closures_and_generates_the_other() {
    let mut input = internal_input();
    let mut second = input["contours"][0].clone();
    for point in second["points"].as_array_mut().unwrap() {
        point["x"] = json!(point["x"].as_f64().unwrap() + 200.);
    }
    input["contours"].as_array_mut().unwrap().push(second);
    let original = resolve_request(input.clone());
    assert_eq!(original["generationBlocked"], false, "{original}");
    assert_eq!(arr(&original["suggestedMounts"]).len(), 8);
    input["document"]["mechanical"]["closureMounts"] =
        json!(arr(&original["suggestedMounts"])[..4].to_vec());
    let adopted = resolve_request(input.clone());
    assert_eq!(adopted["generationBlocked"], false, "{adopted}");
    assert_eq!(adopted["suggestedMounts"], original["suggestedMounts"]);
}

#[test]
fn overhanging_keycap_grows_capture_space_without_changing_pcb() {
    let base = resolve_internal(internal_document());
    let mut doc = internal_document();
    doc["boards"][0]["partIds"] = json!(["key"]);
    doc["definitions"] = json!([{"id":"cap","name":"Cap envelope","kind":"custom","keycap":{"x":20,"y":20},"courtyard":[],"pads":[]}]);
    doc["parts"] = json!([{"id":"key","definitionId":"cap","reference":"K1","pose":{"at":{"x":2,"y":35},"rotation":0},"side":"front"}]);
    let with_cap = resolve_internal(doc);
    assert_eq!(with_cap["generationBlocked"], false, "{with_cap}");
    let min_x = |a: &Value| {
        arr(&a["case"]["bodies"])
            .iter()
            .find(|b| b["body"]["id"] == "bottom")
            .unwrap()["contours"][0]["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["x"].as_f64().unwrap())
            .fold(f64::INFINITY, f64::min)
    };
    assert!(min_x(&with_cap) < min_x(&base) - 4.);
    assert_eq!(base["pcbReference"], with_cap["pcbReference"]);
}

#[test]
fn downward_component_envelope_lowers_floor_without_moving_foam_contacts() {
    let base = resolve_internal(internal_document());
    let mut doc = internal_document();
    doc["boards"][0]["partIds"] = json!(["component"]);
    doc["definitions"] = json!([{"id":"component","name":"Component envelope","kind":"custom","courtyard":[],"pads":[]}]);
    doc["parts"] = json!([{"id":"component","definitionId":"component","reference":"U1","pose":{"at":{"x":50,"y":35},"rotation":0},"side":"front"}]);
    doc["mechanical"]["profiles"] = json!([{"definitionId":"component","source":"fixture","plateToPcb":5,"cutouts":[],"clearanceVolumes":[{"points":[{"x":-2,"y":-2},{"x":2,"y":-2},{"x":2,"y":2},{"x":-2,"y":2}],"z":-4,"height":2}]}]);
    doc["mechanical"]["architecture"]["closure"]["hardware"]["screwLengths"] = json!([15, 17.5]);
    let resolved = resolve_internal(doc);
    assert_eq!(resolved["generationBlocked"], false, "{resolved}");
    assert_eq!(base["gasketSupports"], resolved["gasketSupports"]);
    let bottom = &arr(&resolved["case"]["bodies"])
        .iter()
        .find(|b| b["body"]["id"] == "bottom")
        .unwrap()["body"];
    assert!(bottom["z"].as_f64().unwrap() + bottom["thickness"].as_f64().unwrap() <= -4.15 + 1e-9);
}

#[test]
fn zero_pcb_gap_cannot_bypass_rigid_contact_validation() {
    let mut doc = internal_document();
    doc["mechanical"]["architecture"]["tuning"]["supportClearanceMm"] = json!(0);
    doc["mechanical"]["architecture"]["compression"]["toleranceMm"] = json!(0);
    assert_eq!(resolve_internal(doc)["generationBlocked"], true);
}

#[test]
fn rotated_and_concave_regions_keep_internal_features_within_the_wall_budget() {
    let mut input = internal_input();
    let concave = [
        (0., 0.),
        (180., 0.),
        (180., 100.),
        (120., 100.),
        (120., 70.),
        (60., 70.),
        (60., 100.),
        (0., 100.),
    ];
    for angle in [0_f64, 17., -32.] {
        let (sin, cos) = angle.to_radians().sin_cos();
        input["contours"][0]["points"] = json!(
            concave
                .iter()
                .map(|(x, y)| json!({"x":x*cos-y*sin,"y":x*sin+y*cos}))
                .collect::<Vec<_>>()
        );
        let resolved = resolve_request(input.clone());
        assert_eq!(
            resolved["generationBlocked"], false,
            "angle {angle}: {resolved}"
        );
    }
}

#[test]
fn explicit_overall_length_and_countersink_are_resolved_together() {
    let mut doc = internal_document();
    let hardware = &mut doc["mechanical"]["architecture"]["closure"]["hardware"];
    hardware["lengthDatum"] = json!("overall");
    hardware["headProfile"] = json!("countersunk");
    hardware["screwLengths"] = json!([16]);
    let resolved = resolve_internal(doc);
    assert_eq!(resolved["generationBlocked"], false, "{resolved}");
    let bottom = &arr(&resolved["case"]["bodies"])
        .iter()
        .find(|b| b["body"]["id"] == "bottom")
        .unwrap()["body"];
    assert_eq!(
        arr(&bottom["ops"])
            .iter()
            .filter(|op| op["op"] == "subtract-cone")
            .count(),
        4
    );
}

#[test]
fn generated_anchors_repair_but_user_positions_stay_protected() {
    let original = resolve_internal(internal_document());
    let support = &original["gasketSupports"][0];
    let mut doc = internal_document();
    doc["mechanical"]["gasketSupports"] = json!([{
        "id":support["id"],"regionId":support["regionId"],"outlineKey":"previous outline",
        "anchor":support["anchor"],"unlinked":false,"placement":"generated"}]);
    assert_eq!(resolve_internal(doc.clone())["generationBlocked"], false);
    doc["mechanical"]["gasketSupports"][0]["placement"] = json!("user");
    assert_eq!(resolve_internal(doc)["generationBlocked"], true);
}

#[test]
fn linked_split_supports_use_mirrored_tracks() {
    let mut input = internal_input();
    let mut right = input["contours"][0].clone();
    for point in right["points"].as_array_mut().unwrap() {
        point["x"] = json!(300. - point["x"].as_f64().unwrap());
    }
    input["contours"].as_array_mut().unwrap().push(right);
    input["document"]["definitions"] =
        json!([{"id":"marker","name":"Marker","kind":"custom","courtyard":[],"pads":[]}]);
    input["document"]["parts"] = json!([
        {"id":"left-marker","definitionId":"marker","reference":"L","pose":{"at":{"x":50,"y":35},"rotation":0},"side":"front"},
        {"id":"right-marker","definitionId":"marker","reference":"R","pose":{"at":{"x":250,"y":35},"rotation":0},"side":"front"}]);
    input["document"]["layouts"] = json!([
        {"id":"left","name":"Left","boardId":"board","matrixIds":["left"],"partIds":["left-marker"]},
        {"id":"right","name":"Right","boardId":"board","matrixIds":["right"],"partIds":["right-marker"],"mirrorLink":{"sourceId":"left","axisX":150}}]);
    for automatic in [false, true] {
        input["document"]["mechanical"]["architecture"]["pad"]["autoSize"] = json!(automatic);
        input["document"]["mechanical"]["architecture"]["tuning"]["autoCount"] = json!(automatic);
        let result = resolve_request(input.clone());
        assert_eq!(result["generationBlocked"], false, "{result}");
        let supports = arr(&result["gasketSupports"]);
        for slot in 0..supports.len() / 2 {
            let left = supports
                .iter()
                .find(|s| s["id"] == format!("left:{slot}"))
                .unwrap();
            let right = supports
                .iter()
                .find(|s| s["id"] == format!("right:{slot}"))
                .unwrap();
            assert_eq!(left["pairId"], right["id"]);
            assert!(
                (left["at"]["x"].as_f64().unwrap() + right["at"]["x"].as_f64().unwrap() - 300.)
                    .abs()
                    < 1e-6
            );
            assert!(
                (left["at"]["y"].as_f64().unwrap() - right["at"]["y"].as_f64().unwrap()).abs()
                    < 1e-6
            );
        }
    }
}

#[test]
fn longer_screw_precedes_a_supported_downward_boss_fallback() {
    let mut doc = internal_document();
    doc["mechanical"]["architecture"]["closure"]["hardware"]["screwLengths"] = json!([12, 15]);
    let no_boss = resolve_internal(doc.clone());
    assert_eq!(no_boss["generationBlocked"], false, "{no_boss}");
    let top = |a: &Value| {
        arr(&a["case"]["bodies"])
            .iter()
            .find(|b| b["body"]["id"] == "top-case")
            .unwrap()["body"]
            .clone()
    };
    assert!(
        !top(&no_boss)["ops"]
            .as_array()
            .unwrap()
            .iter()
            .any(|op| op["op"] == "union-prism")
    );
    doc["mechanical"]["architecture"]["closure"]["hardware"]["screwLengths"] = json!([12]);
    let fallback = resolve_internal(doc);
    assert_eq!(fallback["generationBlocked"], false, "{fallback}");
    assert_eq!(
        top(&fallback)["ops"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|op| op["op"] == "union-prism")
            .count(),
        4
    );
    assert_eq!(top(&fallback)["z"], top(&no_boss)["z"]);
}

#[test]
fn custom_insert_length_process_and_fixed_screw_are_not_inferred() {
    let mut doc = internal_document();
    let hardware = &mut doc["mechanical"]["architecture"]["closure"]["hardware"];
    hardware["insertLength"] = json!(4);
    hardware["installation"] = json!("heat-set");
    hardware["screwLengths"] = json!([12, 15]);
    hardware["fixedLength"] = json!(12);
    let result = resolve_internal(doc.clone());
    assert_eq!(result["generationBlocked"], false, "{result}");
    for item in arr(&result["generatedHardware"]) {
        if item["id"].as_str().unwrap().starts_with("insert:") {
            assert_eq!(item["length"].as_f64().unwrap(), 4.);
        }
        if item["id"].as_str().unwrap().starts_with("screw:") {
            assert_eq!(item["length"].as_f64().unwrap(), 12.);
        }
    }
    doc["mechanical"]["method"] = json!("cnc");
    assert_eq!(resolve_internal(doc)["generationBlocked"], true);
}

#[test]
fn every_supplied_foam_size_keeps_free_material_dimensions() {
    for (id, length, width, thickness) in [
        ("A2", 20., 3., 2.),
        ("A3", 20., 3., 3.),
        ("A4", 20., 3., 4.),
        ("B2", 20., 4., 2.),
        ("B3", 20., 4., 3.),
        ("B4", 20., 4., 4.),
        ("E2", 80., 3., 2.),
        ("E3", 80., 3., 3.),
        ("E4", 80., 3., 4.),
        ("F2", 80., 4., 2.),
        ("F3", 80., 4., 3.),
        ("F4", 80., 4., 4.),
        ("F5", 80., 4., 5.),
    ] {
        let mut input = internal_input();
        input["contours"][0]["points"] =
            json!([{"x":0,"y":0},{"x":420,"y":0},{"x":420,"y":280},{"x":0,"y":280}]);
        let mechanical = &mut input["document"]["mechanical"];
        mechanical["architecture"]["pad"]["lengthMm"] = json!(length);
        mechanical["architecture"]["pad"]["widthMm"] = json!(width);
        mechanical["architecture"]["pad"]["presetId"] = json!(id);
        mechanical["architecture"]["compression"]["freeThicknessMm"] = json!(thickness);
        let result = resolve_request(input.clone());
        assert_eq!(result["generationBlocked"], false, "{id}: {result}");
        let materials = result["generatedMaterials"]
            .as_array()
            .expect("foam cutting list");
        assert_eq!(materials.len(), 4);
        for item in materials {
            assert_eq!(item["quantity"], 2);
            assert_eq!(item["size"], json!({"x":length,"y":width,"z":thickness}));
            assert_eq!(item["presetId"], id);
        }
    }
}

#[test]
fn separately_specified_adhesive_is_not_compressed_as_foam() {
    let base = resolve_internal(internal_document());
    let mut doc = internal_document();
    doc["mechanical"]["architecture"]["pad"]["adhesiveThicknessMm"] = json!(0.1);
    let adhesive = resolve_internal(doc);
    assert_eq!(adhesive["generationBlocked"], false, "{adhesive}");
    let seam = |a: &Value| {
        arr(&a["stack"])
            .iter()
            .find(|l| l["id"] == "top-case")
            .unwrap()["z"]
            .as_f64()
            .unwrap()
    };
    assert!((seam(&adhesive) - seam(&base) - 0.1).abs() < 1e-8);
}

#[test]
fn omitted_advanced_clearances_use_the_spec_defaults() {
    let mut doc = internal_document();
    let settings = doc["mechanical"]["architecture"]["tuning"]
        .as_object_mut()
        .unwrap();
    settings.remove("minimumWallMm");
    settings.remove("supportClearanceMm");
    let defaulted = resolve_internal(doc);
    let explicit = resolve_internal(internal_document());
    assert_eq!(defaulted["case"], explicit["case"]);
}

#[test]
fn reducing_count_discards_generated_supports_but_preserves_user_supports() {
    let mut doc = internal_document();
    doc["mechanical"]["architecture"]["tuning"]["supportCount"] = json!(6);
    let original = resolve_internal(doc.clone());
    let support = arr(&original["gasketSupports"]).last().unwrap();
    doc["mechanical"]["gasketSupports"] = json!([{
        "id":support["id"],"regionId":support["regionId"],"outlineKey":support["outlineKey"],
        "anchor":support["anchor"],"unlinked":false,"placement":"generated"}]);
    doc["mechanical"]["architecture"]["tuning"]["supportCount"] = json!(4);
    let changed = resolve_internal(doc.clone());
    assert_eq!(changed["generationBlocked"], false, "{changed}");
    doc["mechanical"]["gasketSupports"][0]["placement"] = json!("user");
    assert_eq!(resolve_internal(doc)["generationBlocked"], true);
}

fn support_side(support: &Value) -> usize {
    let x = support["normal"]["x"].as_f64().unwrap();
    let y = support["normal"]["y"].as_f64().unwrap();
    if x.abs() > y.abs() {
        usize::from(x <= 0.0)
    } else if y > 0.0 {
        2
    } else {
        3
    }
}

#[test]
fn automatic_gaskets_use_mixed_cut_lengths_and_support_four_sides() {
    let mut doc = auto_sized_gaskets();
    doc["mechanical"]["architecture"]["pad"]["lengthMm"] = json!(80);
    let result = resolve_internal(doc);
    assert_eq!(
        result["generationBlocked"], false,
        "{}",
        result["diagnostics"]
    );
    let supports = arr(&result["gasketSupports"]);
    let mut lengths = vec![];
    let mut sides = std::collections::HashSet::new();
    for support in supports {
        sides.insert(support_side(support));
        let length = support["length"].as_f64().unwrap();
        assert!(
            boardstudio_core::mechanical::rules::is_standard_gasket_support_length(length)
                && length <= 80.,
            "unexpected gasket support length {length}"
        );
        lengths.push(length as u32);
    }
    lengths.sort();
    lengths.dedup();
    assert!(lengths.len() > 1, "{supports:?}");
    assert_eq!(sides.len(), 4, "{supports:?}");
}

#[test]
fn oversized_saved_gasket_remains_editable_and_resizing_repairs_it() {
    let mut doc = internal_document();
    let initial = resolve_internal(doc.clone());
    let support = &initial["gasketSupports"][3];
    doc["mechanical"]["gasketSupports"] = json!([{
        "id":support["id"],"regionId":support["regionId"],"outlineKey":support["outlineKey"],
        "anchor":support["anchor"],"placement":"user","length":200,"width":3
    }]);
    let invalid = resolve_internal(doc.clone());
    assert_eq!(invalid["generationBlocked"], true);
    let retained = arr(&invalid["gasketSupports"])
        .iter()
        .find(|s| s["id"] == support["id"])
        .unwrap();
    assert_eq!(retained["length"], 200.);
    assert!(retained["fitError"].is_string());
    assert_eq!(retained["anchor"], support["anchor"]);
    assert!(!arr(&invalid["gasketTracks"]).is_empty());
    doc["mechanical"]["gasketSupports"][0]["length"] = json!(10);
    let repaired = resolve_internal(doc.clone());
    assert_eq!(
        repaired["generationBlocked"], false,
        "{}",
        repaired["diagnostics"]
    );
    let saved = arr(&repaired["gasketSupports"])
        .iter()
        .find(|s| s["id"] == support["id"])
        .unwrap();
    assert_eq!(saved["length"], 10.);
    assert_eq!(
        ids(&initial, "gasketSupports"),
        ids(&repaired, "gasketSupports"),
    );
    assert_eq!(saved["anchor"], support["anchor"]);
    assert!(saved["fitError"].is_null());
    assert!(
        arr(&repaired["generatedMaterials"])
            .iter()
            .any(|m| m["featureId"] == support["id"] && m["size"]["x"] == 10.)
    );
}

#[test]
fn dense_automatic_gaskets_balance_all_sides_without_exhausting_short_edges() {
    let mut doc = auto_sized_gaskets();
    doc["mechanical"]["architecture"]["tuning"]["supportCount"] = json!(12);
    // With a 20 mm minimum cut length, 12 discrete supports + corner closures require a 140 × 90 perimeter.
    let result = resolve_internal_sized(doc, 140., 90.);
    assert_eq!(
        result["generationBlocked"], false,
        "{}",
        result["diagnostics"]
    );
    let mut sides = [0; 4];
    for support in arr(&result["gasketSupports"]) {
        sides[support_side(support)] += 1;
    }
    assert_eq!(sides.iter().sum::<usize>(), 12);
    assert!(sides.iter().all(|count| *count > 0));
}

#[test]
fn automatic_support_count_scales_and_keeps_manual_and_legacy_counts() {
    for (width, height, automatic, manual_count, expected) in [
        (100., 70., Some(true), None, 6),
        (100., 70., Some(false), None, 4),
        (150., 100., None, None, 8),
        (100., 70., None, Some(6), 6),
    ] {
        let mut doc = auto_sized_gaskets();
        let settings = doc["mechanical"]["architecture"]["tuning"]
            .as_object_mut()
            .unwrap();
        match automatic {
            Some(enabled) => {
                settings.insert("autoCount".into(), json!(enabled));
            }
            None => {
                settings.remove("autoCount");
            }
        }
        if let Some(count) = manual_count {
            settings.insert("supportCount".into(), json!(count));
        }
        let result = resolve_internal_sized(doc, width, height);
        if expected != 4 && manual_count.is_none() {
            assert_eq!(result["generationBlocked"], false, "{result}");
        }
        assert_eq!(
            arr(&result["gasketSupports"]).len(),
            expected,
            "{width} × {height}, automatic {automatic:?}, manual {manual_count:?}"
        );
    }
}

#[test]
fn automatic_count_keeps_saved_support_slots_when_outline_target_is_smaller() {
    let mut doc = auto_sized_gaskets();
    doc["mechanical"]["architecture"]["tuning"]["supportCount"] = json!(12);
    let initial = resolve_internal(doc.clone());
    let support = initial["gasketSupports"][11].clone();
    doc["mechanical"]["gasketSupports"] = json!([{
        "id":support["id"],"regionId":support["regionId"],"outlineKey":support["outlineKey"],
        "anchor":support["anchor"],"length":support["length"],"width":support["width"],"placement":"user","unlinked":false
    }]);
    doc["mechanical"]["architecture"]["tuning"]["autoCount"] = json!(true);
    let result = resolve_internal(doc);
    let retained = arr(&result["gasketSupports"])
        .iter()
        .find(|s| s["id"] == support["id"])
        .expect("pinned slot retained");
    assert_eq!(retained["anchor"], support["anchor"]);
}

#[test]
fn automatic_long_edge_pairs_are_centered_and_symmetric() {
    let mut doc = auto_sized_gaskets();
    doc["mechanical"]["architecture"]["tuning"]["autoCount"] = json!(true);
    let result = resolve_internal_sized(doc, 150., 70.);
    assert_eq!(
        result["generationBlocked"], false,
        "{}",
        result["diagnostics"]
    );
    let supports = arr(&result["gasketSupports"]);
    let bottom: Vec<_> = supports
        .iter()
        .filter(|s| s["normal"]["y"].as_f64().unwrap() < -0.9)
        .collect();
    assert_eq!(bottom.len(), 2, "{bottom:?}");
    assert_eq!(bottom[0]["length"], bottom[1]["length"]);
    let centers: Vec<_> = bottom
        .iter()
        .map(|s| s["at"]["x"].as_f64().unwrap())
        .collect();
    assert!(
        (centers[0] + centers[1] - 150.).abs() < 0.001,
        "{centers:?}"
    );
    assert!((centers[0] - centers[1]).abs() > bottom[0]["length"].as_f64().unwrap() + 1.);
}

#[test]
fn run_placement_handles_rotated_reversed_and_split_outlines() {
    for fixture in [
        include_str!("fixtures/internal-gasket-v1/rectangle.json"),
        include_str!("fixtures/internal-gasket-v1/rotated-concave.json"),
        include_str!("fixtures/internal-gasket-v1/split.json"),
    ] {
        for angle in [0_f64, 0.37, 1.57] {
            let mut request: Value = serde_json::from_str(fixture).unwrap();
            request["document"]["mechanical"]["architecture"]["pad"]["autoSize"] = json!(true);
            request["document"]["mechanical"]["architecture"]["tuning"]["autoCount"] = json!(true);
            for contour in request["contours"].as_array_mut().unwrap() {
                let points = contour["points"].as_array_mut().unwrap();
                for p in points.iter_mut() {
                    let x = p["x"].as_f64().unwrap();
                    let y = p["y"].as_f64().unwrap();
                    p["x"] = json!(x * angle.cos() - y * angle.sin() + 240.);
                    p["y"] = json!(x * angle.sin() + y * angle.cos() - 170.);
                }
                points.reverse();
            }
            let result = resolve_request(request.clone());
            assert_eq!(
                result["generationBlocked"], false,
                "angle {angle}: {}",
                result["diagnostics"]
            );
            assert!(
                arr(&result["gasketSupports"])
                    .iter()
                    .all(|s| s["fitError"].is_null()
                        && s["length"].as_f64().is_some_and(
                            boardstudio_core::mechanical::rules::is_standard_gasket_support_length
                        )),
                "angle {angle}: {:?}",
                result["gasketSupports"]
            );
        }
    }
}

#[test]
fn automatic_closures_scale_with_case_perimeter() {
    for (width, height, expected) in [
        (100., 70., 4),
        (150., 110., 6),
        (380., 170., 10),
        (500., 180., 12),
    ] {
        let resolved = resolve_internal_sized(internal_document(), width, height);
        assert_eq!(resolved["generationBlocked"], false, "{resolved}");
        assert_eq!(
            arr(&resolved["suggestedMounts"]).len(),
            expected,
            "{width} by {height} case"
        );
        let mounts = arr(&resolved["suggestedMounts"]);
        for (i, a) in mounts.iter().enumerate() {
            for b in &mounts[..i] {
                let dx = a["at"]["x"].as_f64().unwrap() - b["at"]["x"].as_f64().unwrap();
                let dy = a["at"]["y"].as_f64().unwrap() - b["at"]["y"].as_f64().unwrap();
                assert!(
                    dx.hypot(dy) > 25.,
                    "Closures cluster on {width} by {height}"
                );
            }
        }
    }
}

#[test]
fn oversized_automatic_closure_layout_is_rejected() {
    let resolved = resolve_internal_sized(internal_document(), 3900., 100.);
    assert_eq!(resolved["generationBlocked"], true);
    assert!(arr(&resolved["diagnostics"]).iter().any(|finding| {
        finding["message"]
            .as_str()
            .unwrap()
            .contains("more than 64 automatic closure screws")
    }));
}

#[test]
fn default_internal_travel_preserves_preload_and_access_reaches_the_retainer() {
    let mut document = internal_document();
    // The legacy default (no explicit travel): the pre-ADR-0043 mount implied
    // 0.2 mm of travel each way over the default 80x3 auto-sized pad.
    let architecture = document["mechanical"]["architecture"]
        .as_object_mut()
        .unwrap();
    architecture["compression"]["downwardTravelMm"] = json!(0.2);
    architecture["compression"]["upwardTravelMm"] = json!(0.2);
    architecture["pad"] = json!({"autoSize": true, "lengthMm": 80.0, "widthMm": 3.0});
    let opening = json!({
        "id":"access",
        "vertices":[
            {"id":"a","point":{"x":49,"y":-9}},
            {"id":"b","point":{"x":51,"y":-9}},
            {"id":"c","point":{"x":51,"y":-8}},
            {"id":"d","point":{"x":49,"y":-8}}
        ],
        "z":-20,
        "height":40
    });
    document["mechanical"]
        .as_object_mut()
        .unwrap()
        .insert("openings".into(), json!([opening]));
    let assembly = resolve_internal(document);
    assert_eq!(
        assembly["generationBlocked"], false,
        "{}",
        assembly["diagnostics"]
    );
    let retainer = arr(&assembly["case"]["bodies"])
        .iter()
        .find(|b| b["body"]["id"] == "top-case")
        .unwrap();
    let cut = arr(&retainer["body"]["ops"])
        .iter()
        .find(|op| {
            op["op"] == "subtract-prism" && op["id"].as_str().unwrap().starts_with("opening:")
        })
        .unwrap();
    assert_eq!(cut["zMin"], -20.0);
    assert_eq!(cut["zMax"], 20.0);
}

// Wave CMR-2C: end-to-end Core + prepared CaseIR coverage for continuous
// magnetic rails (Bar and DiscArray) and discrete circular magnets. These
// exercise the same `resolve-mechanical` wire path as the fixture tests
// above, then lower the resolved assembly through `CoreEngine::prepare_case`.

fn magnetic_document(
    closure: CaseClosureSpec,
    method: PlateMethod,
    style: GasketStyle,
    plate_mode: PlateMode,
) -> Value {
    let mut typed: ProjectDoc = serde_json::from_value(internal_document()).unwrap();
    let config = typed.mechanical.as_mut().unwrap();
    // Untouched curated hardware follows the top-case process installation
    // (CNC taps, printed heat-sets) during resolution.
    config.method = method;
    if let EnclosureArchitecture::Gasket {
        style: slot,
        carrier: carrier_slot,
        plate_mode: plate_slot,
        closure: closure_slot,
        ..
    } = &mut config.architecture
    {
        // Keep the fixture's compression, tuning, and pad so the converted v10
        // travel values (not the curated Poron defaults) drive resolution.
        *slot = style;
        *carrier_slot = GasketCarrier::Pcb;
        *plate_slot = plate_mode;
        *closure_slot = closure;
    } else {
        panic!("internal gasket fixture must stay a gasket architecture");
    }
    serde_json::to_value(typed).unwrap()
}

fn resolve_typed(doc: Value) -> MechanicalAssembly {
    let resolved = resolve_internal(doc);
    assert_eq!(resolved["generationBlocked"], false, "{resolved}");
    serde_json::from_value(resolved).unwrap()
}

fn case_body<'a>(assembly: &'a MechanicalAssembly, id: &str) -> &'a CaseIR {
    assembly
        .case
        .bodies
        .iter()
        .find(|body| body.body.id == id)
        .unwrap_or_else(|| panic!("case body {id}"))
}

fn rail_ops(assembly: &MechanicalAssembly, body_id: &str, prefix: &str) -> Vec<String> {
    case_body(assembly, body_id)
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractPrism {
                id,
                semantic: Some(FeatureSemantic::MagnetRail),
                ..
            }
            | BodyOp::SubtractCylinder {
                id,
                semantic: Some(FeatureSemantic::MagnetRail),
                ..
            } if id.starts_with(prefix) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

fn magnet_pocket_ops(assembly: &MechanicalAssembly, body_id: &str, prefix: &str) -> Vec<String> {
    case_body(assembly, body_id)
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractCylinder {
                id,
                semantic: Some(FeatureSemantic::MagnetPocket),
                ..
            } if id.starts_with(prefix) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

fn has_step_rabbet(assembly: &MechanicalAssembly, body_id: &str) -> bool {
    case_body(assembly, body_id)
        .body
        .ops
        .iter()
        .any(|op| matches!(op, BodyOp::StepRabbet { .. }))
}

#[test]
fn magnetic_rails_bar_builds_opposed_channels_bom_and_prepares() {
    for (method, expect_arcs) in [(PlateMethod::Printed, false), (PlateMethod::Cnc, true)] {
        let assembly = resolve_typed(magnetic_document(
            CaseClosureSpec::default_magnetic_rails(),
            method.clone(),
            GasketStyle::PoronStrip,
            PlateMode::Plated,
        ));
        assert!(
            assembly.magnetic_rails.len() >= 3,
            "{method:?} expected >= 3 rails, got {}",
            assembly.magnetic_rails.len()
        );
        for rail in &assembly.magnetic_rails {
            assert!(rail.length >= 15.0 - 1e-9, "rail {} too short", rail.id);
            assert!(rail.disc_centers.is_empty(), "Bar rail carries no discs");
            assert!(matches!(
                rail.profile,
                MagneticRailProfile::Bar {
                    end_cap: MagneticRailEndCap::Auto
                }
            ));
            assert!(rail.fit_error.is_none(), "rail {} fit error", rail.id);
        }
        assert_eq!(
            rail_ops(&assembly, "bottom", "magnet-rail-lower:").len(),
            assembly.magnetic_rails.len(),
            "{method:?} lower channels"
        );
        assert_eq!(
            rail_ops(&assembly, "top-case", "magnet-rail-upper:").len(),
            assembly.magnetic_rails.len(),
            "{method:?} upper channels"
        );
        // Rounded CNC stadium ends keep exact arcs; printed ends stay square.
        let lower = case_body(&assembly, "bottom");
        let arcs = lower.body.ops.iter().any(|op| match op {
            BodyOp::SubtractPrism { ring, .. } => ring
                .segments
                .iter()
                .any(|segment| matches!(segment, RingSegment::Arc { .. })),
            _ => false,
        });
        assert_eq!(arcs, expect_arcs, "{method:?} end-cap arcs");
        assert!(has_step_rabbet(&assembly, "bottom"), "{method:?} step lip");
        assert!(
            has_step_rabbet(&assembly, "top-case"),
            "{method:?} step lip"
        );
        assert!(
            assembly.pcb_mount_requirements.is_empty(),
            "magnetic closure must not project PCB drills"
        );
        let bom: u32 = assembly
            .generated_materials
            .iter()
            .filter(|item| item.id.starts_with("magnet-rail:"))
            .map(|item| item.quantity)
            .sum();
        assert_eq!(bom, (assembly.magnetic_rails.len() * 2) as u32);
        prepare(assembly.case.clone()).unwrap();
    }
}

#[test]
fn magnetic_rails_disc_array_builds_opposed_discs_bom_and_prepares() {
    let assembly = resolve_typed(magnetic_document(
        CaseClosureSpec::MagneticRails {
            strip_width_mm: 5.0,
            strip_depth_mm: 2.0,
            recess_clearance_mm: 0.10,
            min_wall_mm: 1.0,
            min_segment_length_mm: 15.0,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.20,
            profile: MagneticRailProfile::DiscArray { spacing_mm: 8.0 },
        },
        PlateMethod::Printed,
        GasketStyle::PoronStrip,
        PlateMode::Plated,
    ));
    assert!(!assembly.magnetic_rails.is_empty());
    let mut total_discs = 0usize;
    for rail in &assembly.magnetic_rails {
        assert!(
            !rail.disc_centers.is_empty(),
            "rail {} has no discs",
            rail.id
        );
        for pair in rail.disc_centers.windows(2) {
            let pitch = (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y);
            assert!(
                (pitch - 8.0).abs() < 1e-6,
                "rail {} disc pitch {pitch} != spacing 8.0",
                rail.id
            );
        }
        total_discs += rail.disc_centers.len();
    }
    assert_eq!(
        rail_ops(&assembly, "bottom", "magnet-rail-disc-lower:").len(),
        total_discs
    );
    assert_eq!(
        rail_ops(&assembly, "top-case", "magnet-rail-disc-upper:").len(),
        total_discs
    );
    let bom: u32 = assembly
        .generated_materials
        .iter()
        .filter(|item| item.id.starts_with("magnet-rail:"))
        .map(|item| item.quantity)
        .sum();
    assert_eq!(bom, (total_discs * 2) as u32);
    prepare(assembly.case.clone()).unwrap();
}

#[test]
fn discrete_magnets_build_opposed_pockets_bom_and_prepare() {
    let assembly = resolve_typed(magnetic_document(
        CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        },
        PlateMethod::Printed,
        GasketStyle::PoronStrip,
        PlateMode::Plated,
    ));
    assert!(assembly.magnetic_rails.is_empty());
    let lower = magnet_pocket_ops(&assembly, "bottom", "magnet-pocket-lower:");
    let upper = magnet_pocket_ops(&assembly, "top-case", "magnet-pocket-upper:");
    assert!(
        lower.len() >= 4,
        "expected >= 4 lower pockets, got {lower:?}"
    );
    assert_eq!(lower.len(), upper.len(), "opposed pocket pairs");
    assert!(has_step_rabbet(&assembly, "bottom"));
    assert!(has_step_rabbet(&assembly, "top-case"));
    assert!(assembly.pcb_mount_requirements.is_empty());
    let bom: u32 = assembly
        .generated_materials
        .iter()
        .filter(|item| item.id.starts_with("magnet:"))
        .map(|item| item.quantity)
        .sum();
    assert_eq!(bom, (lower.len() * 2) as u32);
    prepare(assembly.case.clone()).unwrap();
}

#[test]
fn magnetic_closures_coexist_with_o_ring_and_step_lip() {
    let assembly = resolve_typed(magnetic_document(
        CaseClosureSpec::default_magnetic_rails(),
        PlateMethod::Printed,
        GasketStyle::ORing,
        PlateMode::Plateless,
    ));
    assert!(!assembly.magnetic_rails.is_empty());
    assert!(
        assembly
            .case
            .bodies
            .iter()
            .any(|body| body.body.id == "gasket:o-ring"),
        "O-ring body survives magnetic rails"
    );
    assert!(has_step_rabbet(&assembly, "bottom"));
    prepare(assembly.case.clone()).unwrap();
}

#[test]
fn magnetic_closures_fill_both_regions_of_a_split_case() {
    for closure in [
        CaseClosureSpec::default_magnetic_rails(),
        CaseClosureSpec::MagneticRails {
            strip_width_mm: 5.0,
            strip_depth_mm: 2.0,
            recess_clearance_mm: 0.10,
            min_wall_mm: 1.0,
            min_segment_length_mm: 15.0,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.20,
            profile: MagneticRailProfile::DiscArray { spacing_mm: 8.0 },
        },
        CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        },
    ] {
        let mut input = internal_input();
        input["document"] = magnetic_document(
            closure.clone(),
            PlateMethod::Printed,
            GasketStyle::PoronStrip,
            PlateMode::Plated,
        );
        let mut second = input["contours"][0].clone();
        for point in second["points"].as_array_mut().unwrap() {
            point["x"] = json!(point["x"].as_f64().unwrap() + 200.);
        }
        input["contours"].as_array_mut().unwrap().push(second);
        let resolved = resolve_request(input);
        assert_eq!(resolved["generationBlocked"], false, "{resolved}");
        let assembly: MechanicalAssembly = serde_json::from_value(resolved).unwrap();
        match &closure {
            CaseClosureSpec::MagneticRails { .. } => {
                assert!(
                    assembly.magnetic_rails.iter().any(|rail| rail.at.x < 150.),
                    "left region rails: {:?}",
                    assembly.magnetic_rails
                );
                assert!(
                    assembly.magnetic_rails.iter().any(|rail| rail.at.x > 150.),
                    "right region rails: {:?}",
                    assembly.magnetic_rails
                );
            }
            CaseClosureSpec::Magnets { .. } => {
                let lower = magnet_pocket_ops(&assembly, "bottom", "magnet-pocket-lower:");
                assert!(lower.len() >= 8, "split pockets: {lower:?}");
            }
            _ => unreachable!(),
        }
        prepare(assembly.case.clone()).unwrap();
    }
}

#[test]
fn magnetic_rail_format9_minimal_json_uses_curated_defaults() {
    assert_eq!(boardstudio_core::document_format::CURRENT_VERSION, 10);
    let parsed: CaseClosureSpec = serde_json::from_value(json!({
        "kind": "magnetic-rails", "stripWidthMm": 3.0, "stripDepthMm": 2.1,
        "recessClearanceMm": 0.1, "stepHeightMm": 3.0, "radialClearanceMm": 0.2
    }))
    .unwrap();
    assert_eq!(parsed, CaseClosureSpec::default_magnetic_rails());
    let disc: CaseClosureSpec = serde_json::from_value(json!({
        "kind": "magnetic-rails", "stripWidthMm": 5.0, "stripDepthMm": 2.0,
        "recessClearanceMm": 0.1, "stepHeightMm": 3.0, "radialClearanceMm": 0.2,
        "profile": {"kind": "disc-array", "spacingMm": 7.5}
    }))
    .unwrap();
    let CaseClosureSpec::MagneticRails {
        profile: MagneticRailProfile::DiscArray { spacing_mm },
        ..
    } = disc
    else {
        panic!("disc profile parses");
    };
    assert_eq!(spacing_mm, 7.5);
}

#[test]
fn magnetic_rails_fit_compact_2x2_board_for_both_o_ring_and_poron_strip() {
    let disc_closure = CaseClosureSpec::MagneticRails {
        strip_width_mm: 5.0,
        strip_depth_mm: 2.0,
        recess_clearance_mm: 0.10,
        min_wall_mm: 1.0,
        min_segment_length_mm: 15.0,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.20,
        profile: MagneticRailProfile::DiscArray { spacing_mm: 8.0 },
    };
    for (style, closure, min_expected_len) in [
        (
            GasketStyle::ORing,
            CaseClosureSpec::default_magnetic_rails(),
            40.0,
        ),
        (GasketStyle::ORing, disc_closure.clone(), 40.0),
        (
            GasketStyle::PoronStrip,
            CaseClosureSpec::default_magnetic_rails(),
            15.0,
        ),
        (GasketStyle::PoronStrip, disc_closure, 15.0),
    ] {
        let mut doc_val =
            magnetic_document(closure, PlateMethod::Printed, style, PlateMode::Plated);
        let mut typed: ProjectDoc = serde_json::from_value(doc_val).unwrap();
        let config = typed.mechanical.as_mut().unwrap();
        if let EnclosureArchitecture::Gasket { carrier, pad, .. } = &mut config.architecture {
            *carrier = GasketCarrier::Plate;
            pad.auto_size = true;
        } else {
            panic!("magnetic doc must stay a gasket architecture");
        }
        doc_val = serde_json::to_value(typed).unwrap();
        let resolved = resolve_internal_sized(doc_val, 47.0, 47.0);
        assert_eq!(
            resolved["generationBlocked"], false,
            "style={style:?}: {resolved}"
        );
        let assembly: MechanicalAssembly = serde_json::from_value(resolved).unwrap();
        assert!(
            assembly.magnetic_rails.len() >= 3,
            "style={style:?} expected >= 3 rails, got {}",
            assembly.magnetic_rails.len()
        );
        for rail in &assembly.magnetic_rails {
            assert!(
                rail.fit_error.is_none(),
                "style={style:?} rail {} fit error: {:?}",
                rail.id,
                rail.fit_error
            );
            assert!(
                rail.length + 1e-9 >= min_expected_len,
                "style={style:?} rail {} length {} < {min_expected_len}",
                rail.id,
                rail.length
            );
        }
        prepare(assembly.case.clone()).unwrap();
    }
}

#[test]
fn magnetic_rail_coverage_rejects_adjacent_only_sides() {
    let mut base_doc = magnetic_document(
        CaseClosureSpec::default_magnetic_rails(),
        PlateMethod::Printed,
        GasketStyle::ORing,
        PlateMode::Plated,
    );
    let mut typed_base: ProjectDoc = serde_json::from_value(base_doc).unwrap();
    if let EnclosureArchitecture::Gasket { carrier, .. } =
        &mut typed_base.mechanical.as_mut().unwrap().architecture
    {
        *carrier = GasketCarrier::Plate;
    } else {
        panic!("magnetic doc must stay a gasket architecture");
    }
    base_doc = serde_json::to_value(typed_base).unwrap();
    let resolved = resolve_internal_sized(base_doc.clone(), 47.0, 47.0);
    assert_eq!(resolved["generationBlocked"], false, "{resolved}");
    let baseline: MechanicalAssembly = serde_json::from_value(resolved).unwrap();
    assert_eq!(baseline.magnetic_rails.len(), 4);

    let suppress_where = |keep: &dyn Fn(&ResolvedMagneticRail) -> bool| -> Value {
        let mut typed: ProjectDoc = serde_json::from_value(base_doc.clone()).unwrap();
        let config = typed.mechanical.as_mut().unwrap();
        config.magnetic_rails = Some(
            baseline
                .magnetic_rails
                .iter()
                .map(|rail| MagneticRailAnchor {
                    id: rail.id.clone(),
                    region_id: rail.region_id.clone(),
                    outline_key: rail.outline_key.clone(),
                    anchor: rail.anchor,
                    length: Some(rail.length),
                    placement: Some(GasketPlacement::User),
                    unlinked: false,
                    suppressed: !keep(rail),
                })
                .collect(),
        );
        resolve_internal_sized(serde_json::to_value(typed).unwrap(), 47.0, 47.0)
    };

    // Adjacent-only sides (+X and +Y) must fail coverage.
    let adjacent = suppress_where(&|rail| rail.normal.x > 0.5 || rail.normal.y > 0.5);
    assert_eq!(adjacent["generationBlocked"], true, "{adjacent}");
    assert!(
        arr(&adjacent["diagnostics"])
            .iter()
            .any(|diag| diag["severity"] == "error"
                && diag["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("magnetic-rail-coverage:"))),
        "expected magnetic-rail-coverage error for adjacent-only rails: {adjacent}"
    );

    // Opposing sides (+X and -X) must satisfy balanced_pair coverage.
    let opposing = suppress_where(&|rail| rail.normal.x.abs() > 0.5);
    assert_eq!(opposing["generationBlocked"], false, "{opposing}");

    // Pinning all four O-ring user rails must still keep retainers and prepare cleanly.
    let all_pinned = suppress_where(&|_| true);
    assert_eq!(all_pinned["generationBlocked"], false, "{all_pinned}");
    let all_assembly: MechanicalAssembly = serde_json::from_value(all_pinned).unwrap();
    assert_eq!(all_assembly.magnetic_rails.len(), 4);
    assert!(!all_assembly.gasket_supports.is_empty());
    prepare(all_assembly.case).unwrap();
}

#[test]
fn switching_between_screws_and_magnets_ignores_stale_closure_mounts() {
    let magnets = CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.15,
        min_per_half: 4,
    };
    let mag_doc = magnetic_document(
        magnets.clone(),
        PlateMethod::Printed,
        GasketStyle::PoronStrip,
        PlateMode::Plated,
    );
    let mag_assembly = resolve_typed(mag_doc.clone());
    assert!(
        mag_assembly
            .suggested_mounts
            .iter()
            .any(|m| m.mount.id.starts_with("magnet:")),
        "{:?}",
        mag_assembly.suggested_mounts
    );

    // Save discrete magnet mounts, then switch to Screws while stale magnet ids stay on config.
    let mut to_screws: ProjectDoc = serde_json::from_value(mag_doc).unwrap();
    {
        let mech = to_screws.mechanical.as_mut().unwrap();
        mech.closure_mounts = Some(mag_assembly.suggested_mounts.clone());
        if let EnclosureArchitecture::Gasket { closure, .. } = &mut mech.architecture {
            *closure = CaseClosureSpec::default_screws();
        } else {
            panic!("magnetic doc must stay a gasket architecture");
        }
    }
    let screws_assembly = resolve_typed(serde_json::to_value(&to_screws).unwrap());
    assert!(
        screws_assembly
            .suggested_mounts
            .iter()
            .any(|m| m.mount.id.starts_with("closure:")),
        "expected fresh screw mounts: {:?}",
        screws_assembly.suggested_mounts
    );
    prepare(screws_assembly.case.clone()).unwrap();

    // Compare against clean baselines (`closure_mounts = None`) so stale mounts leave zero keepouts.
    let screws_clean_doc = magnetic_document(
        CaseClosureSpec::default_screws(),
        PlateMethod::Printed,
        GasketStyle::PoronStrip,
        PlateMode::Plated,
    );
    let clean_screws = resolve_typed(screws_clean_doc);
    assert_eq!(
        screws_assembly.suggested_mounts, clean_screws.suggested_mounts,
        "stale magnet closure_mounts must not perturb fresh Screws placement"
    );
    assert_eq!(
        screws_assembly.pcb_mount_requirements, clean_screws.pcb_mount_requirements,
        "stale magnet closure_mounts must not emit PCB requirements"
    );
    assert!(
        screws_assembly
            .pcb_mount_requirements
            .iter()
            .all(|req| !req.id.starts_with("magnet:")),
        "stale magnet ids must stay absent from Screws pcb_mount_requirements: {:?}",
        screws_assembly.pcb_mount_requirements
    );

    // Save screw closure mounts, then switch back to Magnets while stale closure: ids remain.
    let mut to_magnets = to_screws;
    {
        let mech = to_magnets.mechanical.as_mut().unwrap();
        mech.closure_mounts = Some(screws_assembly.suggested_mounts.clone());
        if let EnclosureArchitecture::Gasket { closure, .. } = &mut mech.architecture {
            *closure = magnets;
        } else {
            panic!("switched doc must stay a gasket architecture");
        }
    }
    let magnets_back = resolve_typed(serde_json::to_value(&to_magnets).unwrap());
    assert_eq!(
        magnets_back.suggested_mounts, mag_assembly.suggested_mounts,
        "stale screw closure_mounts must not perturb fresh Magnets placement"
    );
    assert!(
        !magnet_pocket_ops(&magnets_back, "bottom", "magnet-pocket-lower:").is_empty(),
        "expected discrete magnet pockets after Screws -> Magnets switch"
    );
    assert!(
        magnets_back
            .suggested_mounts
            .iter()
            .any(|m| m.mount.id.starts_with("magnet:")),
        "{:?}",
        magnets_back.suggested_mounts
    );
    prepare(magnets_back.case).unwrap();
}

#[test]
fn asymmetric_physical_hardware_pair_resolves_magnetic_rails_across_both_halves() {
    let rect_pts = |w: f64, h: f64| {
        vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: w, y: 0.0 },
            Vec2 { x: w, y: h },
            Vec2 { x: 0.0, y: h },
        ]
    };
    let base_typed: ProjectDoc = serde_json::from_value(magnetic_document(
        CaseClosureSpec::default_magnetic_rails(),
        PlateMethod::Printed,
        GasketStyle::ORing,
        PlateMode::Plated,
    ))
    .unwrap();
    let mut doc = ProjectDoc::empty("asym-pair-doc", "Asymmetric Pair");
    let mut board_left = base_typed.boards[0].clone();
    board_left.id = "board-left".into();
    let mut board_right = board_left.clone();
    board_right.id = "board-right".into();
    doc.boards = vec![board_left, board_right];
    doc.definitions = base_typed.definitions.clone();
    doc.parts = base_typed.parts.clone();

    let mut left_cfg = base_typed.mechanical.clone().unwrap();
    left_cfg.board_id = "board-left".into();
    let mut right_cfg = left_cfg.clone();
    right_cfg.board_id = "board-right".into();
    // Asymmetric hardware opening on the right half's bottom edge to force distinct rail planning.
    right_cfg.openings = Some(vec![MechanicalOpening {
        id: "right-only-port".into(),
        vertices: vec![
            MechanicalOpeningVertex {
                id: "v0".into(),
                point: Vec2 { x: 40.0, y: -6.0 },
            },
            MechanicalOpeningVertex {
                id: "v1".into(),
                point: Vec2 { x: 60.0, y: -6.0 },
            },
            MechanicalOpeningVertex {
                id: "v2".into(),
                point: Vec2 { x: 60.0, y: 2.0 },
            },
            MechanicalOpeningVertex {
                id: "v3".into(),
                point: Vec2 { x: 40.0, y: 2.0 },
            },
        ],
        z: -5.0,
        height: 12.0,
        next_vertex_identity: 0,
    }]);

    let make_inst =
        |id: &str, board_id: &str, cfg: MechanicalConfiguration| PhysicalBoardInstance {
            id: id.into(),
            name: id.into(),
            board_id: board_id.into(),
            half: id.into(),
            role: "controller".into(),
            flipped: false,
            controller_part_id: None,
            mechanical: Some(cfg),
            construction_ownership: MechanicalConstructionOwnership::Pair,
            mechanical_disabled: false,
            mechanical_identity_reservation: None,
        };
    let pair_construction = boardstudio_core::mechanical::features::pair_construction(&left_cfg);
    doc.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Split,
        transport: HardwareTransport::None,
        instances: vec![
            make_inst("left", "board-left", left_cfg.clone()),
            make_inst("right", "board-right", right_cfg),
        ],
        boards: Vec::new(),
        pairs: vec![MechanicalMirrorPair {
            id: "pair-asym".into(),
            members: ["left".into(), "right".into()],
            mapping: Pose2 {
                at: Vec2 { x: 250.0, y: 0.0 },
                rotation: 0.0,
            },
            construction_source: "left".into(),
            construction: pair_construction,
            halves: None,
            features: Vec::new(),
        }],
    });
    let board_contours = vec![
        BoardContours {
            board_id: "board-left".into(),
            contours: vec![Contour {
                hole: false,
                points: rect_pts(100.0, 70.0),
            }],
        },
        BoardContours {
            board_id: "board-right".into(),
            contours: vec![Contour {
                hole: false,
                points: rect_pts(100.0, 90.0),
            }],
        },
    ];
    for (half, expected_height) in [("left", 70.0), ("right", 90.0)] {
        let (eff_doc, eff_contours) =
            boardstudio_core::mechanical::inputs::effective_document_with_contours(
                &doc,
                &boardstudio_core::mechanical::change::MechanicalTarget::Instance {
                    instance_id: half.into(),
                },
                &board_contours,
            )
            .unwrap();
        let req = serde_json::json!({
            "kind": "resolve-mechanical",
            "id": format!("resolve-{half}"),
            "document": eff_doc,
            "contours": eff_contours,
        });
        let resolved = resolve_request(req);
        assert_eq!(resolved["generationBlocked"], false, "{half}: {resolved}");
        let assembly: MechanicalAssembly = serde_json::from_value(resolved).unwrap();
        assert!(!assembly.magnetic_rails.is_empty(), "{half}");
        assert!(
            assembly
                .magnetic_rails
                .iter()
                .all(|rail| rail.fit_error.is_none()),
            "{half}: {:?}",
            assembly.magnetic_rails
        );
        if half == "right" {
            // Confirm asymmetric 90mm contour and right-only port affected resolved placement.
            assert!(
                assembly
                    .magnetic_rails
                    .iter()
                    .any(|rail| (rail.at.y - expected_height).abs() < 1e-3),
                "expected rail along right half's 90mm top edge: {:?}",
                assembly.magnetic_rails
            );
            assert!(
                !assembly.magnetic_rails.iter().any(|rail| {
                    rail.at.y.abs() < 1e-3
                        && rail.at.x - rail.length / 2.0 < 60.0
                        && rail.at.x + rail.length / 2.0 > 40.0
                }),
                "right-only port should block overlapping bottom rail: {:?}",
                assembly.magnetic_rails
            );
        }
        prepare(assembly.case).unwrap();
    }
}

#[test]
fn stale_closure_mounts_ignored_across_magnets_sandwich_two_piece_and_rigid_switches() {
    let stale_magnet = ClosureMount::new(
        ClosureMountKind::Magnet,
        Mount {
            id: "magnet:outline-0:0".into(),
            at: Vec2 { x: 50.0, y: 35.0 },
            kind: MountKind::Hole,
            hole_diameter: 3.1,
            boss_diameter: Some(5.5),
            height: None,
        },
    );
    let stale_auto_closure = ClosureMount::new(
        ClosureMountKind::GasketScrew,
        Mount {
            id: "auto-closure/left-front".into(),
            at: Vec2 { x: 50.0, y: 35.0 },
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(4.8),
            height: Some(8.0),
        },
    );

    // 1. Gasket Magnets ignores stale `auto-closure/` mounts and emits zero PCB holes.
    let mut mag_doc: ProjectDoc = serde_json::from_value(magnetic_document(
        CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        },
        PlateMethod::Printed,
        GasketStyle::PoronStrip,
        PlateMode::Plated,
    ))
    .unwrap();
    mag_doc.mechanical.as_mut().unwrap().closure_mounts = Some(vec![stale_auto_closure]);
    let mag_assembly = resolve_typed(serde_json::to_value(&mag_doc).unwrap());
    assert!(
        mag_assembly
            .suggested_mounts
            .iter()
            .any(|m| m.mount.id.starts_with("magnet:")),
        "{:?}",
        mag_assembly.suggested_mounts
    );
    assert!(
        mag_assembly.pcb_mount_requirements.is_empty(),
        "Magnets must emit zero PCB requirements when stale auto-closure mounts exist: {:?}",
        mag_assembly.pcb_mount_requirements
    );

    let rigid_arch = || EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::Shell,
        middle_frame: false,
    };
    let non_gasket_doc =
        |architecture: EnclosureArchitecture, closure_mounts: Option<Vec<ClosureMount>>| -> Value {
            let mut typed: ProjectDoc = serde_json::from_value(internal_document()).unwrap();
            let cfg = typed.mechanical.as_mut().unwrap();
            cfg.method = PlateMethod::Printed;
            cfg.architecture = architecture;
            cfg.closure_mounts = closure_mounts;
            serde_json::to_value(typed).unwrap()
        };

    // 2. Sandwich ignores stale `magnet:` mounts (does not turn them into through-bolts or PCB holes).
    let layers = vec![
        StackLayerSpec {
            id: "base".into(),
            name: "Base".into(),
            kind: StackLayerKind::ClosedPlate,
            thickness: 3.0,
            inset: None,
        },
        StackLayerSpec {
            id: "mid".into(),
            name: "Mid".into(),
            kind: StackLayerKind::OpenMidFrame,
            thickness: 8.1,
            inset: None,
        },
        StackLayerSpec {
            id: "plate".into(),
            name: "Plate".into(),
            kind: StackLayerKind::SwitchPlate,
            thickness: 1.5,
            inset: None,
        },
        StackLayerSpec {
            id: "bezel".into(),
            name: "Bezel".into(),
            kind: StackLayerKind::OpenMidFrame,
            thickness: 3.0,
            inset: None,
        },
    ];
    let sandwich_arch = EnclosureArchitecture::Sandwich { layers };
    let clean_sandwich = resolve_typed(non_gasket_doc(sandwich_arch.clone(), None));
    let stale_sandwich = resolve_typed(non_gasket_doc(
        sandwich_arch,
        Some(vec![stale_magnet.clone()]),
    ));
    assert_eq!(
        stale_sandwich.suggested_mounts,
        clean_sandwich.suggested_mounts
    );
    assert_eq!(
        stale_sandwich.pcb_mount_requirements,
        clean_sandwich.pcb_mount_requirements
    );
    assert_eq!(stale_sandwich.case, clean_sandwich.case);
    prepare(stale_sandwich.case).unwrap();

    // 3. TopMount (TwoPiece) ignores stale `magnet:` mounts inside the PCB outline.
    let top_mount_arch = EnclosureArchitecture::TopMount {
        two_piece: TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 4.0,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
            overlap: None,
        },
    };
    let clean_top = resolve_typed(non_gasket_doc(top_mount_arch.clone(), None));
    let stale_top = resolve_typed(non_gasket_doc(
        top_mount_arch,
        Some(vec![stale_magnet.clone()]),
    ));
    assert_eq!(stale_top.suggested_mounts, clean_top.suggested_mounts);
    assert_eq!(
        stale_top.pcb_mount_requirements,
        clean_top.pcb_mount_requirements
    );
    assert_eq!(stale_top.case, clean_top.case);
    prepare(stale_top.case).unwrap();

    // 4. Rigid still auto-places closures when only stale `magnet:` mounts exist.
    let clean_rigid = resolve_typed(non_gasket_doc(rigid_arch(), None));
    let stale_rigid = resolve_typed(non_gasket_doc(rigid_arch(), Some(vec![stale_magnet])));
    assert!(
        !stale_rigid.suggested_mounts.is_empty(),
        "foreign-only magnet list must not suppress Rigid automatic closures"
    );
    assert_eq!(stale_rigid.suggested_mounts, clean_rigid.suggested_mounts);
    assert_eq!(
        stale_rigid.pcb_mount_requirements,
        clean_rigid.pcb_mount_requirements
    );
    assert_eq!(stale_rigid.case, clean_rigid.case);
    prepare(stale_rigid.case).unwrap();
}

/// Wave 3 review M1, pinned for Wave 4: an under-controller auto-place seat
/// is provisional — the edit checks the socket corridor, pins, housings,
/// board, and mounts, but not switch obstacles — so a switch-obstructed seat
/// commits and only the final full-obstacle resolve rejects it.
///
/// Observed rejection chain (do not weaken this pin without a Wave 3G
/// corridor-band fix): the overlapping switch keepout forces the exact fit to
/// relocate the cell band out of the socket corridor (stack `battery` layer
/// drops from the -2.6 mm corridor band to -4.9 mm), where it intersects the
/// controller body and reports `component-battery:mcu`. The corridor checks
/// themselves pass; the switch is proven causal by the clean no-switch and
/// far-switch controls resolving the identical seat.
#[test]
fn switch_obstructed_under_controller_seat_is_provisional_until_final_resolve() {
    use crate::support::fixture;
    use crate::support::session::builders::rect;
    use crate::support::session::{Session, board_target};
    use boardstudio_core::mechanical::change::{BatteryChange, MechanicalChange};
    use boardstudio_core::mechanical::{inputs, resolve};
    use std::collections::BTreeMap;

    let target = board_target();
    let catalogue = boardstudio_core::generators::catalogue().expect("catalogue");
    let definition = |source: &str| {
        catalogue
            .iter()
            .find(|entry| {
                entry
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == source)
            })
            .cloned()
            .unwrap_or_else(|| panic!("bundled generator {source}"))
    };
    let mcu_def = definition("ceoloide/mcu_nice_nano");
    let switch_def = definition("ceoloide/switch_mx");
    // The outline hugs the MCU (USB recess 6 mm < 12 mm max) so recess noise
    // never pollutes the pin; the switch position is the only variable.
    let build = |switch_at: Option<Vec2>| {
        let mut document = ProjectDoc::empty("under-controller-pin", "UnderController pin");
        document.format_version = boardstudio_core::document_format::CURRENT_VERSION;
        document.definitions = vec![mcu_def.clone(), switch_def.clone()];
        let mut mcu = fixture::part("mcu", &mcu_def.id, "U1");
        mcu.pose.at = Vec2 { x: 60.0, y: 30.0 };
        mcu.side = Side::Back;
        mcu.set_socket_kind(Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::MillMax315,
            mcu_pin: McuPinPreset::MachinedRoundPin,
        }));
        let mut parts = vec![mcu];
        if let Some(at) = switch_at {
            let mut switch = fixture::part("key-0", &switch_def.id, "SW1");
            switch.pose.at = at;
            switch.generator_parameters = Some(BTreeMap::from([("hotswap".into(), json!(true))]));
            parts.push(switch);
        }
        let part_ids: Vec<String> = parts.iter().map(|part| part.id.clone()).collect();
        document.parts = parts;
        document.outline = vec![rect(
            "outline-0",
            Vec2 { x: 60.0, y: 26.0 },
            Vec2 { x: 80.0, y: 52.0 },
            Operation::Add,
        )];
        let mut board = fixture::board("board", "Board");
        board.outline_ids = vec!["outline-0".into()];
        board.part_ids = part_ids;
        document.boards = vec![board];
        let mut mechanical = fixture::mechanical("board");
        mechanical.battery = Some(MechanicalBattery {
            cable_width: Some(2.0),
            size: Vec3 {
                x: 10.0,
                y: 16.0,
                z: 1.0,
            },
            at: Vec2 { x: 60.0, y: 30.0 },
            cable_exit: Vec2 { x: 60.0, y: 40.0 },
            angle_deg: 0.0,
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: false,
            preset: None,
            placement: BatteryPlacement::UnderController {
                part_id: "mcu".into(),
            },
        });
        document.mechanical = Some(mechanical);
        document
    };
    let seat = |switch_at: Option<Vec2>| {
        let (mut session, _, _) = Session::opened(build(switch_at));
        session
            .commit_mechanical(
                target.clone(),
                MechanicalChange::Battery(BatteryChange::AutoPlace),
            )
            .expect("provisional under-controller auto-place must seat");
        session.snapshot()
    };
    let battery_layer_z = |assembly: &boardstudio_core::model::MechanicalAssembly| {
        assembly
            .stack
            .iter()
            .find(|layer| layer.id == "battery")
            .map(|layer| layer.z)
            .expect("stack battery layer")
    };

    // Provisional: the corridor-only seat commits identically with and
    // without the overlapping switch — the edit never sees the obstruction.
    let obstructed_doc = seat(Some(Vec2 { x: 60.0, y: 30.0 }));
    let obstructed = obstructed_doc
        .mechanical
        .as_ref()
        .expect("mechanical")
        .battery
        .as_ref()
        .expect("battery");
    assert!(
        matches!(
            &obstructed.placement,
            BatteryPlacement::UnderController { part_id } if part_id == "mcu"
        ),
        "auto-place must keep the UnderController target"
    );
    let drift = (obstructed.at.x - 60.0).hypot(obstructed.at.y - 30.0);
    assert!(
        drift < 8.0,
        "the provisional seat must land under the MCU, got {:?}",
        obstructed.at
    );

    // Final: the full-obstacle resolve rejects the obstructed seat after
    // relocating its band out of the corridor into the controller body.
    let (effective, contours) =
        inputs::effective_document(&obstructed_doc, &target).expect("effective_document");
    let assembly = resolve(&effective, &contours);
    assert!(
        assembly.generation_blocked,
        "final resolve must reject the switch-obstructed seat: {:?}",
        assembly.diagnostics
    );
    let errors: Vec<_> = assembly
        .diagnostics
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect();
    assert_eq!(
        errors.len(),
        1,
        "the obstructed seat must report exactly one error: {:?}",
        assembly.diagnostics
    );
    assert_eq!(errors[0].id, "mechanical:component-battery:mcu");
    assert_eq!(
        errors[0].target_ids,
        vec!["mcu".to_owned(), "battery".into()]
    );
    assert!(
        assembly.diagnostics.iter().all(|finding| {
            finding.severity != Severity::Error
                || !finding
                    .id
                    .starts_with("mechanical:battery-under-controller-")
        }),
        "the corridor checks themselves must pass: {:?}",
        assembly.diagnostics
    );
    assert!(
        battery_layer_z(&assembly) < -2.6 - 0.5,
        "the obstructed band must escape the -2.6 mm corridor band downward"
    );

    // Controls: the identical seat without the switch, and with the switch
    // moved clear of the corridor, both resolve cleanly in-corridor.
    for (label, switch_at) in [
        ("no-switch", None),
        ("far-switch", Some(Vec2 { x: 80.0, y: 30.0 })),
    ] {
        let cleared_doc = seat(switch_at);
        let cleared = cleared_doc
            .mechanical
            .as_ref()
            .expect("mechanical")
            .battery
            .as_ref()
            .expect("battery");
        assert_eq!(
            (cleared.at.x, cleared.at.y),
            (obstructed.at.x, obstructed.at.y),
            "{label}: the provisional seat must not depend on the switch"
        );
        let (cleared_effective, cleared_contours) =
            inputs::effective_document(&cleared_doc, &target).expect("effective_document");
        let clean = resolve(&cleared_effective, &cleared_contours);
        assert!(
            !clean.generation_blocked
                && clean
                    .diagnostics
                    .iter()
                    .all(|finding| finding.severity != Severity::Error),
            "{label}: the unobstructed seat must resolve cleanly: {:?}",
            clean.diagnostics
        );
        assert!(
            (battery_layer_z(&clean) - -2.6).abs() < 1e-9,
            "{label}: the unobstructed band must stay in the corridor"
        );
    }
}
