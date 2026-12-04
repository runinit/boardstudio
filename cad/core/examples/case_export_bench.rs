//! Native release benchmark for preview and exact STEP/STL export.
//!
//! cargo run --release --manifest-path cad/Cargo.toml -p boardstudio-cad \
//!     --example case_export_bench --features bench-timing -- [iterations] [label filter]
//!
//! Includes bundled prepared fixtures. Set BOARDSTUDIO_CASE_BENCH_DIR to also
//! replay the *.assembly.json outputs of the mechanical finalize-stage benchmark.
//! Segment counts describe explicit input rings (implicit round features have no
//! authored segments). Each digest covers the body's STEP, STL and preview buffers.
#[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
use boardstudio_cad::bench_timing::{self, Snapshot, Stage};
use boardstudio_cad::{
    build_case, export_step, export_stl_with_report, mesh_profile_with_retries,
    preview_layered_mesh,
};
use boardstudio_contracts::{
    BodyOp, CaseFeature, ExportMeshOptions, PreparedCaseAssemblyIR, PreparedCaseIR, RingSegment,
};
use std::{
    ffi::OsStr,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    hint::black_box,
    path::Path,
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
fn bundled_rows() -> Vec<(String, Vec<PreparedCaseIR>)> {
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

#[derive(serde::Deserialize)]
struct AssemblyDump {
    prepared: PreparedCaseAssemblyIR,
}

fn demo_rows(dir: &Path) -> Vec<(String, Vec<PreparedCaseIR>)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .map(|entry| entry.expect("directory entry").path())
        .filter(|path| path.extension() == Some(OsStr::new("json")))
        .collect();
    files.sort();
    let rows: Vec<_> = files
        .iter()
        .filter_map(|path| Some((path, path.file_stem()?.to_str()?.strip_suffix(".assembly")?)))
        .map(|(path, label)| {
            let json = fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            let dump: AssemblyDump = serde_json::from_slice(&json)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            assert!(
                !dump.prepared.bodies.is_empty(),
                "{}: no prepared bodies",
                path.display()
            );
            (label.to_owned(), dump.prepared.bodies)
        })
        .collect();
    assert!(
        !rows.is_empty(),
        "{}: no *.assembly.json dumps",
        dir.display()
    );
    rows
}

fn segments(input: &PreparedCaseIR) -> (usize, usize) {
    if input.body.ops.is_empty() {
        let region_lines = input.regions.iter().map(|region| {
            std::iter::once(&region.outer)
                .chain(&region.holes)
                .chain(&region.cavities)
                .chain(
                    region
                        .gaskets
                        .iter()
                        .flat_map(|gasket| std::iter::once(&gasket.outer).chain(&gasket.holes)),
                )
                .map(Vec::len)
                .sum::<usize>()
        });
        let openings = input
            .body
            .openings
            .iter()
            .flatten()
            .map(|opening| opening.points.len());
        let supports = input
            .body
            .features
            .iter()
            .flatten()
            .filter_map(|feature| match feature {
                CaseFeature::SupportPrism { points, .. } => Some(points.len()),
                _ => None,
            });
        return (region_lines.chain(openings).chain(supports).sum(), 0);
    }

    let mut lines = 0;
    let mut arcs = 0;
    for op in &input.body.ops {
        let (outer, holes) = match op {
            BodyOp::Extrude { outer, holes, .. } => (outer, holes.as_slice()),
            BodyOp::UnionPrism { ring, .. }
            | BodyOp::SubtractPrism { ring, .. }
            | BodyOp::StepRabbet { ring, .. } => (ring, &[][..]),
            _ => continue,
        };
        for segment in std::iter::once(outer)
            .chain(holes)
            .flat_map(|ring| &ring.segments)
        {
            match segment {
                RingSegment::Line { .. } => lines += 1,
                RingSegment::Arc { .. } => arcs += 1,
            }
        }
    }
    (lines, arcs)
}

const PHASES: [&str; 4] = ["preview", "build", "STEP", "STL"];

struct Timing {
    ms: f64,
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    detail: Snapshot,
}

fn time<T>(run: impl FnOnce() -> T) -> (T, Timing) {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    bench_timing::take();
    let start = Instant::now();
    let result = run();
    let ms = start.elapsed().as_secs_f64() * 1e3;
    let timing = Timing {
        ms,
        #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
        detail: bench_timing::take(),
    };
    (result, timing)
}

#[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
fn median_count(samples: impl Iterator<Item = usize>) -> usize {
    let mut samples: Vec<_> = samples.collect();
    samples.sort_unstable();
    samples[samples.len() / 2]
}

#[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
fn print_breakdown(runs: &[[Timing; 4]]) {
    for (index, phase) in PHASES.into_iter().enumerate() {
        print!("  {phase} details (inclusive median ms/calls):");
        let applied = median_count(runs.iter().map(|run| {
            [Stage::Union, Stage::Subtract, Stage::Difference]
                .into_iter()
                .map(|stage| run[index].detail.get(stage).calls)
                .sum()
        }));
        if applied > 0 {
            print!(" ApplyFeature={applied}");
        }
        for stage in Stage::ALL {
            let calls = median_count(runs.iter().map(|run| run[index].detail.get(stage).calls));
            if calls == 0 {
                continue;
            }
            if matches!(stage, Stage::PrefixHit | Stage::PrefixFeaturesReused) {
                print!(" {stage:?}={calls}");
            } else {
                let ms = median(
                    runs.iter()
                        .map(|run| run[index].detail.get(stage).elapsed.as_secs_f64() * 1e3)
                        .collect(),
                );
                print!(" {stage:?}={ms:.3}/{calls}");
            }
        }
        println!();
    }
}

fn bench_body(label: &str, body: &PreparedCaseIR, iterations: usize) {
    let id = &body.body.id;
    let mut runs = Vec::with_capacity(iterations);
    let mut expected_digest = None;
    // One warm-up, then timed samples. Digest and inspect the warm-up too.
    for iteration in 0..=iterations {
        let (preview, preview_time) = time(|| {
            if let Some(mesh) = preview_layered_mesh(body)? {
                Ok((mesh, "direct"))
            } else {
                let model = build_case(body)?;
                let (mesh, _) = mesh_profile_with_retries(&model)?;
                Ok::<_, String>((mesh, "fallback"))
            }
        });
        let (preview, preview_path) =
            preview.unwrap_or_else(|error| panic!("{label}/{id}: preview: {error}"));
        let (model, build_time) = time(|| build_case(body));
        let model = model.unwrap_or_else(|error| panic!("{label}/{id}: build: {error}"));
        let (step, step_time) = time(|| export_step(&model));
        let step = step.unwrap_or_else(|error| panic!("{label}/{id}: STEP: {error}"));
        let (stl, stl_time) = time(|| export_stl_with_report(&model, ExportMeshOptions::default()));
        let (stl, report) = stl.unwrap_or_else(|error| panic!("{label}/{id}: STL: {error}"));

        let mut hasher = DefaultHasher::new();
        step.hash(&mut hasher);
        stl.hash(&mut hasher);
        for value in preview.positions.iter().chain(&preview.normals) {
            value.to_bits().hash(&mut hasher);
        }
        let digest = hasher.finish();
        assert_eq!(
            *expected_digest.get_or_insert(digest),
            digest,
            "{label}/{id}: nondeterministic output"
        );
        if iteration == 0 {
            let (lines, arcs) = segments(body);
            let ops = body.body.ops.len();
            let input = if ops == 0 { "legacy" } else { "ops" };
            let step_text = std::str::from_utf8(&step).expect("STEP text");
            // The generated writer emits exactly one support entity per face.
            let planes = step_text.matches(" = PLANE(").count();
            let cylinders = step_text.matches(" = CYLINDRICAL_SURFACE(").count();
            let cones = step_text.matches(" = CONICAL_SURFACE(").count();
            assert_eq!(
                step_text.matches(" = ADVANCED_FACE(").count(),
                planes + cylinders + cones
            );
            println!(
                "{label} / {} [{id}]: {input}, ops={ops}, input-lines={lines}, input-arcs={arcs}, STEP faces (plane/cylinder/cone)={planes}/{cylinders}/{cones}, STEP bytes={}, STL triangles={}, preview={preview_path}, digest={digest:016x}",
                body.body.name,
                step.len(),
                report.triangles
            );
        } else {
            runs.push([preview_time, build_time, step_time, stl_time]);
        }
        black_box((model, preview));
    }

    print!("  median ms:");
    for (index, phase) in PHASES.into_iter().enumerate() {
        let ms = median(runs.iter().map(|run| run[index].ms).collect());
        print!(" {phase}={ms:.3}");
    }
    let export_ms = median(
        runs.iter()
            .map(|[_, build, step, stl]| build.ms + step.ms + stl.ms)
            .collect(),
    );
    println!(" export={export_ms:.3}");
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    print_breakdown(&runs);
}

fn main() {
    let iterations: usize = std::env::args()
        .nth(1)
        .map(|arg| arg.parse().expect("iterations"))
        .unwrap_or(7);
    assert!(iterations > 0, "iterations must be positive");
    let filter = std::env::args().nth(2).unwrap_or_default();
    let mut rows = bundled_rows();
    if let Some(dir) = std::env::var_os("BOARDSTUDIO_CASE_BENCH_DIR") {
        rows.extend(demo_rows(Path::new(&dir)));
    }
    println!("One warm-up and {iterations} measured runs per body.");
    let mut matched = false;
    for (label, bodies) in rows
        .into_iter()
        .filter(|(label, _)| label.contains(&filter))
    {
        matched = true;
        for body in &bodies {
            bench_body(&label, body, iterations);
        }
    }
    assert!(matched, "no fixture matches {filter:?}");
}
