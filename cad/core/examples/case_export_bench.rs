//! Native release benchmark for the B-Rep export path: `build_case`, STEP
//! export and STL meshing (plus the direct preview mesher) over bundled
//! prepared case fixtures.
//!
//! cargo run --release --manifest-path cad/Cargo.toml -p boardstudio-cad \
//!     --example case_export_bench [-- <iterations> [<label filter>]]
//!
//! `cad/` cannot depend on `web/crates/workspaces`, so the demo boards are
//! represented by bundled Core `prepare_case` captures: the six-row split
//! mechanical matrix (tray / rigid / gasket, flipped and battery variants)
//! and the frozen C1/C2/C3 performance requests. Each row prints per-stage
//! medians and an output digest; identical digests before and after a change
//! prove bit-identical STEP, STL and preview bytes.
use boardstudio_cad::{build_case, export_step, export_stl, preview_layered_mesh};
use boardstudio_contracts::{ExportMeshOptions, PreparedCaseIR};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    hint::black_box,
    time::Instant,
};

const FIXTURES: [(&str, &str); 4] = [
    (
        "mechanical-matrix",
        include_str!("../tests/fixtures/layered/mechanical-matrix.prepared.json"),
    ),
    (
        "C1plate",
        include_str!("../../test/fixtures/performance/C1plate.json"),
    ),
    (
        "C2trayboss",
        include_str!("../../test/fixtures/performance/C2trayboss.json"),
    ),
    (
        "C3gasket",
        include_str!("../../test/fixtures/performance/C3gasket.json"),
    ),
];

fn bodies(value: serde_json::Value) -> Vec<PreparedCaseIR> {
    serde_json::from_value(value["bodies"].clone()).expect("prepared bodies")
}

/// One `(label, bodies)` row per prepared assembly.
fn rows() -> Vec<(String, Vec<PreparedCaseIR>)> {
    let mut rows = vec![];
    for (name, text) in FIXTURES {
        let value: serde_json::Value = serde_json::from_str(text).expect("fixture JSON");
        match value {
            serde_json::Value::Array(cases) => {
                for (index, case) in cases.into_iter().enumerate() {
                    let config = &case[0];
                    let label = format!(
                        "{name}[{index}] {}{}{}",
                        config["mount"].as_str().unwrap_or("?"),
                        if config["flipped"] == true {
                            "/flip"
                        } else {
                            ""
                        },
                        if config["internalGasket"] == true {
                            "/igasket"
                        } else {
                            ""
                        },
                    );
                    rows.push((label, bodies(case[1].clone())));
                }
            }
            value => rows.push((name.into(), bodies(value))),
        }
    }
    rows
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    let n = samples.len();
    if n % 2 == 1 {
        samples[n / 2]
    } else {
        (samples[n / 2 - 1] + samples[n / 2]) / 2.
    }
}

fn main() {
    let iterations: usize = std::env::args()
        .nth(1)
        .map(|arg| arg.parse().expect("iterations"))
        .unwrap_or(7);
    let filter = std::env::args().nth(2).unwrap_or_default();
    println!(
        "{:<42} {:>6} {:>10} {:>10} {:>10} {:>10} {:>10}  digest",
        "fixture", "bodies", "build ms", "step ms", "stl ms", "preview ms", "total ms"
    );
    let mut totals = [0.; 5];
    for (label, bodies) in rows()
        .into_iter()
        .filter(|(label, _)| label.contains(&filter))
    {
        let mut stages: [Vec<f64>; 4] = Default::default();
        let mut digest = None;
        // One untimed warm-up, then `iterations` timed samples.
        for iteration in 0..=iterations {
            let mut hasher = DefaultHasher::new();
            let mut elapsed = [0.; 4];
            for body in &bodies {
                let start = Instant::now();
                let model = build_case(body).unwrap_or_else(|e| panic!("{label}: build: {e}"));
                elapsed[0] += start.elapsed().as_secs_f64() * 1e3;
                let start = Instant::now();
                let step = export_step(&model).unwrap_or_else(|e| panic!("{label}: STEP: {e}"));
                elapsed[1] += start.elapsed().as_secs_f64() * 1e3;
                let start = Instant::now();
                let stl = export_stl(&model, ExportMeshOptions::default())
                    .unwrap_or_else(|e| panic!("{label}: STL: {e}"));
                elapsed[2] += start.elapsed().as_secs_f64() * 1e3;
                let start = Instant::now();
                let preview =
                    preview_layered_mesh(body).unwrap_or_else(|e| panic!("{label}: preview: {e}"));
                elapsed[3] += start.elapsed().as_secs_f64() * 1e3;
                step.hash(&mut hasher);
                stl.hash(&mut hasher);
                if let Some(mesh) = &preview {
                    for value in mesh.positions.iter().chain(&mesh.normals) {
                        value.to_bits().hash(&mut hasher);
                    }
                }
                black_box((model, preview));
            }
            let run = hasher.finish();
            assert!(
                *digest.get_or_insert(run) == run,
                "{label}: nondeterministic output"
            );
            if iteration > 0 {
                for (stage, ms) in stages.iter_mut().zip(elapsed) {
                    stage.push(ms);
                }
            }
        }
        let medians = stages.map(median);
        let total: f64 = medians.iter().sum();
        for (sum, ms) in totals.iter_mut().zip(medians.iter().chain([&total])) {
            *sum += ms;
        }
        println!(
            "{label:<42} {:>6} {:>10.2} {:>10.2} {:>10.2} {:>10.2} {:>10.2}  {:016x}",
            bodies.len(),
            medians[0],
            medians[1],
            medians[2],
            medians[3],
            total,
            digest.unwrap_or_default()
        );
    }
    println!(
        "{:<42} {:>6} {:>10.2} {:>10.2} {:>10.2} {:>10.2} {:>10.2}",
        "SUM", "", totals[0], totals[1], totals[2], totals[3], totals[4]
    );
}
