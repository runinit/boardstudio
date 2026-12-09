//! Plan support groups on usable straight runs, independently of compass-side quotas.
use super::super::shared::*;
use super::constants::*;
use crate::model::*;

/// Slack for comparing accumulated run lengths, so a one-ulp coordinate change cannot flip a threshold.
const LENGTH_EPSILON: f64 = 1e-6;

pub(super) type Run = StraightRailRun;

pub(super) fn runs(region: &Region) -> Vec<Run> {
    straight_rail_runs(&region.id, &region.tracks)
}

pub(super) fn tracks(ring: &Contour, id: &str) -> Vec<MechanicalGasketTrack> {
    let (lengths, perimeter) = ring_edges(ring);
    let mut travelled = 0.;
    ring.points
        .iter()
        .enumerate()
        .filter(|(i, _)| lengths[*i] > 0.)
        .map(|(i, a)| {
            let b = ring.points[(i + 1) % ring.points.len()];
            let start_anchor = travelled / perimeter;
            travelled += lengths[i];
            MechanicalGasketTrack {
                region_id: id.into(),
                start: *a,
                end: b,
                start_anchor,
                end_anchor: travelled / perimeter,
            }
        })
        .collect()
}

pub(super) fn closure_ring(ring: &Contour) -> Contour {
    let region = Region {
        id: String::new(),
        key: String::new(),
        tracks: tracks(ring, ""),
    };
    // Each chord represents one uninterrupted straight run. Step that span
    // once so a tessellation vertex cannot consume the closure's edge margin.
    Contour {
        hole: false,
        points: runs(&region).iter().map(|run| run.points[0]).collect(),
    }
}

pub(super) struct ClosurePlacement {
    runs: Vec<Run>,
    perimeter: f64,
}

impl ClosurePlacement {
    pub(super) fn new(ring: &Contour) -> Self {
        let region = Region {
            id: String::new(),
            key: String::new(),
            tracks: tracks(ring, ""),
        };
        let runs = runs(&region);
        let perimeter = runs.iter().map(|run| run.span).sum();
        Self { runs, perimeter }
    }

    pub(super) fn select<'a>(
        &self,
        available: impl Iterator<Item = &'a Candidate> + Clone,
        margin: f64,
        target: f64,
        end_search_radius: f64,
    ) -> Option<Candidate> {
        available
            .clone()
            .filter_map(|c| {
                self.runs.iter().find_map(|run| {
                    let anchor = if c.anchor < run.start_anchor {
                        c.anchor + 1.
                    } else {
                        c.anchor
                    };
                    let along = (anchor - run.start_anchor) / (run.end_anchor - run.start_anchor)
                        * run.span;
                    // Prefer nearby run ends, but never pull a target across a long
                    // side merely to keep that run free for pads.
                    let delta = (c.anchor - target).abs();
                    let target_distance = delta.min(1. - delta) * self.perimeter;
                    (run.span + LENGTH_EPSILON >= 30.
                        && target_distance <= end_search_radius
                        && along >= -LENGTH_EPSILON
                        && along <= run.span + LENGTH_EPSILON
                        && along.min(run.span - along) <= margin + 1. + LENGTH_EPSILON)
                        .then_some((c, target_distance + run.span / 2.))
                })
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(candidate, _)| candidate)
            .or_else(|| {
                available.min_by(|a, b| {
                    anchor_distance(a.anchor, target).total_cmp(&anchor_distance(b.anchor, target))
                })
            })
            .cloned()
    }
}

fn side(candidate: &Candidate) -> usize {
    if candidate.normal.x.abs() > candidate.normal.y.abs() {
        if candidate.normal.x > 0. { 0 } else { 1 }
    } else if candidate.normal.y > 0. {
        2
    } else {
        3
    }
}

fn group(
    region: &Region,
    run: &Run,
    count: usize,
    lengths: &[f64],
    margins: (f64, f64),
    occupied: &[(Candidate, f64)],
    fits: &impl Fn(&Candidate, f64, &[(Candidate, f64)]) -> bool,
) -> Option<Vec<(Candidate, f64)>> {
    let (start_margin, end_margin) = margins;
    let cell = run.span / count as f64;
    let shortest = *lengths.last()?;
    let min_offset = (start_margin - (cell - shortest) / 2.).ceil() as isize;
    let max_offset = ((cell - shortest) / 2. - end_margin).floor() as isize;
    if min_offset > max_offset {
        return None;
    }
    let mut integer_offsets: Vec<isize> = (min_offset..=max_offset).collect();
    // Try centered first, then symmetric outward (positive before negative).
    integer_offsets.sort_unstable_by_key(|&offset| (offset.unsigned_abs(), offset < 0));
    let offsets: Vec<f64> = integer_offsets
        .into_iter()
        .map(|step| step as f64)
        .collect();
    let mut options: Vec<_> = lengths
        .iter()
        .flat_map(|length| offsets.iter().map(move |offset| (*length, *offset)))
        .enumerate()
        .collect();
    options.sort_unstable_by(|(a_index, (la, oa)), (b_index, (lb, ob))| {
        let primary = if count > 1 {
            oa.abs().total_cmp(&ob.abs()).then_with(|| lb.total_cmp(la))
        } else {
            (lb - 2. * ob.abs()).total_cmp(&(la - 2. * oa.abs()))
        };
        // Equal search priority keeps generation order (positive offsets first).
        primary.then_with(|| a_index.cmp(b_index))
    });
    for (_, (length, offset)) in options {
        let half_slack = (cell - length) / 2.;
        if offset < start_margin - half_slack - 1e-9 || offset > half_slack - end_margin + 1e-9 {
            continue;
        }
        let mut pads = vec![];
        for index in 0..count {
            let fraction = ((index as f64 + 0.5) * cell + offset) / run.span;
            let candidate = on_track(
                region,
                (run.start_anchor + (run.end_anchor - run.start_anchor) * fraction).rem_euclid(1.),
            )?;
            let all: Vec<_> = occupied.iter().chain(pads.iter()).cloned().collect();
            if !fits(&candidate, length, &all) {
                break;
            }
            pads.push((candidate, length));
        }
        if pads.len() == count {
            return Some(pads);
        }
    }
    None
}

pub(super) fn plan(
    region: &Region,
    budget: Option<usize>,
    lengths: &[f64],
    margins: (f64, f64),
    pinned: &[Candidate],
    fits: impl Fn(&Candidate, f64, &[(Candidate, f64)]) -> bool,
) -> Vec<(Candidate, f64)> {
    let limit = budget.unwrap_or(MAX_SUPPORTS.saturating_sub(pinned.len()));
    let mut remaining: Vec<(usize, Run)> = runs(region).into_iter().enumerate().collect();
    // A pinned support owns its run. It must not be silently moved or crowded.
    remaining.retain(|(_, run)| {
        !pinned.iter().any(|p| {
            let anchor = if p.anchor < run.start_anchor {
                p.anchor + 1.
            } else {
                p.anchor
            };
            anchor >= run.start_anchor && anchor <= run.end_anchor
        })
    });
    let mut selected: Vec<(Run, Vec<(Candidate, f64)>)> = vec![];
    let mut covered: Vec<_> = pinned.iter().map(side).collect();
    while !remaining.is_empty() {
        remaining.sort_unstable_by(|(a_index, a), (b_index, b)| {
            let covered_run = |run: &Run| {
                on_track(
                    region,
                    ((run.start_anchor + run.end_anchor) / 2.).rem_euclid(1.),
                )
                .is_some_and(|c| covered.contains(&side(&c)))
            };
            covered_run(a)
                .cmp(&covered_run(b))
                .then_with(|| b.span.total_cmp(&a.span))
                .then_with(|| a_index.cmp(b_index))
        });
        let (_, run) = remaining.remove(0);
        let occupied: Vec<_> = selected
            .iter()
            .flat_map(|(_, pads)| pads.iter().cloned())
            .collect();
        let available = limit.saturating_sub(occupied.len());
        if available == 0 {
            break;
        }
        let desired = if budget.is_some() {
            1
        } else {
            ((run.span - margins.0 - margins.1) / lengths[0])
                .ceil()
                .max(1.) as usize
        };
        for count in (1..=desired.min(available)).rev() {
            if let Some(pads) = group(region, &run, count, lengths, margins, &occupied, &fits) {
                covered.extend(pads.iter().map(|(c, _)| side(c)));
                selected.push((run, pads));
                break;
            }
        }
    }
    // An explicit count subdivides the least-supported runs instead of filling a side quota.
    while budget.is_some() && selected.iter().map(|(_, pads)| pads.len()).sum::<usize>() < limit {
        let mut order: Vec<_> = (0..selected.len()).collect();
        order.sort_unstable_by(|&a, &b| {
            (selected[b].0.span / (selected[b].1.len() + 1) as f64)
                .total_cmp(&(selected[a].0.span / (selected[a].1.len() + 1) as f64))
                .then_with(|| a.cmp(&b))
        });
        let mut added = false;
        for index in order {
            let occupied: Vec<_> = selected
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .flat_map(|(_, (_, pads))| pads.iter().cloned())
                .collect();
            let (run, pads) = &selected[index];
            if let Some(next) = group(
                region,
                run,
                pads.len() + 1,
                lengths,
                margins,
                &occupied,
                &fits,
            ) {
                selected[index].1 = next;
                added = true;
                break;
            }
        }
        if !added {
            break;
        }
    }
    selected.into_iter().flat_map(|(_, pads)| pads).collect()
}
