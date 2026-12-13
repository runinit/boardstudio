//! Deterministic Fx-style hasher for hot exact-geometry maps (shared with wasm feature edges).

/// Deterministic Fx-style hasher for hot exact-geometry maps.
///
/// `std` SipHash dominates manifold/edge-map validation on multi-hundred-hole plates
/// (tens of thousands of integer-key ops per export); this multiply-xor mixer is several
/// times faster on integer keys and deterministic across runs (unlike `RandomState`,
/// whose per-map seed only adds noise to benchmark attribution here — map iteration
/// never feeds output order). Geometry keys come from prepared IR rather than
/// attacker-chosen hash flooding, matching `rustc-hash`'s compiler-map precedent.
#[derive(Clone, Default)]
pub struct FxHasher {
    hash: usize,
}

impl FxHasher {
    #[inline]
    fn add(&mut self, word: usize) {
        #[cfg(target_pointer_width = "64")]
        const SEED: usize = 0x51_7c_c1_b7_27_22_0a_95;
        #[cfg(not(target_pointer_width = "64"))]
        const SEED: usize = 0x27_22_0a_95;
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(SEED);
    }
}

impl std::hash::Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash as u64
    }

    fn write(&mut self, bytes: &[u8]) {
        // Integer keys dispatch to `write_u64`/`write_usize` below; chunk the rare
        // byte-wise fallback so long keys still mix one multiply per 8 bytes.
        let (chunks, remainder) = bytes.as_chunks::<8>();
        for chunk in chunks {
            self.write_u64(u64::from_le_bytes(*chunk));
        }
        if !remainder.is_empty() {
            let mut tail = [0u8; 8];
            tail[..remainder.len()].copy_from_slice(remainder);
            self.write_u64(u64::from_le_bytes(tail));
        }
        self.write_usize(bytes.len());
    }

    #[inline]
    fn write_u8(&mut self, value: u8) {
        self.add(usize::from(value));
    }

    #[inline]
    fn write_u16(&mut self, value: u16) {
        self.add(usize::from(value));
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.add(value as usize);
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        #[cfg(target_pointer_width = "64")]
        self.add(value as usize);
        #[cfg(not(target_pointer_width = "64"))]
        {
            self.add(value as u32 as usize);
            self.add((value >> 32) as u32 as usize);
        }
    }

    #[inline]
    fn write_u128(&mut self, value: u128) {
        self.write_u64(value as u64);
        self.write_u64((value >> 64) as u64);
    }

    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.add(value);
    }

    #[inline]
    fn write_i8(&mut self, value: i8) {
        self.add(value as usize);
    }

    #[inline]
    fn write_i16(&mut self, value: i16) {
        self.add(value as usize);
    }

    #[inline]
    fn write_i32(&mut self, value: i32) {
        self.add(value as usize);
    }

    #[inline]
    fn write_i64(&mut self, value: i64) {
        self.write_u64(value as u64);
    }

    #[inline]
    fn write_i128(&mut self, value: i128) {
        self.write_u128(value as u128);
    }

    #[inline]
    fn write_isize(&mut self, value: isize) {
        self.add(value as usize);
    }
}

pub type FxHashMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<FxHasher>>;
pub type FxHashSet<T> = std::collections::HashSet<T, std::hash::BuildHasherDefault<FxHasher>>;

// `std` only provides `new`/`with_capacity` for `RandomState` maps; build these with
// `default()` or `with_capacity_and_hasher(n, Default::default())` at call sites.
pub fn fx_map_with_capacity<K, V>(capacity: usize) -> FxHashMap<K, V> {
    FxHashMap::with_capacity_and_hasher(capacity, std::hash::BuildHasherDefault::default())
}

pub fn fx_set_with_capacity<T>(capacity: usize) -> FxHashSet<T> {
    FxHashSet::with_capacity_and_hasher(capacity, std::hash::BuildHasherDefault::default())
}
