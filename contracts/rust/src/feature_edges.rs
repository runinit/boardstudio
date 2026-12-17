//! Feature-edge extraction shared by the renderer and CAD wasm.
//!
//! Unique boundary and crease edges from a triangle stream, using a fixed-seed
//! SplitMix64 `FxBuildHasher`/`FxHasher` for deterministic grouping.

/// Inline 64-bit Fx/SplitMix64 `BuildHasher` so the edge map needs zero new
/// Cargo crates. The fixed seed keeps iteration deterministic for a given mesh.
#[derive(Clone, Default)]
pub struct FxBuildHasher;

#[derive(Clone)]
pub struct FxHasher(u64);

impl std::hash::BuildHasher for FxBuildHasher {
    type Hasher = FxHasher;
    fn build_hasher(&self) -> FxHasher {
        FxHasher(0x51_7c_c1_b7_27_22_0a_95)
    }
}

impl FxHasher {
    const K: u64 = 0x51_7c_c1_b7_27_22_0a_95;

    #[inline]
    fn add_word(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(Self::K);
    }
}

impl std::hash::Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            self.add_word(u64::from_le_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut word = 0u64;
            for (i, &b) in rem.iter().enumerate() {
                word |= (b as u64) << (8 * i);
            }
            self.add_word(word);
        }
        self.0 ^= bytes.len() as u64;
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add_word(u64::from(i));
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add_word(u64::from(i));
    }

    #[inline]
    fn write_i32(&mut self, i: i32) {
        self.add_word(u64::from(i as u32));
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add_word(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add_word(i as u64);
    }

    fn finish(&self) -> u64 {
        let mut z = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// Quantize one coordinate to 0.1 µm. Covers ±214 m in `i32`; out-of-range
/// CAD coordinates clamp to the extremes instead of wrapping.
pub fn quantize_coord(value: f32) -> i32 {
    (value as f64 * 10000.0)
        .round()
        .clamp(i32::MIN as f64, i32::MAX as f64) as i32
}

/// Quantized edge key shared by the analytic and triangle-stream extractors.
pub fn quantize_point(p: [f32; 3]) -> [i32; 3] {
    [
        quantize_coord(p[0]),
        quantize_coord(p[1]),
        quantize_coord(p[2]),
    ]
}

struct EdgeEntry {
    first_a: [f32; 3],
    first_b: [f32; 3],
    first_normal: [f32; 3],
    count: usize,
    crease: bool,
}

/// Unique boundary and crease edges directly from a triangle stream.
pub fn feature_edges_from_triangles(
    triangles: impl Iterator<Item = [[f32; 3]; 3]>,
    tri_count_hint: usize,
) -> Vec<[[f32; 3]; 2]> {
    let mut edges: std::collections::HashMap<([i32; 3], [i32; 3]), EdgeEntry, FxBuildHasher> =
        std::collections::HashMap::with_capacity_and_hasher(tri_count_hint * 3 / 2, FxBuildHasher);
    for p in triangles {
        let a = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let b = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        let cross = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let len_sq = cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2];
        if len_sq < 1e-12 {
            continue;
        }
        let inv_len = len_sq.sqrt().recip();
        let normal = [cross[0] * inv_len, cross[1] * inv_len, cross[2] * inv_len];
        for i in 0..3 {
            let (mut ea, mut eb) = (p[i], p[(i + 1) % 3]);
            let (mut ka, mut kb) = (quantize_point(ea), quantize_point(eb));
            if ka > kb {
                std::mem::swap(&mut ea, &mut eb);
                std::mem::swap(&mut ka, &mut kb);
            }
            match edges.entry((ka, kb)) {
                std::collections::hash_map::Entry::Occupied(mut slot) => {
                    let entry = slot.get_mut();
                    let first = entry.first_normal;
                    let dot = first[0] * normal[0] + first[1] * normal[1] + first[2] * normal[2];
                    entry.crease |= dot < 0.866;
                    entry.count += 1;
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(EdgeEntry {
                        first_a: ea,
                        first_b: eb,
                        first_normal: normal,
                        count: 1,
                        crease: false,
                    });
                }
            }
        }
    }
    edges
        .into_values()
        .filter(|entry| entry.crease || entry.count == 1)
        .map(|entry| [entry.first_a, entry.first_b])
        .collect()
}
