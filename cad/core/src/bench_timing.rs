//! Per-thread counters for native CAD benchmarks. Timings are inclusive, so
//! callers should compare nested stages individually instead of summing them.

use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub enum Stage {
    Sweep,
    Union,
    Subtract,
    Difference,
    PrefixHit,
    PrefixFeaturesReused,
    AssembleRegions,
    Contained,
    Caps,
    PartitionIndex,
    Partitions,
    WallPatches,
    Merge,
    Brep3d,
    StepWriter,
    /// Wall strips and unstripped round faces.
    WallTriangulation,
    /// Planar CDT for caps and unstripped planar walls after 3D cuts.
    CapTriangulation,
    ManifoldVertices,
}

impl Stage {
    pub const ALL: [Self; Self::ManifoldVertices as usize + 1] = [
        Self::Sweep,
        Self::Union,
        Self::Subtract,
        Self::Difference,
        Self::PrefixHit,
        Self::PrefixFeaturesReused,
        Self::AssembleRegions,
        Self::Contained,
        Self::Caps,
        Self::PartitionIndex,
        Self::Partitions,
        Self::WallPatches,
        Self::Merge,
        Self::Brep3d,
        Self::StepWriter,
        Self::WallTriangulation,
        Self::CapTriangulation,
        Self::ManifoldVertices,
    ];
}

#[derive(Clone, Copy, Default)]
pub struct Measurement {
    pub calls: usize,
    pub elapsed: Duration,
}

type Measurements = [Measurement; Stage::ALL.len()];

thread_local! {
    static MEASUREMENTS: RefCell<Measurements> = const { RefCell::new([Measurement {
        calls: 0,
        elapsed: Duration::ZERO,
    }; Stage::ALL.len()]) };
}

pub struct Snapshot(Measurements);

impl Snapshot {
    pub fn get(&self, stage: Stage) -> Measurement {
        self.0[stage as usize]
    }
}

/// Returns and clears the measurements collected by this thread.
pub fn take() -> Snapshot {
    Snapshot(MEASUREMENTS.with(|measurements| measurements.take()))
}

pub(crate) fn count(stage: Stage, calls: usize) {
    record(stage, calls, Duration::ZERO);
}

fn record(stage: Stage, calls: usize, elapsed: Duration) {
    MEASUREMENTS.with(|measurements| {
        let mut measurements = measurements.borrow_mut();
        let entry = &mut measurements[stage as usize];
        entry.calls += calls;
        entry.elapsed += elapsed;
    });
}

pub(crate) struct Timer(Stage, Instant);

impl Timer {
    pub(crate) fn start(stage: Stage) -> Self {
        Self(stage, Instant::now())
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        record(self.0, 1, self.1.elapsed());
    }
}
