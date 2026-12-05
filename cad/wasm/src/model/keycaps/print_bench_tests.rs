//! Native release benchmark for printable keycap generation (`keycaps::build` in printable mode).
//!
//! Run with:
//! `cargo test --manifest-path cad/Cargo.toml -p boardstudio-cad-wasm --release keycap_print_bench -- --ignored --nocapture`
//! Use `stress_625_mixed_legends_print_bench` as the filter for the 625-cap row.
use super::{
    NativeKeycapBody, build_keycaps_native, clear_keycap_caches_native, keycap_geometry_key_native,
};
use boardstudio_contracts::{KeycapMount, KeycapProfile, KeycapSpec, Pose2, Side, Vec2};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    hint::black_box,
    time::Instant,
};

fn dcs_spec(index: usize, row: u8, units: f64, x_mm: f64, y_mm: f64, legend: &str) -> KeycapSpec {
    let width = units * 19.05 - 0.85;
    let depth = 18.2;
    let height = 8.5 + f64::from(row.abs_diff(3)) * 0.6;
    let tilt = (f64::from(row) - 3.0) * 3.5;
    KeycapSpec {
        id: format!("cap-{index}"),
        reference: format!("SW{}", index + 1),
        profile: KeycapProfile::Dcs,
        mount: KeycapMount::Mx,
        row,
        size: Vec2 { x: width, y: depth },
        top_size: Vec2 {
            x: width - 5.0,
            y: depth - 5.0,
        },
        height,
        tilt,
        dish_depth: 0.6,
        spherical: false,
        wall_thickness: 1.2,
        pose: Pose2 {
            at: Vec2 { x: x_mm, y: y_mm },
            rotation: 0.0,
        },
        side: Side::Front,
        z: 10.0,
        travel: 4.0,
        legend: legend.into(),
        color: "#e8e4dc".into(),
        legend_color: "#202630".into(),
    }
}

fn k1_homogeneous_25() -> Vec<KeycapSpec> {
    let mut specs = Vec::with_capacity(25);
    for row_idx in 0..5 {
        for col_idx in 0..5 {
            let index = row_idx * 5 + col_idx;
            specs.push(dcs_spec(
                index,
                3,
                1.0,
                col_idx as f64 * 19.05,
                -(row_idx as f64) * 19.05,
                "A",
            ));
        }
    }
    specs
}

fn studio60_mixed_legends() -> Vec<KeycapSpec> {
    let rows: [(u8, &[(&str, f64)]); 5] = [
        (
            1,
            &[
                ("Esc", 1.0),
                ("1", 1.0),
                ("2", 1.0),
                ("3", 1.0),
                ("4", 1.0),
                ("5", 1.0),
                ("6", 1.0),
                ("7", 1.0),
                ("8", 1.0),
                ("9", 1.0),
                ("0", 1.0),
                ("-", 1.0),
                ("=", 1.0),
                ("Bksp", 2.0),
            ],
        ),
        (
            2,
            &[
                ("Tab", 1.5),
                ("Q", 1.0),
                ("W", 1.0),
                ("E", 1.0),
                ("R", 1.0),
                ("T", 1.0),
                ("Y", 1.0),
                ("U", 1.0),
                ("I", 1.0),
                ("O", 1.0),
                ("P", 1.0),
                ("[", 1.0),
                ("]", 1.0),
                ("\\", 1.5),
            ],
        ),
        (
            3,
            &[
                ("Caps", 1.75),
                ("A", 1.0),
                ("S", 1.0),
                ("D", 1.0),
                ("F", 1.0),
                ("G", 1.0),
                ("H", 1.0),
                ("J", 1.0),
                ("K", 1.0),
                ("L", 1.0),
                (";", 1.0),
                ("'", 1.0),
                ("Enter", 2.25),
            ],
        ),
        (
            4,
            &[
                ("LShift", 2.25),
                ("Z", 1.0),
                ("X", 1.0),
                ("C", 1.0),
                ("V", 1.0),
                ("B", 1.0),
                ("N", 1.0),
                ("M", 1.0),
                (",", 1.0),
                (".", 1.0),
                ("/", 1.0),
                ("RShift", 2.75),
            ],
        ),
        (
            5,
            &[
                ("LCtrl", 1.25),
                ("LWin", 1.25),
                ("LAlt", 1.25),
                ("", 6.25),
                ("RAlt", 1.5),
                ("Fn", 1.5),
                ("RCtrl", 2.0),
            ],
        ),
    ];

    let mut specs = Vec::with_capacity(60);
    for (row_idx, (row, keys)) in rows.into_iter().enumerate() {
        let mut cursor_u = 0.0;
        let y_mm = -(row_idx as f64) * 19.05;
        for (legend, units) in keys {
            let x_mm = (cursor_u + units * 0.5) * 19.05;
            let index = specs.len();
            specs.push(dcs_spec(index, row, *units, x_mm, y_mm, legend));
            cursor_u += units;
        }
    }
    assert_eq!(specs.len(), 60);
    specs
}

fn stress_625_mixed_legends() -> Vec<KeycapSpec> {
    let mut specs = Vec::with_capacity(625);
    for row_idx in 0..25 {
        let row = 1 + row_idx as u8 % 4;
        let row_letter = char::from(b'A' + row_idx as u8);
        for column in 0..25 {
            let units = match (row, column) {
                (4, 12) => 6.25,
                (1 | 3, 24) => 2.0,
                _ => 1.0,
            };
            // Compact distinct legends keep every cap on the printable legend path.
            let legend = format!("{row_letter}{:02}", column + 1);
            // Printable bodies use cap-local coordinates. Large board-space
            // translations can flip fine legend triangles at f32 precision.
            let mut spec = dcs_spec(specs.len(), row, units, 0.0, 0.0, &legend);
            spec.z = 0.0;
            specs.push(spec);
        }
    }
    specs
}

fn digest_bodies(bodies: &[NativeKeycapBody]) -> (usize, u64) {
    let mut hasher = DefaultHasher::new();
    let mut tris = 0usize;
    bodies.len().hash(&mut hasher);
    for body in bodies {
        body.id.hash(&mut hasher);
        body.name.hash(&mut hasher);
        assert_eq!(body.positions.len(), body.normals.len());
        assert_eq!(body.positions.len() % 9, 0);
        tris += body.positions.len() / 9;
        for value in body.positions.iter().chain(&body.normals) {
            value.to_bits().hash(&mut hasher);
        }
    }
    (tris, hasher.finish())
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    let n = samples.len();
    if n % 2 == 1 {
        samples[n / 2]
    } else {
        (samples[n / 2 - 1] + samples[n / 2]) / 2.0
    }
}

fn bench_fixture(label: &str, specs: &[KeycapSpec], iterations: usize) -> (usize, u64) {
    let mut cold_ms = Vec::with_capacity(iterations);
    let mut expected: Option<(usize, u64)> = None;

    for _ in 0..iterations {
        clear_keycap_caches_native();
        let start = Instant::now();
        let bodies = build_keycaps_native(specs.to_vec(), true)
            .unwrap_or_else(|err| panic!("{label} cold failed: {err}"));
        cold_ms.push(start.elapsed().as_secs_f64() * 1e3);
        assert_eq!(bodies.len(), specs.len(), "{label}: one body per cap");
        let sig = digest_bodies(&bodies);
        if let Some(prev) = expected {
            assert_eq!(prev, sig, "{label}: nondeterministic cold digest");
        } else {
            expected = Some(sig);
        }
        black_box(bodies);
    }

    // One untimed warm-up, then `iterations` warm runs.
    let warmup = build_keycaps_native(specs.to_vec(), true)
        .unwrap_or_else(|err| panic!("{label} warmup failed: {err}"));
    assert_eq!(
        expected,
        Some(digest_bodies(&warmup)),
        "{label}: warm digest mismatch"
    );
    black_box(warmup);

    let mut warm_ms = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        let bodies = build_keycaps_native(specs.to_vec(), true)
            .unwrap_or_else(|err| panic!("{label} warm failed: {err}"));
        warm_ms.push(start.elapsed().as_secs_f64() * 1e3);
        let sig = digest_bodies(&bodies);
        assert_eq!(expected, Some(sig), "{label}: warm digest mismatch");
        black_box(bodies);
    }

    let (tris, digest) = expected.expect("at least one iteration");
    println!(
        "{label:<26} {:>4} {:>10.2} {:>10.2} {:>9}  {digest:016x}",
        specs.len(),
        median(cold_ms),
        median(warm_ms),
        tris,
    );
    (tris, digest)
}

fn partition_workers(specs: &[KeycapSpec], worker_count: usize) -> Vec<Vec<usize>> {
    let mut groups = BTreeMap::<_, (Vec<usize>, usize)>::new();
    for (index, spec) in specs.iter().enumerate() {
        let (indices, weight) = groups.entry(keycap_geometry_key_native(spec)).or_default();
        indices.push(index);
        // Count one unit per cap plus one per legend character as a cost estimate.
        *weight += 1 + spec.legend.chars().count();
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by_key(|(_, weight)| Reverse(*weight));

    let mut workers = vec![(Vec::new(), 0); worker_count];
    for (indices, weight) in groups {
        let (worker, load) = workers
            .iter_mut()
            .min_by_key(|(_, load)| *load)
            .expect("at least one worker");
        worker.extend(indices);
        *load += weight;
    }
    workers
        .into_iter()
        .map(|(mut indices, _)| {
            // Keep the fixture order within each request, including the N=1 baseline.
            indices.sort_unstable();
            indices
        })
        .collect()
}

fn bench_worker_partitions(specs: &[KeycapSpec], iterations: usize, expected: (usize, u64)) {
    const MIN_REDUCTION: f64 = 0.35;
    println!("studio60-mixed-legends cold worker simulation (medians, sequential execution)");
    let mut baseline_ms = 0.0;
    for worker_count in 1..=3 {
        let workers = partition_workers(specs, worker_count);
        let mut worker_samples: Vec<_> = (0..worker_count)
            .map(|_| Vec::with_capacity(iterations))
            .collect();
        let mut slowest_samples = Vec::with_capacity(iterations);
        let mut total_samples = Vec::with_capacity(iterations);

        for _ in 0..iterations {
            let mut indexed_bodies = Vec::with_capacity(specs.len());
            let mut slowest_ms: f64 = 0.0;
            let mut total_ms = 0.0;
            for (worker_index, indices) in workers.iter().enumerate() {
                clear_keycap_caches_native();
                let start = Instant::now();
                let partition = indices.iter().map(|&index| specs[index].clone()).collect();
                let bodies = build_keycaps_native(partition, true).unwrap_or_else(|error| {
                    panic!(
                        "N={worker_count} worker {} failed: {error}",
                        worker_index + 1
                    )
                });
                let elapsed_ms = start.elapsed().as_secs_f64() * 1e3;
                worker_samples[worker_index].push(elapsed_ms);
                slowest_ms = slowest_ms.max(elapsed_ms);
                total_ms += elapsed_ms;

                assert_eq!(bodies.len(), indices.len(), "one body per cap");
                indexed_bodies.extend(indices.iter().copied().zip(bodies));
            }
            slowest_samples.push(slowest_ms);
            total_samples.push(total_ms);

            indexed_bodies.sort_unstable_by_key(|(index, _)| *index);
            let bodies: Vec<_> = indexed_bodies.into_iter().map(|(_, body)| body).collect();
            assert_eq!(digest_bodies(&bodies), expected, "N={worker_count} digest");
            black_box(bodies);
        }

        let slowest_ms = median(slowest_samples);
        let total_ms = median(total_samples);
        if worker_count == 1 {
            baseline_ms = slowest_ms;
        }
        let speedup = baseline_ms / slowest_ms;
        let reduction = 1.0 - slowest_ms / baseline_ms;
        let gate = if worker_count == 1 {
            "baseline"
        } else if reduction >= MIN_REDUCTION {
            "PASS"
        } else {
            "FAIL"
        };
        print!("N={worker_count}");
        for (index, samples) in worker_samples.into_iter().enumerate() {
            print!(
                "  worker {}: {:.2} ms ({} caps)",
                index + 1,
                median(samples),
                workers[index].len()
            );
        }
        println!(
            "  slowest/projected: {slowest_ms:.2} ms  total: {total_ms:.2} ms  \
             speedup: {speedup:.2}x  reduction: {:.2}%  >=35% gate: {gate}",
            reduction * 100.0
        );
    }
}

#[test]
#[ignore = "manual release benchmark: cargo test --manifest-path cad/Cargo.toml -p boardstudio-cad-wasm --release keycap_print_bench -- --ignored --nocapture"]
fn keycap_print_bench() {
    let iterations: usize = std::env::var("KEYCAP_BENCH_ITERATIONS")
        .ok()
        .and_then(|arg| arg.parse().ok())
        .unwrap_or(5);
    println!(
        "{:<26} {:>4} {:>10} {:>10} {:>9}  digest",
        "fixture", "caps", "cold ms", "warm ms", "tris"
    );
    bench_fixture("k1-25-homogeneous", &k1_homogeneous_25(), iterations);
    let studio60 = studio60_mixed_legends();
    let expected = bench_fixture("studio60-mixed-legends", &studio60, iterations);
    bench_worker_partitions(&studio60, iterations, expected);
}

#[test]
#[ignore = "manual large-board printable keycap stress benchmark"]
fn stress_625_mixed_legends_print_bench() {
    let iterations = std::env::var("KEYCAP_BENCH_ITERATIONS")
        .ok()
        .map(|arg| {
            arg.parse()
                .expect("KEYCAP_BENCH_ITERATIONS must be positive")
        })
        .unwrap_or(1);
    assert!(iterations > 0);
    println!(
        "{:<26} {:>4} {:>10} {:>10} {:>9}  digest",
        "fixture", "caps", "cold ms", "warm ms", "tris"
    );
    bench_fixture(
        "stress-625-mixed-legends",
        &stress_625_mixed_legends(),
        iterations,
    );
}
