use crate::support::fixture::request;
use crate::support::query;
use crate::support::session::resolve_case;
use boardstudio_core::{CoreEngine, artifact, model::*};
use serde_json::{Value, json};

fn document() -> Value {
    let mut doc = query::module_host_document();
    doc["moduleDefinitions"] = query::module_reference_definition(5.0, -5.0);
    doc["modules"] = json!([{
        "id":"module-1","definitionId":"reference","hostBoardId":"host","hostFace":"front","facingFace":"front",
        "at":{"x":20,"y":-5},"rotation":90,"gap":3,"attachment":"board",
        "mountSupports":[{"mountId":"mh1","outerDiameter":6,"holeDiameter":2.8,"z":0.8,"height":3}]
    }]);
    doc["mechanical"] = query::rigid_mechanical("host", 6.0);
    doc
}

fn rect_points(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Vec2> {
    vec![
        Vec2 { x: x0, y: y0 },
        Vec2 { x: x1, y: y0 },
        Vec2 { x: x1, y: y1 },
        Vec2 { x: x0, y: y1 },
    ]
}

fn host_outline() -> Vec<Contour> {
    vec![Contour {
        hole: false,
        points: rect_points(-40.0, -40.0, 40.0, 40.0),
    }]
}

/// The resolved assembly, asserting the blocked gate the same way every
/// board-support test does. Returned owned so callers keep plain indexing.
fn resolved_assembly(doc: &Value, blocked: bool) -> Value {
    let resolved = resolve_case(&mut CoreEngine::new(), "case", doc, host_outline());
    let assembly = resolved["assembly"].clone();
    assert_eq!(
        assembly["generationBlocked"], blocked,
        "{}",
        assembly["diagnostics"]
    );
    assembly
}

/// The exported standoff body for the single `mh1` fixture mount, if any.
fn standoff_body(assembly: &Value) -> Option<&Value> {
    assembly["case"]["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|body| body["body"]["id"] == "module-standoff/module-1/mh1")
}

/// Whether any entry of a findings/diagnostics array matches.
fn has_entry(items: &Value, matches: impl Fn(&Value) -> bool) -> bool {
    items.as_array().unwrap().iter().any(matches)
}

/// The x/y extent of point values, for the standoff-width and drill-pattern
/// assertions that each used to fold the same four extrema by hand.
fn point_bounds(points: &[Value]) -> (f64, f64, f64, f64) {
    let mut bounds = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for point in points {
        let x = point["x"].as_f64().unwrap();
        let y = point["y"].as_f64().unwrap();
        bounds.0 = bounds.0.min(x);
        bounds.1 = bounds.1.max(x);
        bounds.2 = bounds.2.min(y);
        bounds.3 = bounds.3.max(y);
    }
    bounds
}

fn host_export(token: &str, project: ProjectDoc) -> Result<ExportArtifact, ArtifactError> {
    artifact::kicad::export(PrepareExportRequest {
        snapshot_token: token.into(),
        expected_revision: 0,
        document: project,
        target: ExportTarget::Board {
            board_id: "host".into(),
        },
        contours: host_outline(),
        model_paths: Default::default(),
    })
}

fn host_preview(token: &str, project: ProjectDoc) -> Value {
    match artifact::kicad::preview(PrepareExportRequest {
        snapshot_token: token.into(),
        expected_revision: 0,
        document: project,
        target: ExportTarget::Board {
            board_id: "host".into(),
        },
        contours: host_outline(),
        model_paths: Default::default(),
    }) {
        Ok(result) => json!({ "kind": "preview-board", "result": result }),
        Err(error) => json!({ "kind": "error", "error": error }),
    }
}

#[test]
fn board_attached_supports_export_host_npth_holes_and_real_standoff_solids() {
    let doc = document();
    let module_scene = request(
        &mut CoreEngine::new(),
        json!({"id":"modules","kind":"resolve-modules","document":doc.clone(),"boardId":"host","previewTopZ":0.8}),
    );
    assert_eq!(module_scene["kind"], "modules-resolved", "{module_scene}");
    let resolved_support = &module_scene["result"]["modules"][0]["mountSupports"][0];
    assert_eq!(resolved_support["mountId"], "mh1");
    assert!((resolved_support["at"]["x"].as_f64().unwrap() - 25.0).abs() < 1e-8);
    assert!((resolved_support["at"]["y"].as_f64().unwrap() + 10.0).abs() < 1e-8);
    assert!((resolved_support["holeDiameter"].as_f64().unwrap() - 2.8).abs() < 1e-8);
    let support_preview = module_scene["result"]["preview"]["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|body| body["body"]["id"] == "module-standoff/module-1/mh1")
        .expect("the standalone standoff is visible in the board-attached module preview");
    assert!((support_preview["body"]["z"].as_f64().unwrap() - 0.8).abs() < 1e-8);
    assert!((support_preview["body"]["thickness"].as_f64().unwrap() - 3.0).abs() < 1e-8);

    let assembly = resolved_assembly(&doc, false);

    let standoff = standoff_body(&assembly).expect("a separate exported standoff body");
    assert_eq!(standoff["body"]["role"], "spacer");
    assert!((standoff["body"]["z"].as_f64().unwrap() - 0.0).abs() < 1e-8);
    assert!((standoff["body"]["thickness"].as_f64().unwrap() - 3.0).abs() < 1e-8);
    let contours = standoff["contours"].as_array().unwrap();
    assert!(
        contours.iter().any(|contour| contour["hole"] == true),
        "standoff keeps its bore contour"
    );
    // BodyOp standoffs carry the annulus as contours + Extrude ops; verify the
    // real diameters from the settled contours.
    let width_of = |points: &[Value]| {
        let (min_x, max_x, _, _) = point_bounds(points);
        max_x - min_x
    };
    let outer_contour = contours
        .iter()
        .find(|contour| contour["hole"] == false)
        .unwrap()["points"]
        .as_array()
        .unwrap();
    assert!((width_of(outer_contour) - 6.0).abs() < 0.05, "{standoff}");
    let inner_contour = contours
        .iter()
        .find(|contour| contour["hole"] == true)
        .unwrap()["points"]
        .as_array()
        .unwrap();
    assert!((width_of(inner_contour) - 2.8).abs() < 0.05, "{standoff}");
    let prepared = request(
        &mut CoreEngine::new(),
        json!({"id":"standoff","kind":"prepare-case","ir":{"revision":0,"bodies":[standoff]}}),
    );
    assert_eq!(prepared["kind"], "case-prepared", "{prepared}");
    let prepared_standoff = &prepared["ir"]["bodies"][0];
    assert_eq!(
        prepared_standoff["body"]["id"],
        "module-standoff/module-1/mh1"
    );
    let ops = prepared_standoff["body"]["ops"].as_array().unwrap();
    assert_eq!(ops.len(), 1, "{prepared_standoff}");
    assert_eq!(ops[0]["op"], "extrude");
    assert!((ops[0]["zMin"].as_f64().unwrap() - 0.0).abs() < 1e-8);
    assert!((ops[0]["zMax"].as_f64().unwrap() - 3.0).abs() < 1e-8);
    assert_eq!(ops[0]["holes"].as_array().unwrap().len(), 1);

    let pcb_reference = &assembly["pcbReference"];
    let drilled_hole = pcb_reference["contours"]
        .as_array()
        .unwrap()
        .iter()
        .find(|contour| {
            contour["hole"] == true
                && contour["points"].as_array().unwrap().iter().all(|point| {
                    let x = point["x"].as_f64().unwrap();
                    let y = point["y"].as_f64().unwrap();
                    ((x - 25.0).powi(2) + (y + 10.0).powi(2)).sqrt() > 1.3
                })
        })
        .expect("the host PCB reference has a hole at the transformed source mount");
    let hole_points = drilled_hole["points"].as_array().unwrap();
    let (min_x, max_x, min_y, max_y) = point_bounds(hole_points);
    assert!((min_x - 23.6).abs() < 0.05);
    assert!((max_x - 26.4).abs() < 0.05);
    assert!((min_y + 11.4).abs() < 0.05);
    assert!((max_y + 8.6).abs() < 0.05);

    let project: ProjectDoc = serde_json::from_value(doc).unwrap();
    let exported = host_export("module-support-host-drill", project).unwrap();
    let board = &exported
        .files
        .iter()
        .find(|file| file.filename.ends_with(".kicad_pcb"))
        .unwrap()
        .content;
    assert!(board.contains("(pad \"\" np_thru_hole circle"), "{board}");
    assert!(board.contains("(at 25 10)"), "{board}");
    assert!(board.contains("(size 2.8 2.8)"), "{board}");
    assert!(board.contains("(drill 2.8)"), "{board}");
    assert!(
        board.contains("exclude_from_pos_files exclude_from_bom"),
        "{board}"
    );
    assert_eq!(
        board.matches("(footprint ").count(),
        1,
        "only the explicit host mounting hole is exported"
    );
    let preview: Value = serde_json::from_str(&artifact::request(
        &json!({"id":"preview","kind":"preview-board","revision":0,"source":board}).to_string(),
    ))
    .unwrap();
    assert_eq!(preview["kind"], "preview-board", "{preview}");
    assert!(
        preview["result"]["holes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|hole| {
                let points = hole.as_array().unwrap();
                let (min_x, max_x, min_y, max_y) = point_bounds(points);
                (min_x - 23.6).abs() < 0.01
                    && (max_x - 26.4).abs() < 0.01
                    && (min_y + 11.4).abs() < 0.01
                    && (max_y + 8.6).abs() < 0.01
            }),
        "{preview}"
    );
}

#[test]
fn board_attached_supports_contact_below_host_with_back_facing_module() {
    let mut doc = document();
    doc["modules"][0]["hostFace"] = json!("back");
    doc["modules"][0]["facingFace"] = json!("back");
    doc["modules"][0]["mountSupports"][0]["z"] = json!(-3.8);

    let assembly = resolved_assembly(&doc, false);
    let standoff = standoff_body(&assembly).expect("a separate below-board standoff body");
    assert!((standoff["body"]["z"].as_f64().unwrap() + 4.6).abs() < 1e-8);
    assert!((standoff["body"]["thickness"].as_f64().unwrap() - 3.0).abs() < 1e-8);
    let drilled_hole = assembly["pcbReference"]["contours"]
        .as_array()
        .unwrap()
        .iter()
        .find(|contour| {
            contour["hole"] == true && {
                let points = contour["points"].as_array().unwrap();
                let x = points.iter().map(|p| p["x"].as_f64().unwrap()).sum::<f64>()
                    / points.len() as f64;
                let y = points.iter().map(|p| p["y"].as_f64().unwrap()).sum::<f64>()
                    / points.len() as f64;
                (x - 25.0).abs() < 0.01 && (y + 10.0).abs() < 0.01
            }
        })
        .expect("the below-module mount also becomes a host PCB drill");
    let points = drilled_hole["points"].as_array().unwrap();
    let (_, _, _, max_y) = point_bounds(points);
    assert!((max_y + 8.6).abs() < 0.05);
}

#[test]
fn invalid_board_standoff_endpoint_is_blocked_without_guessing_a_host_drill() {
    let mut doc = document();
    doc["modules"][0]["mountSupports"][0]["z"] = json!(0.7);
    let module_scene = request(
        &mut CoreEngine::new(),
        json!({"id":"modules","kind":"resolve-modules","document":doc.clone(),"boardId":"host"}),
    );
    assert!(
        has_entry(&module_scene["result"]["findings"], |finding| {
            finding["id"] == "module/module-1/host-drill"
                && finding["scope"] == "pcb"
                && finding["severity"] == "error"
        }),
        "{}",
        module_scene["result"]["findings"]
    );
    let assembly = resolved_assembly(&doc, true);
    assert!(
        has_entry(&assembly["diagnostics"], |finding| {
            finding["id"] == "mechanical:module/module-1/mount-support"
                && finding["message"]
                    .as_str()
                    .unwrap()
                    .contains("span the selected module-to-host gap")
        }),
        "{}",
        assembly["diagnostics"]
    );
    assert!(standoff_body(&assembly).is_none());
    assert!(
        !assembly["pcbReference"]["contours"]
            .as_array()
            .unwrap()
            .iter()
            .any(|contour| {
                contour["hole"] == true
                    && contour["points"].as_array().unwrap().iter().any(|point| {
                        ((point["x"].as_f64().unwrap() - 25.0).powi(2)
                            + (point["y"].as_f64().unwrap() + 10.0).powi(2))
                        .sqrt()
                            < 1.5
                    })
            })
    );
}

#[test]
fn missing_or_partial_board_mount_configuration_blocks_pcb_fabrication() {
    for (partial, expected_holes) in [(false, 0usize), (true, 1usize)] {
        let mut doc = document();
        if partial {
            doc["moduleDefinitions"][0]["mounts"] = json!([
                {"sourceId":"mh1","at":{"x":5,"y":-5},"diameter":2.2},
                {"sourceId":"mh2","at":{"x":-5,"y":5},"diameter":2.2}
            ]);
        } else {
            doc["modules"][0]["mountSupports"] = json!([]);
            let assembly = resolved_assembly(&doc, true);
            assert!(
                has_entry(&assembly["diagnostics"], |finding| {
                    finding["id"] == "module/module-1/board-support/mh1"
                        && finding["scope"] == "pcb"
                }),
                "{}",
                assembly["diagnostics"]
            );
            assert!(standoff_body(&assembly).is_none());
        }

        let project: ProjectDoc = serde_json::from_value(doc).unwrap();
        let project_for_export = project.clone();
        let preview = host_preview(
            if partial {
                "partial-module-support"
            } else {
                "missing-module-support"
            },
            project,
        );
        assert_eq!(preview["kind"], "preview-board", "{preview}");
        assert!(
            has_entry(&preview["result"]["diagnostics"], |diagnostic| {
                diagnostic
                    .as_str()
                    .unwrap()
                    .contains("omits 1 unconfigured source mounting drill")
            }),
            "{}",
            preview["result"]["diagnostics"]
        );
        assert_eq!(
            preview["result"]["holes"].as_array().unwrap().len(),
            expected_holes,
            "preview includes only configured host drills (partial={partial})"
        );
        let error = host_export(
            if partial {
                "partial-module-support"
            } else {
                "missing-module-support"
            },
            project_for_export,
        )
        .expect_err("a source-mounted board module cannot export an incomplete host-drill pattern");
        assert!(error.message.contains("Every source mount"), "{error:?}");
    }
}

#[test]
fn pinned_splitter_edge_mounts_keep_standoffs_with_partial_contact_warning() {
    let source = include_str!(
        "../../catalogue/modules/sources/sadekbaroudi-vik/pcb/vik-splitter/vik-splitter.kicad_pcb"
    );
    let imported: Value = serde_json::from_str(&artifact::request(&json!({
        "id":"import","kind":"import-module-board","definitionId":"vik:splitter","name":"VIK splitter",
        "source":source,
        "provenance":{"repository":"https://github.com/sadekbaroudi/vik","revision":"cd5d16e4cd9137a229fc673412a89d75f4e64553","path":"pcb/vik-splitter","license":"CC-BY-SA-4.0"},
        "family":"expansion","variant":"source population"
    }).to_string())).unwrap();
    assert_eq!(imported["kind"], "import-module-board", "{imported}");
    let mut definition = imported["result"].clone();
    definition["id"] = json!("vik:splitter");
    let mounts = definition["mounts"].as_array().unwrap();
    assert_eq!(mounts.len(), 2);
    let supports = mounts
        .iter()
        .map(|mount| {
            json!({
                "mountId":mount["sourceId"],"outerDiameter":6,"holeDiameter":2.8,"z":-3.8,"height":3
            })
        })
        .collect::<Vec<_>>();

    let mut doc = document();
    doc["moduleDefinitions"] = json!([definition]);
    doc["modules"] = json!([{
        "id":"splitter","definitionId":"vik:splitter","hostBoardId":"host","hostFace":"front","facingFace":"back",
        "at":{"x":29,"y":20},"rotation":0,"gap":3,"attachment":"board","mountSupports":supports
    }]);
    let mut outline = host_outline();
    outline[0].points = rect_points(-60.0, -60.0, 60.0, 60.0);
    let resolved = resolve_case(&mut CoreEngine::new(), "case", &doc, outline);
    let assembly = &resolved["assembly"];
    let support_findings = assembly["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| {
            finding["id"]
                .as_str()
                .unwrap_or("")
                .contains("board-support")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        support_findings.len(),
        2,
        "each edge mount should disclose partial contact: {support_findings:?}"
    );
    assert!(
        support_findings
            .iter()
            .all(|finding| finding["severity"] == "warning"),
        "{support_findings:?}"
    );
    assert!(
        support_findings.iter().all(|finding| finding["message"]
            .as_str()
            .unwrap()
            .contains("overhangs the module PCB")),
        "{support_findings:?}"
    );
    let bodies = assembly["case"]["bodies"].as_array().unwrap();
    assert_eq!(
        bodies
            .iter()
            .filter(|body| body["body"]["id"]
                .as_str()
                .unwrap_or("")
                .starts_with("module-standoff/splitter/"))
            .count(),
        2
    );
    assert!(
        assembly["pcbReference"]["contours"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|contour| contour["hole"] == true)
            .count()
            >= 2,
        "host NPTH geometry is retained for both source mounts"
    );
    assert!(
        has_entry(&assembly["diagnostics"], |finding| {
            finding["id"] == "mechanical:module/splitter/gate/assembled-envelope"
        }),
        "source assembly qualification gates remain intact"
    );
}

#[test]
fn board_standoff_without_module_pcb_contact_is_blocked() {
    let mut doc = document();
    doc["moduleDefinitions"][0]["mounts"][0]["at"]["x"] = json!(20.0);
    doc["modules"][0]["at"] = json!({"x":-20.0,"y":5.0});
    let resolved = resolve_case(&mut CoreEngine::new(), "case", &doc, host_outline());
    let assembly = &resolved["assembly"];
    assert!(
        has_entry(&assembly["diagnostics"], |finding| {
            finding["id"] == "module/module-1/board-support/mh1"
                && finding["severity"] == "error"
                && finding["message"]
                    .as_str()
                    .unwrap()
                    .contains("no meaningful contact")
        }),
        "{}",
        assembly["diagnostics"]
    );
    assert!(standoff_body(assembly).is_none());
}
