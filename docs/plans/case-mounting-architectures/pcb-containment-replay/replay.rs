use std::hint::black_box;

use geometry::{BoardContour, MeshData, polygon_area, stroke_mesh, surface_mesh};
use serde::Deserialize;

#[path = "geometry_candidate.rs"]
mod candidate;
#[path = "geometry_baseline.rs"]
mod geometry;
#[cfg(feature = "counts")]
mod heap;
mod text;

#[cfg(feature = "counts")]
#[derive(Debug, Default)]
struct Counts {
    input_triangles: u64,
    without_outline: u64,
    hole_aabb_tests: u64,
    direct_triangles: u64,
    intersections: u64,
    differences: u64,
    containment_calls: u64,
    indexed_calls: u64,
    ray_queries: u64,
    ray_candidates: u64,
    near_queries: u64,
    near_candidates: u64,
    cross_queries: u64,
    cross_candidates: u64,
    point_nodes: u64,
    cross_nodes: u64,
    fallback: u64,
}

#[cfg(feature = "counts")]
thread_local! {
    static COUNTS: std::cell::RefCell<Counts> = Default::default();
}

#[macro_export]
macro_rules! count {
    ($field:ident) => {
        #[cfg(feature = "counts")]
        crate::COUNTS.with(|counts| counts.borrow_mut().$field += 1);
    };
}

#[derive(Clone, Copy, Deserialize)]
struct Point {
    x: f64,
    y: f64,
}

impl Point {
    fn xy(self) -> [f32; 2] {
        // Match conversion from the JavaScript Number read by serde-wasm-bindgen.
        [self.x as f32, self.y as f32]
    }
}

#[derive(Deserialize)]
struct Contour {
    points: Vec<Point>,
    hole: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Surface {
    layer: String,
    points: Vec<Point>,
    width: f64,
    filled: bool,
    text: String,
    rotation: f64,
    text_size: f64,
}

#[derive(Deserialize)]
struct Input {
    thickness: f64,
    contours: Vec<Contour>,
    holes: Vec<Vec<Point>>,
    surfaces: Vec<Surface>,
    #[serde(default)]
    degenerate: bool,
}

fn points(p: &[Point]) -> Vec<[f32; 2]> {
    p.iter().map(|p| p.xy()).collect()
}

fn surface_meshes(board: &Input, area: f32) -> Vec<MeshData> {
    let mut meshes = Vec::new();
    for s in &board.surfaces {
        let p = points(&s.points);
        let covered = s.layer.ends_with(".Cu") && s.filled && polygon_area(&p) >= area * 0.08;
        let offset: f32 = match s.layer.rsplit_once('.') {
            Some((_, "Cu")) if covered => 0.02,
            Some((_, "Cu")) => 0.04,
            Some((_, "Mask")) => 0.06,
            Some((_, "SilkS")) => 0.08,
            _ => continue,
        };
        let back = s.layer.starts_with("B.");
        let z = if back {
            -offset
        } else {
            board.thickness as f32 + offset
        };
        let normal = [0.0, 0.0, if back { -1.0 } else { 1.0 }];
        let mesh = if !s.text.is_empty() {
            text::text_mesh(
                &s.text,
                p.first().copied().unwrap_or_default(),
                (s.text_size as f32).max(0.1),
                s.rotation as f32,
                back,
                z,
            )
        } else if s.filled {
            surface_mesh(&p, z, normal)
        } else {
            stroke_mesh(&p, s.width as f32, z, normal)
        };
        meshes.push(mesh.unwrap());
    }
    if board.degenerate {
        // Lyon may discard these before clipping. Supply the triangles directly
        // to verify the clipper's actual behavior, including signed zero.
        let positions = vec![
            [0.0, -0.0, 1.65],
            [0.0, -0.0, 1.65],
            [0.0, -0.0, 1.65],
            [-1.0, -1.0, 1.65],
            [0.0, 0.0, 1.65],
            [1.0, 1.0, 1.65],
            [0.0, 2.5, 1.65],
            [2.0, 4.0, 1.65],
            [2.0, 2.5, 1.65],
        ];
        meshes.push(MeshData {
            normals: vec![[0.0, 0.0, 1.0]; positions.len()],
            indices: (0..positions.len() as u32).collect(),
            positions,
            colors: None,
        });
    }
    meshes
}

fn equal_mesh(left: &MeshData, right: &MeshData) {
    let bits = |vectors: &[[f32; 3]]| {
        vectors
            .iter()
            .map(|xyz| xyz.map(f32::to_bits))
            .collect::<Vec<_>>()
    };
    assert_eq!(left.indices, right.indices, "index ordering");
    assert_eq!(
        bits(&left.positions),
        bits(&right.positions),
        "position bits and ordering"
    );
    assert_eq!(
        bits(&left.normals),
        bits(&right.normals),
        "normal bits and ordering"
    );
    assert_eq!(
        left.colors.as_deref().map(bits),
        right.colors.as_deref().map(bits),
        "vertex colors",
    );
}

#[derive(Clone, Copy)]
struct Time {
    wall: f64,
    cpu: f64,
}

impl Time {
    fn now() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::sync::OnceLock;
            use std::time::Instant;

            static START: OnceLock<Instant> = OnceLock::new();
            let mut cpu = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: cpu is a writable timespec and the Linux thread clock has no other inputs.
            assert_eq!(
                unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut cpu) },
                0
            );
            Self {
                wall: START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e6,
                cpu: cpu.tv_sec as f64 * 1e6 + cpu.tv_nsec as f64 / 1e3,
            }
        }
        #[cfg(target_arch = "wasm32")]
        // SAFETY: the Node replay provides both host clocks.
        unsafe {
            Self {
                wall: wall_us(),
                cpu: cpu_us(),
            }
        }
    }

    fn since(self, start: Self) -> Self {
        Self {
            wall: self.wall - start.wall,
            cpu: self.cpu - start.cpu,
        }
    }
}

fn emit(line: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    println!("{line}");
    #[cfg(target_arch = "wasm32")]
    // SAFETY: Node copies the bytes of the live &str during this synchronous call.
    unsafe {
        log(line.as_ptr(), line.len());
    }
}

struct Measurement {
    build: Time,
    queries: Time,
    retained: usize,
    peak_heap: usize,
}

macro_rules! replay {
    ($implementation:ident, $contours:expr, $holes:expr, $meshes:expr) => {{
        let mut clipped = $meshes.to_vec();
        #[cfg(feature = "counts")]
        COUNTS.with(|counts| *counts.borrow_mut() = Counts::default());
        #[cfg(feature = "counts")]
        let heap_before = heap::start();
        let start = Time::now();
        let clipper = $implementation::SurfaceClipper::new($contours, $holes);
        let built = Time::now();
        #[cfg(feature = "counts")]
        let (clipper_heap, build_heap_peak) = (heap::live() - heap_before, heap::peak() - heap_before);
        for mesh in &mut clipped {
            clipper.clip(mesh).unwrap();
        }
        let done = Time::now();
        let (retained, peak_heap) = clipper.index_bytes();
        #[cfg(feature = "counts")]
        {
            let stage_heap_peak = heap::peak() - heap_before;
            COUNTS.with(|counts| emit(&format!("counts {:?}", counts.borrow())));
            emit(&format!(
                "heap clipper_retained={clipper_heap} build_peak={build_heap_peak} stage_peak_above_input={stage_heap_peak}"
            ));
        }
        (
            clipped,
            Measurement {
                build: built.since(start),
                queries: done.since(built),
                retained,
                peak_heap,
            },
        )
    }};
}

fn run(name: &str, data: &[u8], repeats: usize) {
    let board: Input = serde_json::from_slice(data).unwrap();
    let contours: Vec<_> = board.contours.iter().map(|c| points(&c.points)).collect();
    let holes: Vec<_> = board.holes.iter().map(|h| points(h)).collect();
    let rings: Vec<_> = contours
        .iter()
        .zip(&board.contours)
        .map(|(points, c)| BoardContour {
            points,
            hole: c.hole,
        })
        .chain(
            holes
                .iter()
                .map(|points| BoardContour { points, hole: true }),
        )
        .collect();
    let area = contours
        .iter()
        .zip(&board.contours)
        .map(|(p, c)| polygon_area(p) * if c.hole { -1.0 } else { 1.0 })
        .sum::<f32>()
        - holes.iter().map(|h| polygon_area(h)).sum::<f32>();

    let start = Time::now();
    let meshes = surface_meshes(&board, area.max(1.0));
    let tessellation = Time::now().since(start);
    emit(&format!(
        "fixture {name} outlines={:?} holes={} surfaces={} input_triangles={} source_tess_wall_us={:.2} source_tess_cpu_us={:.2}",
        rings
            .iter()
            .filter(|c| !c.hole)
            .map(|c| c.points.len())
            .collect::<Vec<_>>(),
        rings.iter().filter(|c| c.hole).count(),
        meshes.len(),
        meshes.iter().map(|m| m.indices.len() / 3).sum::<usize>(),
        tessellation.wall,
        tessellation.cpu,
    ));

    // Include board body tessellation in the exact comparison. Its path is
    // unchanged and sits outside the containment timing region.
    let board_mesh = geometry::board_mesh(&rings, board.thickness as f32).unwrap();
    equal_mesh(
        &board_mesh,
        &candidate::board_mesh(&rings, board.thickness as f32).unwrap(),
    );
    let (baseline, _) = replay!(geometry, &rings, &holes, &meshes);
    let (indexed, allocation) = replay!(candidate, &rings, &holes, &meshes);
    assert_eq!(baseline.len(), indexed.len());
    for (left, right) in baseline.iter().zip(&indexed) {
        equal_mesh(left, right);
    }
    emit(&format!(
        "parity {name} surfaces={} output_vertices={} output_triangles={} board_vertices={} board_triangles={} retained_index={} peak_index_heap={}",
        baseline.len(),
        baseline.iter().map(|m| m.positions.len()).sum::<usize>(),
        baseline.iter().map(|m| m.indices.len() / 3).sum::<usize>(),
        board_mesh.positions.len(),
        board_mesh.indices.len() / 3,
        allocation.retained,
        allocation.peak_heap
    ));
    drop((baseline, indexed, board_mesh));

    // One further warm-up in each arm. Balance order to limit drift.
    if repeats == 0 {
        return;
    }
    black_box(replay!(candidate, &rings, &holes, &meshes));
    black_box(replay!(geometry, &rings, &holes, &meshes));
    for i in 0..repeats {
        for is_indexed in [i % 2 != 0, i % 2 == 0] {
            let (output, measurement) = if is_indexed {
                replay!(candidate, &rings, &holes, &meshes)
            } else {
                replay!(geometry, &rings, &holes, &meshes)
            };
            black_box(output);
            let Measurement { build, queries, .. } = measurement;
            let variant = if is_indexed { "indexed" } else { "baseline" };
            emit(&format!(
                "sample {name} {variant} {i} {:.3} {:.3} {:.3} {:.3}",
                build.wall, queries.wall, build.cpu, queries.cpu
            ));
        }
    }
}

pub fn verify() {
    let (rings, triangles) = candidate::verify_index();
    emit(&format!(
        "predicate parity passed rings={rings} triangles={triangles}"
    ));
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run_file(path: &str, repeats: usize) {
    let name = std::path::Path::new(path)
        .file_stem()
        .unwrap()
        .to_str()
        .unwrap();
    run(name, &std::fs::read(path).unwrap(), repeats);
}

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "host")]
unsafe extern "C" {
    fn wall_us() -> f64;
    fn cpu_us() -> f64;
    fn log(ptr: *const u8, len: usize);
}

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn replay_verify() {
    verify();
}

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn replay_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0_u8; len].into_boxed_slice()).cast()
}

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn replay_case(ptr: *mut u8, len: usize, name_len: usize, repeats: usize) {
    // SAFETY: the caller passes the returned replay_alloc buffer, filled once and now consumed.
    let input = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) };
    let (name, data) = input.split_at(name_len);
    run(std::str::from_utf8(name).unwrap(), data, repeats);
}
