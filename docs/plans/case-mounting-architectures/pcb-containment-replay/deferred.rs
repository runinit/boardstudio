use super::index::EdgeIndex;
use std::cell::{Cell, OnceCell};

const MIN_EDGES: usize = 128;
const LINEAR_PROBES: u8 = 32;

pub(super) struct DeferredIndex {
    remaining: Cell<u8>,
    built: OnceCell<Option<EdgeIndex>>,
}

impl DeferredIndex {
    pub(super) fn new(points: &[[f32; 2]]) -> Option<Box<Self>> {
        (points.len() >= MIN_EDGES).then(|| {
            Box::new(Self {
                remaining: Cell::new(LINEAR_PROBES),
                built: OnceCell::new(),
            })
        })
    }

    pub(super) fn probe(&self, points: &[[f32; 2]]) -> Option<&EdgeIndex> {
        let remaining = self.remaining.get();
        if remaining > 0 {
            self.remaining.set(remaining - 1);
            return None;
        }
        self.built.get_or_init(|| EdgeIndex::new(points)).as_ref()
    }

    pub(super) fn failed(&self) -> bool {
        self.built.get().is_some_and(Option::is_none)
    }

    pub(super) fn payload_bytes(&self) -> usize {
        size_of::<Self>()
            + self
                .built
                .get()
                .and_then(Option::as_ref)
                .map_or(0, EdgeIndex::payload_bytes)
    }
}
