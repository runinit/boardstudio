//! Native attribution of the accepted resolver's finalize stage.
//!
//! Export the demo inputs once (debug is fine):
//!   BOARDSTUDIO_MECH_BENCH_DIR=<dir> cargo test -p boardstudio-web-workspaces \
//!     export_case_demo_mechanical_bench_inputs -- --ignored
//! then run:
//!   BOARDSTUDIO_MECH_BENCH_DIR=<dir> cargo test --release -p boardstudio-core-mechanical \
//!     --test finalize_stage_bench finalize_stage_bench -- --ignored --nocapture --exact
//! Each run also writes `<name>.assembly.json` so before/after outputs can be diffed.
//!
//! Run `finalize_stress_bench` by name for the self-contained 42/200/625-key
//! fixtures. Set BOARDSTUDIO_CASE_BENCH_DIR to export their prepared CAD inputs.

use boardstudio_core_kernel::{generators, geometry};
use boardstudio_core_mechanical::mechanical::{
    ClosureProposalCache, MechanicalStageTimings, MechanicalTarget, build_live_snapshot,
    effective_inputs, resolve_accepted_timed,
};
use boardstudio_model::model::{
    Board, BoardContours, ClosureMount, Contour, EnclosureArchitecture, MechanicalBottomStyle,
    MechanicalConfiguration, Operation, OutlineFeature, Part, Pose2, ProjectDoc, Side, Vec2,
};
use std::{hint::black_box, path::Path, time::Instant};

const ITERATIONS: usize = 30;

type Stage = (&'static str, fn(&MechanicalStageTimings) -> f64);

/// `(min, median)` of a non-empty sample.
fn summary(mut values: Vec<f64>) -> (f64, f64) {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    (values[0], (values[(n - 1) / 2] + values[n / 2]) / 2.0)
}

fn stress_document(name: &str, rows: u32, columns: u32, origins: &[f64]) -> ProjectDoc {
    const PITCH: f64 = 19.05;
    const MX: &str = "generator:ceoloide/switch_mx";
    const MCU: &str = "generator:ceoloide/mcu_nice_nano";
    let span_x = f64::from(columns - 1) * PITCH;
    let span_y = f64::from(rows - 1) * PITCH;
    let mut document = ProjectDoc::empty(name, name);
    let mut board = Board {
        id: "board".into(),
        name: name.into(),
        outline_ids: vec![],
        part_ids: vec![],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    };
    document.definitions = generators::catalogue()
        .unwrap()
        .into_iter()
        .filter(|definition| [MX, MCU].contains(&definition.id.as_str()))
        .collect();
    assert_eq!(document.definitions.len(), 2);

    for (section, &origin_x) in origins.iter().enumerate() {
        let id = format!("outline-{section}");
        board.outline_ids.push(id.clone());
        document.outline.push(OutlineFeature::Rect {
            id,
            // A controller strip at the right of each matrix section.
            center: Vec2 {
                x: origin_x + span_x / 2.0 + 14.0,
                y: span_y / 2.0,
            },
            size: Vec2 {
                x: span_x + 52.0,
                y: span_y + 24.0,
            },
            rotation: None,
            anchor_part_id: None,
            radius: 0.0,
            operation: Operation::Add,
        });
        let mut add_part = |id: String, definition_id: &str, at: Vec2| {
            board.part_ids.push(id.clone());
            document.parts.push(Part {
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
        };
        for row in 0..rows {
            for column in 0..columns {
                add_part(
                    format!("SW-{section}-{row}-{column}"),
                    MX,
                    Vec2 {
                        x: origin_x + f64::from(column) * PITCH,
                        y: f64::from(row) * PITCH,
                    },
                );
            }
        }
        add_part(
            format!("U-{section}"),
            MCU,
            Vec2 {
                x: origin_x + span_x + 24.0,
                y: 8.0,
            },
        );
    }
    document.boards.push(board);
    document.mechanical = Some(
        serde_json::from_value::<MechanicalConfiguration>(serde_json::json!({
            "boardId": "board", "method": "printed", "mount": "rigid",
            "plateThickness": 1.5, "plateFoamThickness": 0.5, "pcbThickness": 1.6,
            "bottomFoamThickness": 0.5, "batteryHeight": 4.0, "bottomThickness": 2.0,
            "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.2, "profiles": []
        }))
        .unwrap(),
    );
    document
}

fn closure_digest(mounts: &[ClosureMount]) -> u64 {
    // FNV-1a over ordered serialized mounts includes IDs and round-trippable
    // coordinates/dimensions and stays reproducible across Rust toolchains.
    serde_json::to_vec(mounts)
        .unwrap()
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

#[test]
#[ignore = "manual large-board mechanical finalize stress benchmark"]
fn finalize_stress_bench() {
    const N: usize = 3;
    let export_dir = std::env::var_os("BOARDSTUDIO_CASE_BENCH_DIR");
    if let Some(dir) = &export_dir {
        std::fs::create_dir_all(dir).expect("create prepared benchmark directory");
    }
    let stages: [Stage; 4] = [
        ("outline + closure placement", |t| {
            t.outline_and_placement_ms
        }),
        ("architecture compile", |t| t.compile_ms),
        ("gasket motion", |t| t.finalize_gasket_motion_ms),
        ("finalize (incl. gasket motion)", |t| t.finalize_ms),
    ];
    for (name, dump_name, rows, columns, origins) in [
        ("split-42", "stress-split-42", 3, 7, &[-170.0, 40.0][..]),
        ("stress-200", "stress-200", 10, 20, &[0.0][..]),
        ("stress-625", "stress-625", 25, 25, &[0.0][..]),
    ] {
        let mut document = stress_document(name, rows, columns, origins);
        let board_contours = [BoardContours {
            board_id: "board".into(),
            contours: geometry::resolve_board_outline_direct(&document, "board")
                .expect("resolve stress board outline")
                .board_contours,
        }];
        let contours = &board_contours[0].contours;
        assert_eq!(
            contours.iter().filter(|ring| !ring.hole).count(),
            origins.len()
        );
        let target = MechanicalTarget::Board {
            board_id: "board".into(),
        };
        for (mode, architecture) in [
            (
                "gasket",
                EnclosureArchitecture::floating_pcb_gasket_default(),
            ),
            (
                "rigid",
                EnclosureArchitecture::Rigid {
                    integrated_plate_frame: false,
                    bottom_style: MechanicalBottomStyle::Shell,
                    middle_frame: false,
                },
            ),
        ] {
            document.mechanical.as_mut().unwrap().architecture = architecture;
            let inputs = effective_inputs(&document, &board_contours, &target).unwrap();
            let origin = Instant::now();
            let now = || origin.elapsed().as_secs_f64() * 1000.0;
            // First resolve with an empty proposal cache, then model repeat
            // accepted resolves in the same project with the cache retained.
            let mut proposals = ClosureProposalCache::default();
            let mut runs = Vec::with_capacity(N + 1);
            let mut snapshots = Vec::with_capacity(N + 1);
            let mut baseline = None;
            let mut prepared_output = None;
            for _ in 0..=N {
                let start = Instant::now();
                let (assembly, prepared, timings) =
                    resolve_accepted_timed(&document, contours, None, &mut proposals, now);
                runs.push((start.elapsed().as_secs_f64() * 1000.0, timings));
                assert!(
                    !assembly.generation_blocked && !assembly.suggested_mounts.is_empty(),
                    "{name}/{mode}: {:?}",
                    assembly.diagnostics
                );
                let prepared = prepared.expect("prepared case assembly");
                assert!(
                    !prepared.bodies.is_empty(),
                    "{name}/{mode}: no prepared bodies"
                );
                let signature = (
                    assembly.suggested_mounts.len(),
                    closure_digest(&assembly.suggested_mounts),
                );
                assert_eq!(
                    *baseline.get_or_insert(signature),
                    signature,
                    "{name}/{mode}: closure proposals changed"
                );

                let start = Instant::now();
                let snapshot = black_box(build_live_snapshot(&document, &inputs, &assembly));
                snapshots.push(start.elapsed().as_secs_f64() * 1000.0);
                drop(snapshot);
                prepared_output.get_or_insert(prepared);
            }
            let (mounts, digest) = baseline.unwrap();
            println!(
                "{name}/{mode} (ms; cold, then warm min and median of {N}; {mounts} closure mounts, digest={digest:016x})"
            );
            let (cold_resolve, cold) = runs.remove(0);
            let (min, median) = summary(runs.iter().map(|(elapsed, _)| *elapsed).collect());
            println!(
                "{:<31} {cold_resolve:>9.3} {min:>9.3} {median:>9.3}",
                "resolve (wall time)"
            );
            for (label, stage) in stages {
                let (min, median) =
                    summary(runs.iter().map(|(_, timings)| stage(timings)).collect());
                println!("{label:<31} {:>9.3} {min:>9.3} {median:>9.3}", stage(&cold));
            }
            let cold_snapshot = snapshots.remove(0);
            let (min, median) = summary(snapshots);
            println!(
                "{:<31} {cold_snapshot:>9.3} {min:>9.3} {median:>9.3}",
                "live_snapshot"
            );

            if let Some(dir) = &export_dir {
                let suffix = if mode == "rigid" { "-rigid" } else { "" };
                let path = Path::new(dir).join(format!("{dump_name}{suffix}.assembly.json"));
                let dump = serde_json::json!({ "prepared": prepared_output.unwrap() });
                std::fs::write(&path, serde_json::to_vec(&dump).unwrap()).unwrap();
                println!("  prepared CAD input: {}", path.display());
            }
        }
    }
}

#[test]
#[ignore = "manual native finalize-stage benchmark"]
fn finalize_stage_bench() {
    let dir = std::env::var("BOARDSTUDIO_MECH_BENCH_DIR").expect("BOARDSTUDIO_MECH_BENCH_DIR");
    let stages: [Stage; 9] = [
        ("finalize (total)", |t| t.finalize_ms),
        ("  case preparation", |t| t.finalize_case_preparation_ms),
        ("  gasket motion", |t| t.finalize_gasket_motion_ms),
        ("  manufacturing checks", |t| {
            t.finalize_manufacturing_checks_ms
        }),
        ("  module findings", |t| t.finalize_module_findings_ms),
        ("  mechanical checks", |t| t.finalize_mechanical_checks_ms),
        ("  descriptors+requirements", |t| {
            t.finalize_descriptors_and_requirements_ms
        }),
        ("  plate", |t| t.finalize_plate_ms),
        ("resolve (all stages)", |t| {
            t.outline_and_placement_ms + t.compile_ms + t.joints_and_ports_ms + t.finalize_ms
        }),
    ];
    for name in ["split-42", "studio-60", "macro-12"] {
        let input: serde_json::Value =
            serde_json::from_slice(&std::fs::read(format!("{dir}/{name}.json")).expect("input"))
                .expect("json");
        let document: ProjectDoc = serde_json::from_value(input["document"].clone()).unwrap();
        let contours: Vec<Contour> = serde_json::from_value(input["contours"].clone()).unwrap();
        let origin = Instant::now();
        let now = || origin.elapsed().as_secs_f64() * 1000.0;
        let mut runs = Vec::new();
        let mut output = None;
        for _ in 0..=ITERATIONS {
            let mut proposals = ClosureProposalCache::default();
            let (assembly, prepared, timings) =
                resolve_accepted_timed(&document, &contours, None, &mut proposals, now);
            runs.push(timings);
            output.get_or_insert((assembly, prepared));
        }
        let cold = runs.remove(0);
        println!("{name} (ms; cold, then warm min and median of {ITERATIONS})");
        for (label, stage) in stages {
            let (min, median) = summary(runs.iter().map(stage).collect());
            println!("{label:<30} {:>9.3} {min:>9.3} {median:>9.3}", stage(&cold));
        }
        let (assembly, prepared) = output.unwrap();
        std::fs::write(
            format!("{dir}/{name}.assembly.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "assembly": assembly,
                "prepared": prepared,
            }))
            .unwrap(),
        )
        .unwrap();
    }
}
