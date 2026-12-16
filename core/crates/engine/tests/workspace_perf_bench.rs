//! Run with cargo test --release -p boardstudio-core-engine --test workspace_perf_bench
//! workspace_perf_bench -- --ignored --nocapture --exact. The legacy Split 42
//! fixture has a controller, OLED and battery connector on each half.
//! Replace the test name with `stress_workspace_perf_bench` for the stress rows.

use boardstudio_core_engine::model::*;
use boardstudio_core_engine::{
    CommittedScene, CoreEngine, artifact, electrical, generators, mechanical,
};
use std::{hint::black_box, time::Instant};

const ITERATIONS: usize = 10;
const BOARD: &str = "board";
const MX: &str = "generator:ceoloide/switch_mx";
const CHOC: &str = "generator:ceoloide/switch_choc_v1_v2";
const MCU: &str = "generator:ceoloide/mcu_nice_nano";
const OLED: &str = "generator:ceoloide/display_ssd1306";
const BATTERY: &str = "generator:ceoloide/battery_connector_jst_ph_2";

fn bench<T, const N: usize>(label: &str, mut sample: impl FnMut() -> T) {
    black_box(sample());
    let mut ms = [0.0; N];
    for elapsed in &mut ms {
        let start = Instant::now();
        let result = black_box(sample());
        *elapsed = start.elapsed().as_secs_f64() * 1000.0;
        drop(result);
    }
    ms.sort_by(f64::total_cmp);
    let median = (ms[(N - 1) / 2] + ms[N / 2]) / 2.0;
    let p95 = ms[(95 * N).div_ceil(100) - 1];
    println!("{label:<31} {median:>10.3} {p95:>10.3}");
}

fn document(name: &str, top_mount: bool) -> ProjectDoc {
    let mut doc = ProjectDoc::empty("workspace-perf", name);
    doc.boards.push(Board {
        id: BOARD.into(),
        name: name.into(),
        outline_ids: vec![],
        part_ids: vec![],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    let definitions = generators::catalogue().unwrap();
    let required: &[_] = if top_mount {
        &[CHOC]
    } else {
        &[MX, MCU, OLED, BATTERY]
    };
    for id in required {
        doc.definitions.push(
            definitions
                .iter()
                .find(|def| def.id == *id)
                .unwrap()
                .clone(),
        );
    }
    let mut config: MechanicalConfiguration = serde_json::from_value(serde_json::json!({
        "boardId": BOARD, "method": "printed",
        "architecture": {"kind": "rigid"},
        "plateThickness": if top_mount { 1.3 } else { 1.5 }, "plateFoamThickness": 0.5, "pcbThickness": 1.6,
        "bottomFoamThickness": 0.5,
        "bottomThickness": 2.0, "plateToPcb": if top_mount { 2.2 } else { 3.5 },
        "wallThickness": 2.0, "clearance": 0.2, "profiles": []
    })).unwrap();
    config.architecture = if top_mount {
        EnclosureArchitecture::TopMount {
            two_piece: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 2.0,
                bezel_overhang: 0.0,
                parting_seam_z: Some(3.0),
                lip: None,
                blocker: None,
                overlap: None,
            },
        }
    } else {
        EnclosureArchitecture::floating_pcb_gasket_default()
    };
    doc.mechanical = Some(config);
    doc.keycaps = Some(KeycapConfiguration::default());
    doc
}

fn add_half_outline(doc: &mut ProjectDoc, id: &str, center: Vec2, size: Vec2) {
    doc.outline.push(OutlineFeature::Rect {
        id: id.into(),
        center,
        size,
        rotation: None,
        anchor_part_id: None,
        radius: 0.0,
        operation: Operation::Add,
    });
    doc.boards[0].outline_ids.push(id.into());
}

fn add_part(doc: &mut ProjectDoc, definition_id: &str, id: String, at: Vec2) {
    doc.boards[0].part_ids.push(id.clone());
    doc.parts.push(Part {
        reference: id.clone(),
        id,
        definition_id: definition_id.into(),
        pose: Pose2 { at, rotation: 0.0 },
        side: Side::Front,
        keycap: None,
        outline: None,
        anchor: None,
        locked: None,
        properties: None,
        generator_parameters: None,
    });
}

fn materialize(
    doc: ProjectDoc,
    matrices: &[(&str, u32, u32, Vec2)],
    top_mount: bool,
) -> CommittedScene {
    let mut engine = CoreEngine::new();
    let mut opened = engine.open(doc).unwrap();
    for &(id, rows, columns, origin) in matrices {
        let matrix = Matrix {
            id: id.into(),
            name: None,
            rows,
            columns,
            origin,
            pitch: if top_mount {
                Vec2 { x: 18., y: 17. }
            } else {
                Vec2 {
                    x: MX_PITCH,
                    y: MX_PITCH,
                }
            },
            definition_id: if top_mount { CHOC } else { MX }.into(),
            board_id: Some(BOARD.into()),
            part_ids: vec![],
            mirror: None,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            column_layout: vec![],
            row_layout: vec![],
            anchor: None,
            cells: vec![],
        };
        opened = engine
            .commit_edit(EditCommand {
                base_revision: opened.document.revision,
                transaction_id: format!("bench-{id}"),
                phase: EditPhase::Commit,
                target_ids: vec![],
                operation: EditOperation::SetMatrix {
                    matrix,
                    definitions: None,
                },
            })
            .unwrap();
    }
    opened
}

fn split_42() -> CommittedScene {
    let mut doc = document("Split 42", false);
    for (name, x) in [("left", -170.0), ("right", 40.0)] {
        add_half_outline(
            &mut doc,
            name,
            Vec2 { x: x + 60., y: 19. },
            Vec2 { x: 144., y: 61. },
        );
        for (definition, prefix, y) in [(MCU, "U", 12.), (OLED, "OLED", 39.), (BATTERY, "J", -2.)] {
            add_part(
                &mut doc,
                definition,
                format!("{prefix}-{name}"),
                Vec2 { x: x + 118., y },
            );
        }
    }
    with_cherry_keycaps(materialize(
        doc,
        &[
            ("left", 3, 7, Vec2 { x: -170., y: 0. }),
            ("right", 3, 7, Vec2 { x: 40., y: 0. }),
        ],
        false,
    ))
}

fn with_cherry_keycaps(mut fixture: CommittedScene) -> CommittedScene {
    let keycaps = fixture.document.keycaps.as_mut().unwrap();
    for matrix in &fixture.document.matrices {
        keycaps.matrices.insert(
            matrix.id.clone(),
            KeycapMatrixSettings {
                profile: Some(KeycapProfile::Cherry),
                ..Default::default()
            },
        );
    }
    fixture
}

fn top_mount() -> CommittedScene {
    let mut doc = document("Top Mount 2×2 Choc", true);
    add_half_outline(
        &mut doc,
        "choc-outline",
        Vec2 { x: 9., y: 8.5 },
        Vec2 {
            x: 36.246,
            y: 33.912,
        },
    );
    materialize(doc, &[("choc", 2, 2, Vec2::default())], true)
}

const MX_PITCH: f64 = 19.05;

fn grid(name: &str, rows: u32, columns: u32, sections: &[(&str, f64)]) -> CommittedScene {
    let mut doc = document(name, false);
    doc.definitions
        .retain(|definition| [MX, MCU].contains(&definition.id.as_str()));
    let span_x = f64::from(columns - 1) * MX_PITCH;
    let span_y = f64::from(rows - 1) * MX_PITCH;
    let mut matrices = Vec::new();
    for &(id, x) in sections {
        // Reserve a strip beside the matrix for the controller and its USB port.
        add_half_outline(
            &mut doc,
            &format!("{id}-outline"),
            Vec2 {
                x: x + span_x / 2.0 + 14.0,
                y: span_y / 2.0,
            },
            Vec2 {
                x: span_x + 52.0,
                y: span_y + 24.0,
            },
        );
        add_part(
            &mut doc,
            MCU,
            format!("U-{id}"),
            Vec2 {
                x: x + span_x + 24.0,
                y: 8.0,
            },
        );
        matrices.push((id, rows, columns, Vec2 { x, y: 0.0 }));
    }
    with_cherry_keycaps(materialize(doc, &matrices, false))
}

fn grid_200() -> CommittedScene {
    grid("Stress 200", 10, 20, &[("grid", 0.0)])
}

fn grid_625() -> CommittedScene {
    grid("Stress 625", 25, 25, &[("grid", 0.0)])
}

fn pcb_request(fixture: &CommittedScene) -> PrepareExportRequest {
    // PCB preview needs the model path mapping even though it does not load STEP bytes.
    let model_paths = fixture
        .document
        .definitions
        .iter()
        .flat_map(|definition| generators::model_asset_ids(definition, None).unwrap())
        .map(|id| {
            let relative = id.strip_prefix("bundled-model:").unwrap();
            let path = format!("models/boardstudio/{relative}");
            (id, path)
        })
        .collect();
    PrepareExportRequest {
        snapshot_token: "workspace-perf".into(),
        expected_revision: fixture.document.revision,
        document: fixture.document.clone(),
        target: ExportTarget::Board {
            board_id: BOARD.into(),
        },
        contours: fixture.scene.board_contours[0].contours.clone(),
        model_paths,
    }
}

fn wiring_request(fixture: &CommittedScene, controller: &str) -> electrical::ElectricalPlanRequest {
    electrical::ElectricalPlanRequest {
        document: fixture.document.clone(),
        instance_id: None,
        mode: Default::default(),
        locks: Default::default(),
        controller_profile: None,
        board_id: Some(BOARD.into()),
        controller_part_id: Some(controller.into()),
    }
}

#[test]
#[ignore = "manual workspace performance benchmark"]
fn workspace_perf_bench() {
    let split = split_42();
    let contours = &split.scene.board_contours[0].contours;
    assert_eq!(contours.iter().filter(|ring| !ring.hole).count(), 2);
    let keycaps = || CoreEngine::resolve_keycaps(&split.document, BOARD, None);
    let fit = keycaps();
    assert_eq!(fit.specs.len(), 42, "{:?}", fit.findings);

    let request = pcb_request(&split);
    let wiring = wiring_request(&split, "U-left");
    assert!(
        !CoreEngine::resolve_electrical(wiring.clone())
            .assignments
            .is_empty()
    );

    let choc = top_mount();
    let choc_contours = &choc.scene.board_contours[0].contours;
    let choc_prepare = || {
        let assembly = CoreEngine::resolve_mechanical(&choc.document, choc_contours);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        CoreEngine::prepare_case(&assembly.case).unwrap()
    };
    assert!(
        choc_prepare()
            .bodies
            .iter()
            .any(|body| body.body.id == "top-case")
    );

    println!("Native workspace benchmark (ms, N={ITERATIONS})");
    println!("{:<31} {:>10} {:>10}", "operation", "median", "p95");
    bench::<_, ITERATIONS>("Split 42 open", || {
        let prepared =
            CoreEngine::prepare_open(std::borrow::Cow::Borrowed(&split.document)).unwrap();
        CoreEngine::new().open_prepared(prepared).unwrap()
    });
    bench::<_, ITERATIONS>("Split 42 preview_pcb", || {
        artifact::preview_pcb(request.clone()).unwrap()
    });
    bench::<_, ITERATIONS>("Split 42 resolve_mechanical", || {
        CoreEngine::resolve_mechanical(&split.document, contours)
    });
    bench::<_, ITERATIONS>("Split 42 resolve_keycaps", keycaps);
    bench::<_, ITERATIONS>("Split 42 resolve_electrical", || {
        CoreEngine::resolve_electrical(wiring.clone())
    });
    bench::<_, ITERATIONS>("2×2 Choc resolve + prepare", choc_prepare);
}

#[test]
#[ignore = "manual large-board stress benchmark"]
fn stress_workspace_perf_bench() {
    const N: usize = 3;
    println!("Native workspace stress benchmark (ms, N={N})");
    println!("{:<31} {:>10} {:>10}", "operation", "median", "p95");
    for (fixture, keys, controller) in [
        // Use the stress grid's controller clearance on both 21-key halves.
        (
            grid("Split 42", 3, 7, &[("left", -170.0), ("right", 40.0)]),
            42,
            "U-left",
        ),
        (grid_200(), 200, "U-grid"),
        (grid_625(), 625, "U-grid"),
    ] {
        let name = &fixture.document.name;
        let contours = &fixture.scene.board_contours[0].contours;
        let target = mechanical::MechanicalTarget::Board {
            board_id: BOARD.into(),
        };
        println!("{name} ({keys} keys)");
        let mut document = fixture.document.clone();
        for architecture in ["gasket", "rigid"] {
            let config = document.mechanical.as_mut().unwrap();
            if architecture == "rigid" {
                config.architecture = EnclosureArchitecture::Rigid {
                    integrated_plate_frame: false,
                    bottom_style: MechanicalBottomStyle::default(),
                    middle_frame: false,
                };
            }
            let resolve = || CoreEngine::resolve_mechanical(&document, contours);
            let assembly = resolve();
            assert!(
                !assembly.generation_blocked && !assembly.suggested_mounts.is_empty(),
                "{name} {architecture}: {:?}",
                assembly.diagnostics
            );
            let inputs =
                mechanical::effective_inputs(&document, &fixture.scene.board_contours, &target)
                    .unwrap();
            bench::<_, N>(&format!("  resolve_mechanical {architecture}"), resolve);
            bench::<_, N>(&format!("  build_live_snapshot {architecture}"), || {
                mechanical::build_live_snapshot(&document, &inputs, &assembly)
            });
        }
        bench::<_, N>("  open", || {
            let prepared =
                CoreEngine::prepare_open(std::borrow::Cow::Borrowed(&fixture.document)).unwrap();
            CoreEngine::new().open_prepared(prepared).unwrap()
        });
        let request = pcb_request(&fixture);
        bench::<_, N>("  preview_pcb", || {
            artifact::preview_pcb(request.clone()).unwrap()
        });
        let keycaps = || CoreEngine::resolve_keycaps(&fixture.document, BOARD, None);
        let fit = keycaps();
        assert_eq!(fit.specs.len(), keys, "{:?}", fit.findings);
        bench::<_, N>("  resolve_keycaps", keycaps);
        let wiring = wiring_request(&fixture, controller);
        let plan = || CoreEngine::resolve_electrical(wiring.clone());
        assert!(
            !plan().assignments.is_empty(),
            "{name}: no electrical assignments"
        );
        bench::<_, N>("  resolve_electrical", plan);
    }
}
