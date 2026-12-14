//! Bounded off-pointer battery height-map sampler shared between Core and UI overlay.

use super::battery_fit::{BatteryBlockReason, BatteryFitResult};
use super::part_geometry::battery_local_frame;
use super::placement::SearchRing;
use crate::geometry2d::points_bounds;
use crate::model::*;
use boardstudio_contracts::polygon_signed_area;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeightMapResolution {
    Standard,
    Degraded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeightGrowthBand {
    UnchangedOrThinner,
    LowGrowth,
    MediumGrowth,
    HighGrowth,
}

impl HeightGrowthBand {
    /// Derives growth bands from displayed millimetres (`>= 0.005 mm` is non-zero `+0.01+ mm`).
    pub fn from_delta_mm(delta_mm: f64) -> Self {
        if !delta_mm.is_finite() || delta_mm < 0.005 {
            Self::UnchangedOrThinner
        } else if delta_mm < 1.5 {
            Self::LowGrowth
        } else if delta_mm < 3.0 {
            Self::MediumGrowth
        } else {
            Self::HighGrowth
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum HeightMapSampleKind {
    OutOfBounds,
    Unknown {
        owner_id: String,
    },
    Blocked,
    OverLimit {
        required_mm: f64,
        limit_mm: f64,
    },
    Feasible {
        height_mm: f64,
        delta_mm: f64,
        band: HeightGrowthBand,
        recessed_in_wedge: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct HeightMapCell {
    pub center: Vec2,
    pub half_size_mm: f64,
    pub kind: HeightMapSampleKind,
    pub refined: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeightMapScaleSummary {
    pub min_height_mm: Option<f64>,
    pub max_height_mm: Option<f64>,
    pub max_height_limit_mm: Option<f64>,
    pub unchanged_count: usize,
    pub growth_count: usize,
    pub over_limit_count: usize,
    pub blocked_count: usize,
    pub unknown_count: usize,
}

/// Classifies a single candidate solve into a discrete height-map sample category.
///
/// Priority order prevents blocked positions from appearing merely `OverLimit`:
/// `Unknown` -> `Blocked` -> `OverLimit` -> `Feasible`.
pub fn classify_fit(
    fit: &BatteryFitResult,
    has_extra_blocker: bool,
    accepted_height_mm: f64,
) -> HeightMapSampleKind {
    if let Some(unknown) = fit.findings.iter().find_map(|f| match &f.reason {
        BatteryBlockReason::UnknownObstacle { owner_id, .. } => Some(owner_id.clone()),
        _ => None,
    }) {
        return HeightMapSampleKind::Unknown { owner_id: unknown };
    }
    let has_geometric_blocker = has_extra_blocker
        || fit
            .findings
            .iter()
            .any(|f| !matches!(f.reason, BatteryBlockReason::ExceedsMaxHeight { .. }));
    if has_geometric_blocker {
        return HeightMapSampleKind::Blocked;
    }
    if let Some((required_mm, limit_mm)) = fit.findings.iter().find_map(|f| match f.reason {
        BatteryBlockReason::ExceedsMaxHeight {
            required_mm,
            limit_mm,
            ..
        } => Some((required_mm, limit_mm)),
        _ => None,
    }) {
        return HeightMapSampleKind::OverLimit {
            required_mm,
            limit_mm,
        };
    }
    if !fit.enclosure_height_mm.is_finite() {
        return HeightMapSampleKind::Blocked;
    }
    let delta_mm = if accepted_height_mm.is_finite() {
        fit.enclosure_height_mm - accepted_height_mm
    } else {
        0.0
    };
    HeightMapSampleKind::Feasible {
        height_mm: fit.enclosure_height_mm,
        delta_mm,
        band: HeightGrowthBand::from_delta_mm(delta_mm),
        recessed_in_wedge: fit.recessed_in_wedge,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TransitionCategory {
    Band(HeightGrowthBand),
    OverLimit,
    Blocked,
}

fn transition_category(kind: &HeightMapSampleKind) -> Option<TransitionCategory> {
    match kind {
        HeightMapSampleKind::OutOfBounds | HeightMapSampleKind::Unknown { .. } => None,
        HeightMapSampleKind::Blocked => Some(TransitionCategory::Blocked),
        HeightMapSampleKind::OverLimit { .. } => Some(TransitionCategory::OverLimit),
        HeightMapSampleKind::Feasible { band, .. } => Some(TransitionCategory::Band(*band)),
    }
}

/// Incremental grid sampler at fixed battery yaw and local cable exit.
#[derive(Clone, Debug)]
pub struct BatteryHeightMapJob {
    contours: Vec<Contour>,
    template: MechanicalBattery,
    local_exit: Vec2,
    accepted_height_mm: f64,
    resolution: HeightMapResolution,
    cols: usize,
    rows: usize,
    coarse_half_size_mm: f64,
    coarse_grid: Vec<Option<HeightMapCell>>,
    coarse_queue: Vec<(usize, usize)>,
    coarse_cursor: usize,
    refinement_scheduled: bool,
    refine_queue: Vec<(usize, usize)>,
    refine_cursor: usize,
    partial_refine: [Option<HeightMapCell>; 4],
    partial_refine_slot: usize,
    refined_children: Vec<Option<[HeightMapCell; 4]>>,
}

impl BatteryHeightMapJob {
    pub fn new(
        board_contours: &[Contour],
        template: MechanicalBattery,
        accepted_height_mm: f64,
        resolution: HeightMapResolution,
    ) -> Self {
        let (x_axis, y_axis) = battery_local_frame(template.angle_deg);
        let dx = template.cable_exit.x - template.at.x;
        let dy = template.cable_exit.y - template.at.y;
        let local_exit = Vec2 {
            x: dx * x_axis.x + dy * x_axis.y,
            y: dx * y_axis.x + dy * y_axis.y,
        };

        let mut area = 0.0_f64;
        let mut lo = Vec2 {
            x: f64::INFINITY,
            y: f64::INFINITY,
        };
        let mut hi = Vec2 {
            x: f64::NEG_INFINITY,
            y: f64::NEG_INFINITY,
        };
        for ring in board_contours {
            if ring.points.len() >= 3 {
                let signed = polygon_signed_area(&ring.points).abs();
                if ring.hole {
                    area -= signed;
                } else {
                    area += signed;
                    let (rlo, rhi) = points_bounds(&ring.points);
                    lo.x = lo.x.min(rlo.x);
                    lo.y = lo.y.min(rlo.y);
                    hi.x = hi.x.max(rhi.x);
                    hi.y = hi.y.max(rhi.y);
                }
            }
        }
        let area = area.max(0.0);
        let mut step = match resolution {
            HeightMapResolution::Standard => {
                let raw = (area / 360.0).sqrt();
                ((raw * 2.0).round() / 2.0).clamp(4.0, 8.0)
            }
            HeightMapResolution::Degraded => {
                let raw = (area / 120.0).sqrt();
                ((raw * 2.0).round() / 2.0).clamp(8.0, 14.0)
            }
        };
        let span_x = (hi.x - lo.x).max(0.0);
        let span_y = (hi.y - lo.y).max(0.0);
        if !(lo.is_finite() && hi.is_finite() && span_x > 1e-6 && span_y > 1e-6) {
            return Self {
                contours: board_contours.to_vec(),
                template,
                local_exit,
                accepted_height_mm,
                resolution,
                cols: 0,
                rows: 0,
                coarse_half_size_mm: step * 0.5,
                coarse_grid: Vec::new(),
                coarse_queue: Vec::new(),
                coarse_cursor: 0,
                refinement_scheduled: true,
                refine_queue: Vec::new(),
                refine_cursor: 0,
                partial_refine: [None, None, None, None],
                partial_refine_slot: 0,
                refined_children: Vec::new(),
            };
        }

        // Guard pathological giant boards so coarse count never explodes.
        let est_cells = (span_x / step).ceil() * (span_y / step).ceil();
        if est_cells > 1600.0 {
            step = ((span_x * span_y / 1600.0).sqrt() * 2.0).ceil() / 2.0;
        }
        let cols = (span_x / step).ceil().clamp(1.0, 128.0) as usize;
        let rows = (span_y / step).ceil().clamp(1.0, 128.0) as usize;
        let coarse_half_size_mm = step * 0.5;
        let rings = SearchRing::collect(board_contours);

        let mut coarse_grid = vec![None; rows * cols];
        let mut coarse_queue = Vec::with_capacity(rows * cols);
        for r in 0..rows {
            for c in 0..cols {
                let center = Vec2 {
                    x: lo.x + (c as f64 + 0.5) * step,
                    y: lo.y + (r as f64 + 0.5) * step,
                };
                if SearchRing::contains(&rings, center) {
                    coarse_queue.push((c, r));
                } else {
                    coarse_grid[r * cols + c] = Some(HeightMapCell {
                        center,
                        half_size_mm: coarse_half_size_mm,
                        kind: HeightMapSampleKind::OutOfBounds,
                        refined: false,
                    });
                }
            }
        }

        Self {
            contours: board_contours.to_vec(),
            template,
            local_exit,
            accepted_height_mm,
            resolution,
            cols,
            rows,
            coarse_half_size_mm,
            coarse_grid,
            coarse_queue,
            coarse_cursor: 0,
            refinement_scheduled: false,
            refine_queue: Vec::new(),
            refine_cursor: 0,
            partial_refine: [None, None, None, None],
            partial_refine_slot: 0,
            refined_children: vec![None; rows * cols],
        }
    }

    pub fn resolution(&self) -> HeightMapResolution {
        self.resolution
    }

    pub fn accepted_height_mm(&self) -> f64 {
        self.accepted_height_mm
    }

    pub fn battery_at(&self, center: Vec2) -> MechanicalBattery {
        let (x_axis, y_axis) = battery_local_frame(self.template.angle_deg);
        MechanicalBattery {
            at: center,
            cable_exit: Vec2 {
                x: center.x + x_axis.x * self.local_exit.x + y_axis.x * self.local_exit.y,
                y: center.y + x_axis.y * self.local_exit.x + y_axis.y * self.local_exit.y,
            },
            ..self.template.clone()
        }
    }

    pub fn total_coarse_samples(&self) -> usize {
        self.coarse_queue.len()
    }

    pub fn completed_coarse_samples(&self) -> usize {
        self.coarse_cursor
    }

    pub fn is_complete(&self) -> bool {
        self.coarse_cursor >= self.coarse_queue.len()
            && self.refinement_scheduled
            && self.refine_cursor >= self.refine_queue.len()
    }

    /// Evaluates up to `max_samples` pending grid or refinement centers. Returns
    /// `true` while additional batches remain.
    pub fn step_batch(
        &mut self,
        max_samples: usize,
        mut eval: impl FnMut(&MechanicalBattery) -> HeightMapSampleKind,
    ) -> bool {
        let mut remaining = max_samples.max(1);
        let lo_origin = self.grid_origin();
        let step = self.coarse_half_size_mm * 2.0;

        while remaining > 0 && self.coarse_cursor < self.coarse_queue.len() {
            let (c, r) = self.coarse_queue[self.coarse_cursor];
            let center = Vec2 {
                x: lo_origin.x + (c as f64 + 0.5) * step,
                y: lo_origin.y + (r as f64 + 0.5) * step,
            };
            let cand = self.battery_at(center);
            let kind = eval(&cand);
            self.coarse_grid[r * self.cols + c] = Some(HeightMapCell {
                center,
                half_size_mm: self.coarse_half_size_mm,
                kind,
                refined: false,
            });
            self.coarse_cursor += 1;
            remaining -= 1;
        }

        if self.coarse_cursor >= self.coarse_queue.len() && !self.refinement_scheduled {
            self.schedule_refinement();
        }

        if remaining > 0 && self.refine_cursor < self.refine_queue.len() {
            let rings = SearchRing::collect(&self.contours);
            let sub_half = self.coarse_half_size_mm * 0.5;
            while remaining > 0 && self.refine_cursor < self.refine_queue.len() {
                let (c, r) = self.refine_queue[self.refine_cursor];
                let parent_center = self.coarse_grid[r * self.cols + c].as_ref().map_or_else(
                    || Vec2 {
                        x: lo_origin.x + (c as f64 + 0.5) * step,
                        y: lo_origin.y + (r as f64 + 0.5) * step,
                    },
                    |cell| cell.center,
                );
                while remaining > 0 && self.partial_refine_slot < 4 {
                    let slot = self.partial_refine_slot;
                    let sx = if slot.is_multiple_of(2) {
                        -sub_half
                    } else {
                        sub_half
                    };
                    let sy = if slot < 2 { -sub_half } else { sub_half };
                    let sub_center = Vec2 {
                        x: parent_center.x + sx,
                        y: parent_center.y + sy,
                    };
                    let kind = if SearchRing::contains(&rings, sub_center) {
                        remaining -= 1;
                        let cand = self.battery_at(sub_center);
                        eval(&cand)
                    } else {
                        HeightMapSampleKind::OutOfBounds
                    };
                    self.partial_refine[slot] = Some(HeightMapCell {
                        center: sub_center,
                        half_size_mm: sub_half,
                        kind,
                        refined: true,
                    });
                    self.partial_refine_slot += 1;
                }
                if self.partial_refine_slot == 4 {
                    if let [Some(c0), Some(c1), Some(c2), Some(c3)] = [
                        self.partial_refine[0].take(),
                        self.partial_refine[1].take(),
                        self.partial_refine[2].take(),
                        self.partial_refine[3].take(),
                    ] {
                        self.refined_children[r * self.cols + c] = Some([c0, c1, c2, c3]);
                    }
                    self.partial_refine_slot = 0;
                    self.refine_cursor += 1;
                }
            }
        }

        !self.is_complete()
    }

    fn grid_origin(&self) -> Vec2 {
        let mut lo = Vec2 {
            x: f64::INFINITY,
            y: f64::INFINITY,
        };
        for ring in self
            .contours
            .iter()
            .filter(|r| !r.hole && r.points.len() >= 3)
        {
            let (rlo, _) = points_bounds(&ring.points);
            lo.x = lo.x.min(rlo.x);
            lo.y = lo.y.min(rlo.y);
        }
        lo
    }

    fn schedule_refinement(&mut self) {
        self.refinement_scheduled = true;
        if self.resolution != HeightMapResolution::Standard || self.cols == 0 || self.rows == 0 {
            return;
        }
        const MAX_REFINED_COARSE_CELLS: usize = 64;
        for r in 0..self.rows {
            for c in 0..self.cols {
                if self.refine_queue.len() >= MAX_REFINED_COARSE_CELLS {
                    return;
                }
                let Some(cell) = &self.coarse_grid[r * self.cols + c] else {
                    continue;
                };
                let Some(cat) = transition_category(&cell.kind) else {
                    continue;
                };
                let mut transition = false;
                for (nc, nr) in [
                    (c.wrapping_sub(1), r),
                    (c + 1, r),
                    (c, r.wrapping_sub(1)),
                    (c, r + 1),
                ] {
                    if nc >= self.cols || nr >= self.rows {
                        continue;
                    }
                    let Some(neighbor) = &self.coarse_grid[nr * self.cols + nc] else {
                        continue;
                    };
                    // Never interpolate or refine across out-of-bounds, holes, or unknown cells.
                    if let Some(ncat) = transition_category(&neighbor.kind)
                        && ncat != cat
                    {
                        transition = true;
                        break;
                    }
                }
                if transition {
                    self.refine_queue.push((c, r));
                }
            }
        }
    }

    pub fn cells(&self) -> Vec<HeightMapCell> {
        let mut out = Vec::with_capacity(self.coarse_queue.len());
        for idx in 0..self.coarse_grid.len() {
            if let Some(children) = &self.refined_children[idx] {
                for child in children {
                    if !matches!(child.kind, HeightMapSampleKind::OutOfBounds) {
                        out.push(child.clone());
                    }
                }
            } else if let Some(cell) = &self.coarse_grid[idx]
                && !matches!(cell.kind, HeightMapSampleKind::OutOfBounds)
            {
                out.push(cell.clone());
            }
        }
        out
    }

    pub fn summary(&self, max_height_limit_mm: Option<f64>) -> HeightMapScaleSummary {
        let mut summary = HeightMapScaleSummary {
            max_height_limit_mm,
            ..HeightMapScaleSummary::default()
        };
        let mut min_h = f64::INFINITY;
        let mut max_h = f64::NEG_INFINITY;
        for cell in self.cells() {
            match cell.kind {
                HeightMapSampleKind::OutOfBounds => {}
                HeightMapSampleKind::Unknown { .. } => summary.unknown_count += 1,
                HeightMapSampleKind::Blocked => summary.blocked_count += 1,
                HeightMapSampleKind::OverLimit { .. } => summary.over_limit_count += 1,
                HeightMapSampleKind::Feasible {
                    height_mm, band, ..
                } => {
                    min_h = min_h.min(height_mm);
                    max_h = max_h.max(height_mm);
                    match band {
                        HeightGrowthBand::UnchangedOrThinner => summary.unchanged_count += 1,
                        HeightGrowthBand::LowGrowth
                        | HeightGrowthBand::MediumGrowth
                        | HeightGrowthBand::HighGrowth => summary.growth_count += 1,
                    }
                }
            }
        }
        if min_h.is_finite() {
            summary.min_height_mm = Some(min_h);
        }
        if max_h.is_finite() {
            summary.max_height_mm = Some(max_h);
        }
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::battery_fit::{BatteryFitContext, solve_battery_fit};
    use crate::mechanical::keepouts::{KeepoutKind, KeepoutMap};
    use crate::test_support::{battery, rectangle, rigid_configuration};

    #[test]
    fn batched_sampling_matches_exact_solves_and_skips_holes_and_unknowns() {
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 6.0;
        config.exterior_profile.max_height_mm = Some(19.0);
        let mut hole = rectangle(40.0, 20.0, 56.0, 36.0);
        hole.hole = true;
        let board = [rectangle(0.0, 0.0, 120.0, 60.0), hole];
        let mut map = KeepoutMap::from_configuration(&config);
        map.add_with_purpose(
            "unk-part",
            KeepoutKind::ComponentBody,
            ObstaclePurpose::Unknown(UnknownObstacleReason::MissingGeometry),
            rectangle(80.0, 10.0, 110.0, 50.0).points,
            (-3.2, -1.6),
        );
        let ctx = BatteryFitContext {
            config: &config,
            nominal_floor_z: -2.0,
            occupied_floor_z: -1.6,
            min_pocket_floor_mm: 1.0,
            board_contours: &board,
            base_board_contours: None,
            frame_bounds: None,
            outer_contours: &board,
            mounts: &[],
            closure_mounts: &[],
            gasket_mode: false,
            occupied_bands: &[],
        };
        let template = battery();
        let accepted = 18.0;
        let mut job =
            BatteryHeightMapJob::new(&board, template, accepted, HeightMapResolution::Standard);
        let mut batches = 0usize;
        while job.step_batch(12, |cand| {
            let fit = solve_battery_fit(&ctx, Some(cand), &map);
            classify_fit(&fit, false, accepted)
        }) {
            batches += 1;
        }
        assert!(batches >= 1);
        assert!(job.is_complete());

        let cells = job.cells();
        assert!(!cells.is_empty());
        assert!(
            cells
                .iter()
                .any(|c| matches!(c.kind, HeightMapSampleKind::Unknown { .. }))
        );
        assert!(
            !cells.iter().any(|c| c.center.x > 40.0
                && c.center.x < 56.0
                && c.center.y > 20.0
                && c.center.y < 36.0),
            "hole interior must not emit interpolated cells"
        );
        for cell in &cells {
            let exact = solve_battery_fit(&ctx, Some(&job.battery_at(cell.center)), &map);
            assert_eq!(cell.kind, classify_fit(&exact, false, accepted));
        }
    }

    #[test]
    fn under_controller_mapped_findings_classify_as_unknown_or_blocked() {
        use crate::mechanical::battery_fit::{
            BatteryBlockReason, BatteryFitContext as Ctx, BatteryObstacleHit,
        };
        use crate::mechanical::battery_under_controller::under_controller_unready_findings;
        let config = rigid_configuration("board");
        let board = [rectangle(0.0, 0.0, 120.0, 60.0)];
        let map = KeepoutMap::from_configuration(&config);
        let ctx = Ctx {
            config: &config,
            nominal_floor_z: -2.0,
            occupied_floor_z: -1.6,
            min_pocket_floor_mm: 1.0,
            board_contours: &board,
            base_board_contours: None,
            frame_bounds: None,
            outer_contours: &board,
            mounts: &[],
            closure_mounts: &[],
            gasket_mode: false,
            occupied_bands: &[],
        };
        // Identity/corridor-existence failures surface as unknown obstacles.
        let mut unready = solve_battery_fit(&ctx, None, &map);
        unready
            .findings
            .extend(under_controller_unready_findings("mcu"));
        assert!(matches!(
            classify_fit(&unready, false, 18.0),
            HeightMapSampleKind::Unknown { .. }
        ));
        // Corridor fit failures (mapped intersections) surface as blocked.
        let mut breached = solve_battery_fit(&ctx, None, &map);
        breached.findings.push(
            BatteryBlockReason::ObstacleIntersection(BatteryObstacleHit {
                owner_id: "mcu:corridor".into(),
                kind: KeepoutKind::ModuleVolume,
                z_range: (-4.01, -1.6),
            })
            .into(),
        );
        assert!(matches!(
            classify_fit(&breached, false, 18.0),
            HeightMapSampleKind::Blocked
        ));
    }

    #[test]
    fn growth_band_thresholds() {
        // Growth band derived cleanly from displayed mm thresholds.
        assert_eq!(
            HeightGrowthBand::from_delta_mm(0.004),
            HeightGrowthBand::UnchangedOrThinner
        );
        assert_eq!(
            HeightGrowthBand::from_delta_mm(0.006),
            HeightGrowthBand::LowGrowth
        );
        assert_eq!(
            HeightGrowthBand::from_delta_mm(1.5),
            HeightGrowthBand::MediumGrowth
        );
        assert_eq!(
            HeightGrowthBand::from_delta_mm(3.0),
            HeightGrowthBand::HighGrowth
        );
    }
}
