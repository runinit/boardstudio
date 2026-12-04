//! Native attribution of the accepted resolver's finalize stage.
//!
//! Export the demo inputs once (debug is fine):
//!   BOARDSTUDIO_MECH_BENCH_DIR=<dir> cargo test -p boardstudio-web-workspaces \
//!     export_case_demo_mechanical_bench_inputs -- --ignored
//! then run:
//!   BOARDSTUDIO_MECH_BENCH_DIR=<dir> cargo test --release -p boardstudio-core-mechanical \
//!     --test finalize_stage_bench -- --ignored --nocapture
//! Each run also writes `<name>.assembly.json` so before/after outputs can be diffed.

use boardstudio_core_mechanical::mechanical::{
    ClosureProposalCache, MechanicalStageTimings, resolve_accepted_timed,
};
use boardstudio_model::model::{Contour, ProjectDoc};
use std::time::Instant;

const ITERATIONS: usize = 30;

type Stage = (&'static str, fn(&MechanicalStageTimings) -> f64);

/// `(min, median)` of the warm runs.
fn summary(mut values: Vec<f64>) -> (f64, f64) {
    values.sort_by(f64::total_cmp);
    (
        values[0],
        (values[ITERATIONS / 2 - 1] + values[ITERATIONS / 2]) / 2.0,
    )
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
