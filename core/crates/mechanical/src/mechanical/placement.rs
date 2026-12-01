//! Deterministic placement in the material left after reserving fixed interfaces.

use super::gasket::ring_edges;
use super::keepouts::{KeepoutKind, KeepoutMap, edge_distance};
use super::part_geometry::battery_keepout;
use crate::geometry2d::{contour_bounds, distance, points_bounds, polygon_within_contours};
use crate::model::*;
use boardstudio_contracts::polygon_contains;

pub(super) const AUTO_SUSPENSION_PREFIX: &str = "auto-suspension-";
pub(super) const MOUNT_PROPOSAL_PREFIX: &str = "mount-proposal-";

fn grid(contours: &[Contour], inset: f64) -> impl Iterator<Item = Vec2> + '_ {
    contours
        .iter()
        .filter(|ring| !ring.hole)
        .flat_map(move |ring| {
            let (min, max) = points_bounds(&ring.points);
            let samples = move |start: f64, end: f64| {
                let span = end - start - 2.0 * inset;
                let count = (span / 1.25).ceil().clamp(1., 160.) as usize;
                (0..=count)
                    .filter(move |_| span >= 0.)
                    .map(move |i| start + inset + span * i as f64 / count as f64)
            };
            samples(min.y, max.y)
                .flat_map(move |y| samples(min.x, max.x).map(move |x| Vec2 { x, y }))
        })
}

pub(super) fn battery(
    config: &MechanicalConfiguration,
    contours: &[Contour],
    map: &KeepoutMap,
) -> Option<MechanicalBattery> {
    let (min, max) = contour_bounds(contours);
    let center = Vec2 {
        x: (min.x + max.x) / 2.,
        y: (min.y + max.y) / 2.,
    };
    let margin = config.clearance.max(0.5);
    let pcb_bottom = map.pcb_bottom();
    let fits = |battery: &MechanicalBattery| {
        let points = battery_keepout(battery, margin);
        let bounds = points_bounds(&points);
        !map.overlaps_in_z_range(&points, bounds, pcb_bottom - battery.size.z, pcb_bottom)
            && polygon_within_contours(&points, contours)
    };
    for (long, short, z) in [(30., 20., 6.), (25., 15., 5.)] {
        let mut positions: Vec<_> = grid(contours, short / 2. + margin)
            .chain(std::iter::once(center))
            .collect();
        positions.sort_by(|a, b| {
            distance(*a, center)
                .total_cmp(&distance(*b, center))
                .then(a.x.total_cmp(&b.x))
                .then(a.y.total_cmp(&b.y))
        });
        for at in positions {
            for (x, y) in [(long, short), (short, long)] {
                // Route toward the nearest controller when possible. The exit is a
                // short clear length of cable past the cell, reserved with the pack.
                let mut exits = [
                    Vec2 {
                        x: at.x + x / 2. + 2.,
                        y: at.y,
                    },
                    Vec2 {
                        x: at.x - x / 2. - 2.,
                        y: at.y,
                    },
                    Vec2 {
                        x: at.x,
                        y: at.y + y / 2. + 2.,
                    },
                    Vec2 {
                        x: at.x,
                        y: at.y - y / 2. - 2.,
                    },
                ];
                if let Some(controller) = map.closest_controller(at) {
                    exits.sort_by(|a, b| {
                        distance(*a, controller).total_cmp(&distance(*b, controller))
                    });
                } else {
                    let edge = |point: Vec2| {
                        (point.x - min.x)
                            .min(max.x - point.x)
                            .min(point.y - min.y)
                            .min(max.y - point.y)
                    };
                    exits.sort_by(|a, b| edge(*a).total_cmp(&edge(*b)));
                }
                for cable_exit in exits {
                    let battery = MechanicalBattery {
                        at,
                        cable_exit,
                        size: Vec3 { x, y, z },
                        cable_width: Some(2.),
                    };
                    if fits(&battery) {
                        return Some(battery);
                    }
                }
            }
        }
    }
    None
}

pub(super) fn target_count(contours: &[Contour]) -> usize {
    let perimeter: f64 = contours
        .iter()
        .filter(|ring| !ring.hole)
        .map(|ring| ring_edges(ring).1)
        .sum();
    if perimeter < 100. {
        2
    } else if perimeter < 160. {
        3
    } else {
        (2. * (perimeter / 220.).round()).clamp(4., 12.) as usize
    }
}

pub(super) fn radial_wall(config: &MechanicalConfiguration) -> f64 {
    super::dfm::bottom_rules(config)
        .and_then(|rules| rules.boss_radial_wall)
        .map_or(1.9, |(clearance, _)| clearance)
}

fn quantized(at: Vec2) -> (i64, i64) {
    ((at.x * 1000.).round() as i64, (at.y * 1000.).round() as i64)
}

struct Candidate {
    at: Vec2,
    rim: bool,
    clean_upper: bool,
    margin: f64,
}

struct SearchRing<'a> {
    bounds: (Vec2, Vec2),
    contour: &'a Contour,
}

impl<'a> SearchRing<'a> {
    fn collect(contours: &'a [Contour]) -> Vec<Self> {
        contours
            .iter()
            .map(|contour| Self {
                bounds: points_bounds(&contour.points),
                contour,
            })
            .collect()
    }

    fn contains(rings: &[Self], at: Vec2) -> bool {
        let contains = |ring: &Self| {
            let (lo, hi) = ring.bounds;
            // Outside this half-open Y interval, no edge can cross the ray.
            at.y >= lo.y && at.y < hi.y && polygon_contains(&ring.contour.points, at)
        };
        rings
            .iter()
            .any(|ring| !ring.contour.hole && contains(ring))
            && !rings.iter().any(|ring| ring.contour.hole && contains(ring))
    }
}

pub(in crate::mechanical) struct MountSearch<'a> {
    pub(super) material: &'a [Contour],
    pub(super) pcb: Option<&'a [Contour]>,
    pub(super) keepouts: &'a KeepoutMap,
    pub(super) clearance: f64,
    pub(super) rim_margin: f64,
    /// When set (for under-PCB Tray standoffs), upper-layer keepouts check this
    /// smaller fastener radius and keycap envelopes are ignored because M2 screws
    /// fasten the PCB underneath the plate and keycaps.
    pub(super) upper_clearance: Option<f64>,
}

impl MountSearch<'_> {
    fn interstice_seeds(&self) -> Vec<Vec2> {
        if self.upper_clearance.is_none() {
            return Vec::new();
        }
        let centers: Vec<Vec2> = self
            .keepouts
            .entries()
            .iter()
            .filter(|entry| entry.kind == KeepoutKind::SwitchHousing)
            .map(|entry| {
                let (min, max) = crate::geometry2d::points_bounds(&entry.points);
                Vec2 {
                    x: (min.x + max.x) * 0.5,
                    y: (min.y + max.y) * 0.5,
                }
            })
            .collect();
        let mut seeds = Vec::new();
        for (i, a) in centers.iter().enumerate() {
            for b in &centers[i + 1..] {
                let dx = (b.x - a.x).abs();
                let dy = (b.y - a.y).abs();
                if (15.0..=24.0).contains(&dx) && (15.0..=24.0).contains(&dy) {
                    let mid = Vec2 {
                        x: (a.x + b.x) * 0.5,
                        y: (a.y + b.y) * 0.5,
                    };
                    for sy in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                        for sx in [-0.5, 0.0, 0.5] {
                            seeds.push(Vec2 {
                                x: mid.x + sx,
                                y: mid.y + sy,
                            });
                        }
                    }
                }
            }
        }
        seeds
    }

    pub(super) fn mounts(
        &self,
        hole_diameter: f64,
        radius: f64,
        count: usize,
        prefix: &str,
    ) -> Vec<Mount> {
        self.search_mounts(
            hole_diameter,
            radius,
            count,
            prefix,
            self.keepouts.occupied_range(),
            self.upper_clearance,
        )
    }

    /// Searches the specified Z span at the full boss radius.
    pub(super) fn mounts_in_z_range(
        &self,
        hole_diameter: f64,
        radius: f64,
        count: usize,
        prefix: &str,
        z_range: (f64, f64),
    ) -> Vec<Mount> {
        let (lo, hi) = z_range;
        if !lo.is_finite() || !hi.is_finite() || lo >= hi {
            return Vec::new();
        }
        self.search_mounts(hole_diameter, radius, count, prefix, z_range, None)
    }

    fn search_mounts(
        &self,
        hole_diameter: f64,
        radius: f64,
        count: usize,
        prefix: &str,
        (z_min, z_max): (f64, f64),
        upper_clearance: Option<f64>,
    ) -> Vec<Mount> {
        let setback = self.clearance.max(0.2);
        let (min, max) = contour_bounds(self.material);
        let center = Vec2 {
            x: (min.x + max.x) / 2.,
            y: (min.y + max.y) / 2.,
        };
        // Hoist per-ring bounds so the scan below prunes rings by AABB before
        // paying for segment-accurate edge distances.
        let material = SearchRing::collect(self.material);
        let pcb_rings = self.pcb.map(SearchRing::collect);
        let edge_min = |cached: &[SearchRing<'_>], at: Vec2| {
            let mut best = f64::INFINITY;
            for ring in cached {
                let (lo, hi) = ring.bounds;
                let dx = if at.x < lo.x {
                    lo.x - at.x
                } else if at.x > hi.x {
                    at.x - hi.x
                } else {
                    0.
                };
                let dy = if at.y < lo.y {
                    lo.y - at.y
                } else if at.y > hi.y {
                    at.y - hi.y
                } else {
                    0.
                };
                if dx * dx + dy * dy > best * best {
                    continue;
                }
                let distance = edge_distance(&ring.contour.points, at);
                if distance < best {
                    best = distance;
                }
            }
            best
        };
        let candidates: Vec<_> = grid(self.material, radius + setback)
            .chain(self.interstice_seeds())
            .filter_map(|at| {
                if !SearchRing::contains(&material, at) {
                    return None;
                }
                // Keepout rejection first: its per-entry AABB prefilter is
                // cheaper than the segment-accurate edge distance below.
                let clears_keepouts = if let Some(upper) = upper_clearance {
                    let pcb_bottom = self.keepouts.pcb_bottom();
                    self.keepouts.clear_circle_in_z_range(
                        at,
                        radius + setback,
                        z_min,
                        pcb_bottom,
                        &[KeepoutKind::KeycapEnvelope],
                    ) && self.keepouts.clear_circle_in_z_range(
                        at,
                        upper,
                        pcb_bottom,
                        z_max,
                        &[KeepoutKind::KeycapEnvelope],
                    )
                } else {
                    self.keepouts
                        .clear_circle_in_z_range(at, radius + setback, z_min, z_max, &[])
                };
                if !clears_keepouts {
                    return None;
                }
                let margin = edge_min(&material, at) - radius;
                if margin + 1e-7 < setback {
                    return None;
                }
                let rim = if let Some(rings) = &pcb_rings {
                    let pcb_edge = edge_min(rings, at);
                    let pcb_inside = SearchRing::contains(rings, at);
                    let rim =
                        margin >= self.rim_margin && !pcb_inside && pcb_edge >= radius + setback;
                    // Leave at least 0.8 mm of solid FR-4 edge web outside the closure hole.
                    const MIN_PCB_EDGE_WEB: f64 = 0.8;
                    if !rim
                        && (!pcb_inside || pcb_edge + 1e-7 < radius + setback + MIN_PCB_EDGE_WEB)
                    {
                        return None;
                    }
                    rim
                } else {
                    false
                };
                let clean_upper = match upper_clearance {
                    Some(_) => {
                        let screw_head = (hole_diameter * 0.5 + 0.9 + setback).max(radius);
                        self.keepouts
                            .clear_circle_in_z_range(at, screw_head, z_min, z_max, &[])
                    }
                    None => true,
                };
                Some(Candidate {
                    at,
                    rim,
                    clean_upper,
                    margin,
                })
            })
            .collect();
        let angle = |at: Vec2| (at.y - center.y).atan2(at.x - center.x);
        let angle_error = |a: f64, b: f64| {
            let delta = (a - b).abs() % std::f64::consts::TAU;
            delta.min(std::f64::consts::TAU - delta)
        };
        let mut desired = count;
        loop {
            let mut selected = Vec::<Mount>::new();
            for slot in 0..desired {
                let ideal = std::f64::consts::TAU * (slot as f64 + 0.5) / desired as f64;
                let spacing = 2. * radius + setback;
                let score = |candidate: &Candidate| {
                    let angular = angle_error(angle(candidate.at), ideal);
                    let bilateral = Vec2 {
                        x: 2. * center.x - candidate.at.x,
                        y: candidate.at.y,
                    };
                    let symmetry = selected
                        .iter()
                        .map(|mount| distance(mount.at, bilateral))
                        .fold(8.0_f64, f64::min);
                    let separation = selected
                        .iter()
                        .map(|mount| distance(mount.at, candidate.at))
                        .fold(25.0_f64, f64::min);
                    -4. * angular + 0.3 * candidate.margin.min(4.) - 0.08 * symmetry
                        + 0.04 * separation
                };
                let Some(best) = candidates
                    .iter()
                    .filter(|candidate| {
                        selected
                            .iter()
                            .all(|mount| distance(mount.at, candidate.at) >= spacing)
                    })
                    .max_by(|a, b| {
                        a.rim
                            .cmp(&b.rim)
                            .then_with(|| a.clean_upper.cmp(&b.clean_upper))
                            .then_with(|| score(a).total_cmp(&score(b)))
                            .then_with(|| quantized(b.at).cmp(&quantized(a.at)))
                    })
                else {
                    break;
                };
                selected.push(Mount {
                    id: format!("{prefix}{}", selected.len() + 1),
                    at: best.at,
                    kind: MountKind::Hole,
                    hole_diameter,
                    boss_diameter: Some(radius * 2.),
                    height: None,
                });
            }
            if selected.len() == desired {
                return selected;
            }
            // Rebalance all sectors after reducing the count, including the gap
            // where the original solution ran out of free positions.
            desired = selected.len();
        }
    }
}

/// Automatic tray standoffs, searched independently per physical PCB region.
///
/// Each closed outline (e.g. each Split 42 half) receives its own 3-4
/// non-collinear floor posts instead of sharing one global cap, so every half
/// is retained even when the halves resolve in a single assembly.
pub(super) fn tray_suspension_mounts(
    config: &MechanicalConfiguration,
    contours: &[Contour],
    keepouts: &KeepoutMap,
) -> Vec<Mount> {
    const HOLE_DIAMETER: f64 = 2.2;
    let setback = config.clearance.max(0.2);
    let radius = HOLE_DIAMETER / 2.0 + radial_wall(config);
    let driver_upper = crate::mechanical::compilers::TRAY_PLATE_DRIVER_HOLE_MM / 2.0
        + crate::mechanical_checks::minimum_web(config);
    let fallback_upper = HOLE_DIAMETER / 2.0 + setback;
    let mut mounts = Vec::new();
    for (region, ring) in contours.iter().filter(|ring| !ring.hole).enumerate() {
        let material = std::slice::from_ref(ring);
        let target = target_count(material).clamp(3, 4);
        let prefix = format!("{AUTO_SUSPENSION_PREFIX}{region}-");
        let preferred = MountSearch {
            material,
            pcb: None,
            keepouts,
            clearance: config.clearance,
            rim_margin: setback,
            upper_clearance: Some(driver_upper),
        }
        .mounts(HOLE_DIAMETER, radius, target, &prefix);
        if preferred.len() >= 3 {
            mounts.extend(preferred);
        } else {
            let fallback = MountSearch {
                material,
                pcb: None,
                keepouts,
                clearance: config.clearance,
                rim_margin: setback,
                upper_clearance: Some(fallback_upper),
            }
            .mounts(HOLE_DIAMETER, radius, target, &prefix);
            mounts.extend(if preferred.len() >= fallback.len() {
                preferred
            } else {
                fallback
            });
        }
    }
    mounts
}

pub(super) fn closures(
    config: &MechanicalConfiguration,
    pcb: &[Contour],
    material: &[Contour],
    keepouts: &KeepoutMap,
    height: f64,
) -> Vec<Mount> {
    let search = MountSearch {
        material,
        pcb: Some(pcb),
        keepouts,
        clearance: config.clearance,
        rim_margin: config
            .clearance
            .max(crate::mechanical_checks::minimum_wall(config)),
        upper_clearance: None,
    };
    let mut best = Vec::new();
    let count = target_count(pcb);
    // Legacy configurations used M2 clearance. A declared process
    // authorizes the larger tier, with M2 as the compact fallback.
    let tiers: &[f64] = if crate::mechanical_checks::bottom_process(config).is_some() {
        &[2.7, 2.2]
    } else {
        &[2.2]
    };
    for &hole in tiers {
        let radius = hole / 2. + radial_wall(config);
        let proposal = search.mounts(hole, radius, count, MOUNT_PROPOSAL_PREFIX);
        if proposal.len() > best.len() {
            best = proposal;
        }
        if best.len() == count {
            break;
        }
    }
    for mount in &mut best {
        mount.kind = MountKind::Boss;
        mount.height = Some(height);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry2d::inside_outline;
    use crate::test_support::rectangle;

    #[test]
    fn mount_search_preserves_outline_membership_at_ring_bounds() {
        let mut hole = rectangle(2., 3., 6., 8.);
        hole.hole = true;
        let mut touching_hole = rectangle(6., 5., 9., 8.);
        touching_hole.hole = true;
        let contours = [
            rectangle(0., 0., 12., 12.),
            rectangle(20., 2., 32., 10.),
            hole,
            touching_hole,
        ];
        let rings = SearchRing::collect(&contours);
        for x in [-1., 0., 2., 4., 6., 9., 12., 16., 20., 24., 32.] {
            for bound in [0_f64, 2., 3., 5., 8., 10., 12.] {
                for y in [bound.next_down(), bound, bound.next_up()] {
                    let at = Vec2 { x, y };
                    assert_eq!(
                        SearchRing::contains(&rings, at),
                        inside_outline(at, &contours),
                        "{at:?}",
                    );
                }
            }
        }
    }
}
