//! Optional cell-center height-map overlay for battery placement (Plan 09 Phase 3C).
//!
//! Caches sampled cells against [`BatteryHeightMapKey`] (which explicitly omits
//! `battery.at` so drags reuse the map), steps [`BatteryHeightMapJob`] in
//! bounded off-pointer batches, auto-degrades resolution if drag frames stall,
//! builds flat 6%-inset quad proxies with hatch patterns for non-feasible regions,
//! and renders a readable CSS-token legend.

use crate::mechanical_settings::format_cap_summary_mm;
use crate::placement_types::{BatteryHeightMapLegendView, battery_local_exit};
use boardstudio_core_mechanical::mechanical::battery_height_map::{
    BatteryHeightMapJob, HeightGrowthBand, HeightMapCell, HeightMapResolution, HeightMapSampleKind,
    HeightMapScaleSummary,
};
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    BATTERY_ITEM_ID, PlacementDraft, PlacementEvaluator, PlacementItem,
};
use boardstudio_model::model::{
    MechanicalBattery, MechanicalConfiguration, SharedEnclosureSpec, normalize_battery_angle_deg,
};
use boardstudio_web_host::renderer_host::{LiveProxy, SceneMeshEntry};
use boardstudio_web_ui_shared::ui::{
    badge::{Badge, BadgeSize, BadgeVariant},
    callout::{Callout, CalloutVariant},
};
use dioxus::prelude::*;
use std::io::{Result as IoResult, Write};
use std::rc::Rc;

/// Proxy mesh id emitted into [`LivePreviewBuffers::proxies`] for the height map.
pub(crate) const BATTERY_HEIGHT_MAP_PROXY_ID: &str = "live-proxy:battery-height-map";

/// Bounded batch size per off-pointer frame to stay under interactive frame budgets.
pub(crate) const HEIGHT_MAP_BATCH_SAMPLES: usize = 16;

const SLOW_DRAG_FRAME_MS: f64 = 14.0;
const SLOW_RAF_FRAME_MS: f64 = 22.0;
const SLOW_DRAG_STREAK_LIMIT: u8 = 3;
const CELL_INSET_SCALE: f32 = 0.94;
const HATCH_Z_LIFT_MM: f32 = 0.015;

#[derive(Clone, Copy)]
struct FnvHasher(u64);

impl Default for FnvHasher {
    fn default() -> Self {
        Self(0xcbf29ce484222325)
    }
}

impl FnvHasher {
    fn mix_bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }

    fn mix_u8(&mut self, value: u8) {
        self.mix_bytes(&[value]);
    }

    fn mix_bool(&mut self, value: bool) {
        self.mix_u8(u8::from(value));
    }

    fn mix_f64(&mut self, value: f64) {
        let q = quantize_mm(value);
        self.mix_bytes(&q.to_le_bytes());
    }

    fn finish(self) -> u64 {
        self.0
    }
}

impl Write for FnvHasher {
    fn write(&mut self, buf: &[u8]) -> IoResult<usize> {
        self.mix_bytes(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> IoResult<()> {
        Ok(())
    }
}

fn quantize_mm(value: f64) -> i64 {
    if !value.is_finite() {
        i64::MIN
    } else {
        // Fold -0.0 and sub-tenth-micrometre noise identically.
        ((value + 0.0) * 10_000.0).round() as i64
    }
}

fn quantize_opt_mm(value: Option<f64>) -> Option<i64> {
    value.filter(|v| v.is_finite()).map(quantize_mm)
}

/// Cache invalidation key for [`BatteryHeightMapJob`].
///
/// Intentionally excludes `battery.at` so moving the battery across candidate
/// centers reuses the completed or in-progress height map instead of rebuilding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatteryHeightMapKey {
    pub snapshot_revision: u64,
    pub base_construction_hash: u64,
    pub max_height_q: Option<i64>,
    pub accepted_height_q: Option<i64>,
    pub battery_hash: u64,
    pub peers_hash: u64,
}

impl BatteryHeightMapKey {
    /// Build a deterministic cache key from snapshot revision, enclosure config,
    /// accepted baseline height, draft peers, and non-XY battery attributes.
    pub fn from_inputs(
        snapshot_revision: u64,
        config: &MechanicalConfiguration,
        accepted_height_mm: Option<f64>,
        draft: &PlacementDraft,
        battery: &MechanicalBattery,
    ) -> Self {
        let mut construction = FnvHasher::default();
        construction.mix_bytes(config.board_id.as_bytes());
        construction.mix_f64(config.pcb_thickness);
        let shared = SharedEnclosureSpec::from_configuration(config);
        let _ = serde_json::to_writer(&mut construction, &shared);

        let mut bat_hash = FnvHasher::default();
        bat_hash.mix_f64(battery.size.x);
        bat_hash.mix_f64(battery.size.y);
        bat_hash.mix_f64(battery.size.z);
        bat_hash.mix_f64(normalize_battery_angle_deg(battery.angle_deg));
        let local_exit = battery_local_exit(battery);
        bat_hash.mix_f64(local_exit.x);
        bat_hash.mix_f64(local_exit.y);
        bat_hash.mix_bool(battery.cable_width.is_some());
        if let Some(cw) = battery.cable_width {
            bat_hash.mix_f64(cw);
        }
        bat_hash.mix_bool(battery.recess_in_wedge);
        bat_hash.mix_bool(battery.follow_underside);
        bat_hash.mix_bool(battery.recess_in_floor);
        if let Some(preset) = battery.preset.as_deref() {
            bat_hash.mix_bytes(preset.as_bytes());
        }

        let mut peer_candidates: Vec<_> = draft
            .candidates
            .iter()
            .filter(|c| c.item.id() != BATTERY_ITEM_ID)
            .collect();
        peer_candidates.sort_by(|a, b| a.item.id().cmp(b.item.id()));

        let mut peers_hash = FnvHasher::default();
        for candidate in peer_candidates {
            peers_hash.mix_bool(candidate.pinned);
            match &candidate.item {
                PlacementItem::Mount { mount, collection } => {
                    peers_hash.mix_u8(1);
                    peers_hash.mix_u8(*collection as u8);
                    let _ = serde_json::to_writer(&mut peers_hash, mount);
                }
                PlacementItem::GasketSupport { support } => {
                    peers_hash.mix_u8(2);
                    let _ = serde_json::to_writer(&mut peers_hash, support);
                }
                PlacementItem::MagneticRail { rail } => {
                    peers_hash.mix_u8(3);
                    let _ = serde_json::to_writer(&mut peers_hash, rail);
                }
                PlacementItem::Battery { .. } => {}
            }
        }
        let mut removed_ids: Vec<&str> = draft
            .removed_rails()
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        removed_ids.sort_unstable();
        for id in removed_ids {
            peers_hash.mix_u8(4);
            peers_hash.mix_bytes(id.as_bytes());
        }

        Self {
            snapshot_revision,
            base_construction_hash: construction.finish(),
            max_height_q: quantize_opt_mm(config.exterior_profile.max_height_mm),
            accepted_height_q: quantize_opt_mm(accepted_height_mm),
            battery_hash: bat_hash.finish(),
            peers_hash: peers_hash.finish(),
        }
    }
}

/// Reactive state consumed by the viewport live proxy builder and dock legend.
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryHeightMapOverlayState {
    pub enabled: bool,
    pub key: Option<BatteryHeightMapKey>,
    pub cells: Rc<[HeightMapCell]>,
    pub summary: Option<HeightMapScaleSummary>,
    pub resolution: HeightMapResolution,
    pub completed: usize,
    pub total: usize,
    pub complete: bool,
    pub paused_for_drag: bool,
    pub degraded_notice: Option<String>,
    pub accepted_height_mm: Option<f64>,
}

impl Default for BatteryHeightMapOverlayState {
    fn default() -> Self {
        Self {
            enabled: false,
            key: None,
            cells: Rc::from([]),
            summary: None,
            resolution: HeightMapResolution::Standard,
            completed: 0,
            total: 0,
            complete: false,
            paused_for_drag: false,
            degraded_notice: None,
            accepted_height_mm: None,
        }
    }
}

impl BatteryHeightMapOverlayState {
    /// Reset all overlay state when toggling off, cancelling, applying, or leaving scope.
    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    /// Project the dock legend view when the overlay is enabled.
    pub fn legend_view(&self) -> Option<BatteryHeightMapLegendView> {
        self.enabled.then(|| {
            let (mut low_growth_count, mut medium_growth_count, mut high_growth_count) =
                (0usize, 0usize, 0usize);
            for cell in self.cells.iter() {
                if let HeightMapSampleKind::Feasible { band, .. } = &cell.kind {
                    match band {
                        HeightGrowthBand::UnchangedOrThinner => {}
                        HeightGrowthBand::LowGrowth => low_growth_count += 1,
                        HeightGrowthBand::MediumGrowth => medium_growth_count += 1,
                        HeightGrowthBand::HighGrowth => high_growth_count += 1,
                    }
                }
            }
            BatteryHeightMapLegendView {
                enabled: self.enabled,
                resolution: self.resolution,
                completed: self.completed,
                total: self.total,
                complete: self.complete,
                paused_for_drag: self.paused_for_drag,
                degraded_notice: self.degraded_notice.clone(),
                summary: self.summary.clone(),
                low_growth_count,
                medium_growth_count,
                high_growth_count,
                accepted_height_mm: self.accepted_height_mm,
            }
        })
    }
}

struct ActiveHeightMapJob {
    evaluator: PlacementEvaluator,
    draft: PlacementDraft,
    max_height_mm: Option<f64>,
    job: BatteryHeightMapJob,
}

/// Mutable background batch runner kept outside `PlacementDraftSession` so
/// stepping never writes the session signal or re-renders drag handlers.
pub struct BatteryHeightMapRunner {
    pub generation: u64,
    pub frame_scheduled: bool,
    pub drag_active: bool,
    pub drag_probe_pending: bool,
    slow_sync_drag_frames: u8,
    slow_raf_drag_frames: u8,
    pub resolution: HeightMapResolution,
    pub degraded_notice: Option<String>,
    active: Option<ActiveHeightMapJob>,
}

impl Default for BatteryHeightMapRunner {
    fn default() -> Self {
        Self {
            generation: 0,
            frame_scheduled: false,
            drag_active: false,
            drag_probe_pending: false,
            slow_sync_drag_frames: 0,
            slow_raf_drag_frames: 0,
            resolution: HeightMapResolution::Standard,
            degraded_notice: None,
            active: None,
        }
    }
}

impl BatteryHeightMapRunner {
    /// Cancel any in-flight job, bump generation, and restore standard grid resolution.
    pub fn reset_all(&mut self, state: &mut BatteryHeightMapOverlayState) {
        self.generation = self.generation.wrapping_add(1);
        self.frame_scheduled = false;
        self.drag_active = false;
        self.drag_probe_pending = false;
        self.slow_sync_drag_frames = 0;
        self.slow_raf_drag_frames = 0;
        self.resolution = HeightMapResolution::Standard;
        self.degraded_notice = None;
        self.active = None;
        state.reset_all();
    }

    /// Clear active job on key invalidation while preserving auto-degraded resolution
    /// and active drag state.
    pub fn clear_for_rebuild(&mut self, state: &mut BatteryHeightMapOverlayState) {
        self.generation = self.generation.wrapping_add(1);
        self.frame_scheduled = false;
        self.drag_probe_pending = false;
        self.active = None;
        state.key = None;
        state.cells = Rc::from([]);
        state.summary = None;
        state.resolution = self.resolution;
        state.completed = 0;
        state.total = 0;
        state.complete = false;
        state.degraded_notice = self.degraded_notice.clone();
    }

    /// Drops buffered job data without touching reactive signals.
    pub(crate) fn clear_active_work(&mut self) {
        self.frame_scheduled = false;
        self.drag_probe_pending = false;
        self.active = None;
    }

    /// Cancels all pending callbacks and clears buffers when the controller scope tears down.
    pub(crate) fn retire_scope(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.drag_active = false;
        self.clear_active_work();
    }

    /// Initialize a fresh [`BatteryHeightMapJob`] for `key` and publish initial state.
    pub fn start_job(
        &mut self,
        key: BatteryHeightMapKey,
        evaluator: PlacementEvaluator,
        draft: PlacementDraft,
        max_height_mm: Option<f64>,
        state: &mut BatteryHeightMapOverlayState,
    ) -> bool {
        self.clear_for_rebuild(state);
        state.key = Some(key);
        let Some(job) = evaluator.start_battery_height_map(&draft, self.resolution) else {
            state.complete = true;
            state.summary = Some(HeightMapScaleSummary {
                max_height_limit_mm: max_height_mm,
                ..HeightMapScaleSummary::default()
            });
            return false;
        };
        state.accepted_height_mm = Some(job.accepted_height_mm());
        state.total = job.total_coarse_samples();
        state.completed = job.completed_coarse_samples();
        state.complete = job.is_complete();
        state.cells = Rc::from(job.cells());
        state.summary = Some(job.summary(max_height_mm));
        let incomplete = !job.is_complete();
        self.active = Some(ActiveHeightMapJob {
            evaluator,
            draft,
            max_height_mm,
            job,
        });
        incomplete
    }

    /// Advance up to `max_samples` in the active job; returns `true` while more work remains.
    pub fn step(&mut self, max_samples: usize, state: &mut BatteryHeightMapOverlayState) -> bool {
        if !state.enabled || state.paused_for_drag {
            return false;
        }
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        active
            .evaluator
            .step_battery_height_map(&active.draft, &mut active.job, max_samples);
        state.completed = active.job.completed_coarse_samples();
        state.total = active.job.total_coarse_samples();
        state.complete = active.job.is_complete();
        state.cells = Rc::from(active.job.cells());
        state.summary = Some(active.job.summary(active.max_height_mm));
        !state.complete
    }

    /// Whether an incomplete height-map job still has remaining cells to evaluate.
    pub fn has_pending_work(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| !active.job.is_complete())
    }

    /// Track synchronous drag frame duration and downgrade from `Standard` to `Degraded`
    /// after sustained slow frames while the overlay is active.
    pub fn record_drag_frame_ms(&mut self, elapsed_ms: f64, enabled: bool) -> bool {
        self.record_streak_sample(elapsed_ms, SLOW_DRAG_FRAME_MS, enabled, true)
    }

    /// Track full move-to-paint animation frame duration and downgrade from `Standard`
    /// to `Degraded` after sustained slow frames while the overlay is active.
    pub fn record_raf_frame_ms(&mut self, elapsed_ms: f64, enabled: bool) -> bool {
        self.record_streak_sample(elapsed_ms, SLOW_RAF_FRAME_MS, enabled, false)
    }

    fn record_streak_sample(
        &mut self,
        elapsed_ms: f64,
        threshold_ms: f64,
        enabled: bool,
        is_sync: bool,
    ) -> bool {
        if !enabled || !elapsed_ms.is_finite() || self.resolution == HeightMapResolution::Degraded {
            self.slow_sync_drag_frames = 0;
            self.slow_raf_drag_frames = 0;
            return false;
        }
        let counter = if is_sync {
            &mut self.slow_sync_drag_frames
        } else {
            &mut self.slow_raf_drag_frames
        };
        if elapsed_ms >= threshold_ms {
            *counter = counter.saturating_add(1);
            if *counter >= SLOW_DRAG_STREAK_LIMIT {
                self.resolution = HeightMapResolution::Degraded;
                self.degraded_notice =
                    Some("Coarser grid active after slow drag frames.".to_owned());
                self.active = None;
                self.slow_sync_drag_frames = 0;
                self.slow_raf_drag_frames = 0;
                return true;
            }
        } else {
            *counter = 0;
        }
        false
    }
}

fn cell_rgb(kind: &HeightMapSampleKind) -> Option<[f32; 3]> {
    match kind {
        HeightMapSampleKind::OutOfBounds => None,
        HeightMapSampleKind::Feasible { band, .. } => Some(match band {
            HeightGrowthBand::UnchangedOrThinner => [0.16, 0.72, 0.44],
            HeightGrowthBand::LowGrowth => [0.56, 0.76, 0.24],
            HeightGrowthBand::MediumGrowth => [0.88, 0.62, 0.16],
            HeightGrowthBand::HighGrowth => [0.92, 0.38, 0.14],
        }),
        HeightMapSampleKind::OverLimit { .. } => Some([0.86, 0.20, 0.22]),
        HeightMapSampleKind::Blocked => Some([0.55, 0.18, 0.24]),
        HeightMapSampleKind::Unknown { .. } => Some([0.46, 0.48, 0.56]),
    }
}

fn push_line(lines: &mut Vec<f32>, a: [f32; 3], b: [f32; 3]) {
    lines.extend_from_slice(&a);
    lines.extend_from_slice(&b);
}

fn push_cell_hatch(
    lines: &mut Vec<f32>,
    kind: &HeightMapSampleKind,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z_line: f32,
) {
    let mid_y = 0.5 * (y0 + y1);
    match kind {
        HeightMapSampleKind::OverLimit { .. } => {
            // Single diagonal hatch reads "exceeds limit" cleanly.
            push_line(lines, [x0, y0, z_line], [x1, y1, z_line]);
        }
        HeightMapSampleKind::Blocked => {
            // X cross-hatch distinguishes hard collision from OverLimit.
            push_line(lines, [x0, y0, z_line], [x1, y1, z_line]);
            push_line(lines, [x0, y1, z_line], [x1, y0, z_line]);
        }
        HeightMapSampleKind::Unknown { .. } => {
            // Horizontal bar + outline separates unknown access/geometry.
            push_line(lines, [x0, mid_y, z_line], [x1, mid_y, z_line]);
            push_line(lines, [x0, y0, z_line], [x1, y0, z_line]);
            push_line(lines, [x1, y0, z_line], [x1, y1, z_line]);
            push_line(lines, [x1, y1, z_line], [x0, y1, z_line]);
            push_line(lines, [x0, y1, z_line], [x0, y0, z_line]);
        }
        _ => {}
    }
}

/// Build one flat discrete-quad [`LiveProxy`] from height-map cells.
///
/// Returns `None` when there are zero renderable cells or `z_mm` is non-finite,
/// because the renderer rejects empty triangle buffers.
pub fn build_height_map_proxy(cells: &[HeightMapCell], z_mm: f64) -> Option<LiveProxy> {
    if !z_mm.is_finite() || cells.is_empty() {
        return None;
    }
    let z = z_mm as f32;
    let z_line = z + HATCH_Z_LIFT_MM;
    let mut positions = Vec::with_capacity(cells.len() * 18);
    let mut normals = Vec::with_capacity(cells.len() * 18);
    let mut colors = Vec::with_capacity(cells.len() * 18);
    let mut lines = Vec::new();

    for cell in cells {
        let Some(rgb) = cell_rgb(&cell.kind) else {
            continue;
        };
        if !cell.center.is_finite() || !cell.half_size_mm.is_finite() || cell.half_size_mm <= 0.0 {
            continue;
        }
        let half = (cell.half_size_mm as f32) * CELL_INSET_SCALE;
        let cx = cell.center.x as f32;
        let cy = cell.center.y as f32;
        let (x0, x1) = (cx - half, cx + half);
        let (y0, y1) = (cy - half, cy + half);
        let quad = [
            [x0, y0, z],
            [x1, y0, z],
            [x1, y1, z],
            [x0, y0, z],
            [x1, y1, z],
            [x0, y1, z],
        ];
        for vertex in quad {
            positions.extend_from_slice(&vertex);
            normals.extend_from_slice(&[0.0, 0.0, 1.0]);
            colors.extend_from_slice(&rgb);
        }
        push_cell_hatch(&mut lines, &cell.kind, x0, y0, x1, y1, z_line);
    }

    if positions.is_empty() {
        return None;
    }
    let mesh = SceneMeshEntry {
        id: BATTERY_HEIGHT_MAP_PROXY_ID.to_owned(),
        name: None,
        color: None,
        explosion_group: None,
        positions: positions.into(),
        normals: normals.into(),
        colors: Some(colors.into()),
        lines: (!lines.is_empty()).then(|| lines.into()),
        edge_starts: None,
        edge_ends: None,
    };
    Some(LiveProxy {
        id: BATTERY_HEIGHT_MAP_PROXY_ID.to_owned(),
        mesh,
    })
}

fn format_band_mm(value: f64) -> String {
    format!("{:.2} mm", value)
}

#[derive(Clone, PartialEq)]
struct LegendBandEntry {
    label: &'static str,
    range: String,
    swatch_style: &'static str,
    count: usize,
}

fn legend_entries(legend: &BatteryHeightMapLegendView) -> Vec<LegendBandEntry> {
    let summary = legend.summary.as_ref();
    let over_limit_range = match summary.and_then(|s| s.max_height_limit_mm) {
        Some(limit) if limit.is_finite() => {
            format!("> {} mm", format_cap_summary_mm(limit))
        }
        _ => "Over height cap".to_owned(),
    };
    vec![
        LegendBandEntry {
            label: "No growth",
            range: "≤ 0.00 mm vs accepted".to_owned(),
            swatch_style: "background: var(--success);",
            count: summary.map_or(0, |s| s.unchanged_count),
        },
        LegendBandEntry {
            label: "Low growth",
            range: "+0.01–1.50 mm".to_owned(),
            swatch_style: "background: color-mix(in srgb, var(--success) 55%, var(--warning));",
            count: legend.low_growth_count,
        },
        LegendBandEntry {
            label: "Medium growth",
            range: "+1.50–3.00 mm".to_owned(),
            swatch_style: "background: var(--warning);",
            count: legend.medium_growth_count,
        },
        LegendBandEntry {
            label: "High growth",
            range: "≥ +3.00 mm".to_owned(),
            swatch_style: "background: color-mix(in srgb, var(--warning) 45%, var(--destructive));",
            count: legend.high_growth_count,
        },
        LegendBandEntry {
            label: "Over limit",
            range: over_limit_range,
            swatch_style: "background: repeating-linear-gradient(135deg, var(--destructive), var(--destructive) 3px, var(--destructive-light) 3px, var(--destructive-light) 6px);",
            count: summary.map_or(0, |s| s.over_limit_count),
        },
        LegendBandEntry {
            label: "Blocked",
            range: "Cross-hatched · conflict".to_owned(),
            swatch_style: "background: repeating-linear-gradient(45deg, var(--destructive-dark), var(--destructive-dark) 2px, transparent 2px, transparent 5px), repeating-linear-gradient(135deg, var(--destructive-dark), var(--destructive-dark) 2px, var(--muted) 2px, var(--muted) 5px);",
            count: summary.map_or(0, |s| s.blocked_count),
        },
        LegendBandEntry {
            label: "Unknown",
            range: "Bordered · unverified access".to_owned(),
            swatch_style: "background: repeating-linear-gradient(0deg, var(--muted-foreground), var(--muted-foreground) 2px, var(--secondary) 2px, var(--secondary) 5px);",
            count: summary.map_or(0, |s| s.unknown_count),
        },
    ]
}

/// Dock legend and status card rendered when the battery height-map overlay is active.
#[component]
pub fn BatteryHeightMapLegend(legend: BatteryHeightMapLegendView) -> Element {
    if !legend.enabled {
        return rsx! {};
    }
    let resolution_label = match legend.resolution {
        HeightMapResolution::Standard => "Fine grid",
        HeightMapResolution::Degraded => "Coarse grid",
    };
    let status_text = if legend.paused_for_drag {
        format!(
            "Paused while dragging ({}/{})",
            legend.completed, legend.total
        )
    } else if !legend.complete && legend.total > 0 {
        format!("Sampling ({}/{})…", legend.completed, legend.total)
    } else if legend.total == 0 {
        "No valid sample grid".to_owned()
    } else {
        format!("{} cells sampled", legend.total)
    };
    let entries = legend_entries(&legend);
    let range_text = legend.summary.as_ref().and_then(|s| {
        let (min_h, max_h) = (s.min_height_mm?, s.max_height_mm?);
        let base = format!(
            "Feasible enclosure height: {} – {}",
            format_band_mm(min_h),
            format_band_mm(max_h)
        );
        match s.max_height_limit_mm.filter(|l| l.is_finite()) {
            Some(limit) => Some(format!(
                "{base} (limit {} mm)",
                format_cap_summary_mm(limit)
            )),
            None => Some(base),
        }
    });

    rsx! {
        div {
            "data-testid": "battery-height-map-legend",
            class: "grid min-w-0 gap-2 rounded-lg border border-border-strong bg-card p-2.5 text-xs text-foreground",
            role: "region",
            "aria-label": "Battery height map legend",
            div { class: "flex min-w-0 flex-wrap items-center justify-between gap-1.5",
                span { class: "font-semibold text-foreground", "Height map" }
                div { class: "flex flex-wrap items-center gap-1.5",
                    Badge { variant: BadgeVariant::Secondary, size: BadgeSize::Sm,
                        "{resolution_label}"
                    }
                    span { class: "text-[0.7rem] text-muted-foreground", "aria-live": "polite",
                        "{status_text}"
                    }
                }
            }
            if let Some(notice) = legend.degraded_notice.as_deref() {
                Callout { variant: CalloutVariant::Warning,
                    span { "data-testid": "battery-height-map-degraded", "{notice}" }
                }
            }
            if let Some(range) = range_text {
                p { class: "m-0 text-[0.72rem] font-medium text-foreground", "{range}" }
            }
            ul { class: "m-0 grid min-w-0 list-none gap-1 p-0",
                for entry in entries {
                    li { key: "{entry.label}", class: "flex min-w-0 items-center justify-between gap-2",
                        span { class: "flex min-w-0 items-center gap-1.5",
                            span {
                                class: "inline-block size-3 shrink-0 rounded-[2px] border border-border-strong",
                                style: "{entry.swatch_style}",
                                "aria-hidden": "true",
                            }
                            span { class: "font-medium", "{entry.label}" }
                        }
                        span { class: "truncate text-right text-[0.7rem] text-muted-foreground",
                            "{entry.range}"
                            if entry.count > 0 { " ({entry.count})" }
                        }
                    }
                }
            }
            p { class: "m-0 text-[0.6875rem] leading-snug text-muted-foreground",
                "Samples cell centers for current angle and cable exit; dragging checks your exact pointer spot against all peers."
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::cad_presentation::test_support::{
        contains_rendered_substring, contains_rendered_text, has_rendered_attr,
    };
    use boardstudio_core_mechanical::mechanical::profiles::empty_assembly;
    use boardstudio_model::model::{
        EnclosureArchitecture, MechanicalConfiguration, TrayProfile, Vec2, Vec3,
    };
    use boardstudio_web_runtime::test_support::default_mech_config;

    fn test_battery(at: Vec2, angle_deg: f64, exit: Vec2) -> MechanicalBattery {
        MechanicalBattery {
            cable_width: Some(4.0),
            size: Vec3 {
                x: 20.0,
                y: 30.0,
                z: 4.0,
            },
            at,
            cable_exit: exit,
            angle_deg,
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            preset: None,
            placement: boardstudio_model::model::BatteryPlacement::Manual,
        }
    }

    fn test_config(
        battery: MechanicalBattery,
        max_height_mm: Option<f64>,
    ) -> MechanicalConfiguration {
        let mut cfg = default_mech_config("board");
        cfg.architecture = EnclosureArchitecture::Tray {
            profile: TrayProfile::Recessed,
            rim_height_mm: None,
        };
        cfg.battery = Some(battery);
        cfg.exterior_profile.max_height_mm = max_height_mm;
        cfg
    }

    #[test]
    fn key_ignores_battery_center_moves_and_invalidates_on_angle_exit_or_cap() {
        let b1 = test_battery(Vec2 { x: 10.0, y: 10.0 }, 0.0, Vec2 { x: 22.0, y: 10.0 });
        let cfg = test_config(b1.clone(), Some(20.0));
        let assembly = empty_assembly(1, &[]);
        let draft = PlacementDraft::from_accepted(&cfg, &assembly);

        let k_start = BatteryHeightMapKey::from_inputs(1, &cfg, Some(18.0), &draft, &b1);

        // Rigidity-preserving translation keeps the local exit identical even as world cable_exit shifts.
        let b_moved = test_battery(Vec2 { x: 42.5, y: 63.0 }, 0.0, Vec2 { x: 54.5, y: 63.0 });
        let k_moved = BatteryHeightMapKey::from_inputs(1, &cfg, Some(18.0), &draft, &b_moved);
        assert_eq!(k_start, k_moved, "moving battery.at must preserve map key");

        let b_rotated = test_battery(Vec2 { x: 42.5, y: 63.0 }, 15.0, Vec2 { x: 54.5, y: 63.0 });
        assert_ne!(
            k_start,
            BatteryHeightMapKey::from_inputs(1, &cfg, Some(18.0), &draft, &b_rotated)
        );

        let b_exit = test_battery(Vec2 { x: 42.5, y: 63.0 }, 0.0, Vec2 { x: 42.5, y: 80.0 });
        assert_ne!(
            k_start,
            BatteryHeightMapKey::from_inputs(1, &cfg, Some(18.0), &draft, &b_exit)
        );

        let cfg_cap = test_config(b1.clone(), Some(19.0));
        assert_ne!(
            k_start,
            BatteryHeightMapKey::from_inputs(1, &cfg_cap, Some(18.0), &draft, &b1)
        );

        let mut b_floor = b1.clone();
        b_floor.recess_in_floor = true;
        assert_ne!(
            k_start,
            BatteryHeightMapKey::from_inputs(1, &cfg, Some(18.0), &draft, &b_floor)
        );
    }

    #[test]
    fn proxy_returns_none_for_empty_and_emits_inset_quads_and_hatch_lines() {
        assert!(build_height_map_proxy(&[], -3.0).is_none());
        let oob_only = [HeightMapCell {
            center: Vec2 { x: 10.0, y: 10.0 },
            half_size_mm: 2.0,
            kind: HeightMapSampleKind::OutOfBounds,
            refined: false,
        }];
        assert!(build_height_map_proxy(&oob_only, -3.0).is_none());

        let cells = [
            HeightMapCell {
                center: Vec2 { x: 10.0, y: 10.0 },
                half_size_mm: 2.0,
                kind: HeightMapSampleKind::Feasible {
                    height_mm: 18.0,
                    delta_mm: 0.0,
                    band: HeightGrowthBand::UnchangedOrThinner,
                    recessed_in_wedge: false,
                },
                refined: false,
            },
            HeightMapCell {
                center: Vec2 { x: 14.0, y: 10.0 },
                half_size_mm: 2.0,
                kind: HeightMapSampleKind::OverLimit {
                    required_mm: 21.0,
                    limit_mm: 20.0,
                },
                refined: true,
            },
            HeightMapCell {
                center: Vec2 { x: 18.0, y: 10.0 },
                half_size_mm: 2.0,
                kind: HeightMapSampleKind::Blocked,
                refined: false,
            },
            HeightMapCell {
                center: Vec2 { x: 22.0, y: 10.0 },
                half_size_mm: 2.0,
                kind: HeightMapSampleKind::Unknown {
                    owner_id: "u1".to_owned(),
                },
                refined: false,
            },
        ];
        let proxy = build_height_map_proxy(&cells, -4.0).expect("non-empty proxy");
        assert_eq!(proxy.id, BATTERY_HEIGHT_MAP_PROXY_ID);
        assert_eq!(proxy.mesh.positions.len(), 4 * 18);
        assert!(
            proxy
                .mesh
                .colors
                .as_ref()
                .is_some_and(|c| c.len() == 4 * 18)
        );
        // OverLimit (1 line) + Blocked (2 lines) + Unknown (5 lines) = 8 lines * 6 floats.
        assert_eq!(proxy.mesh.lines.as_ref().map(|l| l.len()), Some(8 * 6));
        // Confirm 6% inset around x=10, half=2 => x0 = 10 - 1.88 = 8.12.
        assert!((proxy.mesh.positions[0] - 8.12).abs() < 1e-4);
    }

    #[test]
    fn slow_drag_frames_degrade_resolution_without_oscillating() {
        let mut runner = BatteryHeightMapRunner::default();
        assert_eq!(runner.resolution, HeightMapResolution::Standard);
        assert!(!runner.record_drag_frame_ms(16.0, true));
        assert!(!runner.record_drag_frame_ms(18.0, true));
        assert!(runner.record_drag_frame_ms(15.0, true));
        assert_eq!(runner.resolution, HeightMapResolution::Degraded);
        assert!(runner.degraded_notice.is_some());
        assert!(!runner.record_drag_frame_ms(2.0, true));
        assert_eq!(runner.resolution, HeightMapResolution::Degraded);

        // Interleaved fast sync handlers + slow RAF probes must track independent streaks and degrade.
        let mut raf_runner = BatteryHeightMapRunner::default();
        for _ in 0..2 {
            assert!(!raf_runner.record_drag_frame_ms(5.0, true));
            assert!(!raf_runner.record_raf_frame_ms(26.0, true));
            assert_eq!(raf_runner.resolution, HeightMapResolution::Standard);
        }
        assert!(!raf_runner.record_drag_frame_ms(5.0, true));
        assert!(raf_runner.record_raf_frame_ms(26.0, true));
        assert_eq!(raf_runner.resolution, HeightMapResolution::Degraded);
    }

    #[test]
    fn legend_renders_readable_mm_bands_limit_and_exact_pointer_caveat() {
        #[component]
        fn Harness() -> Element {
            rsx! {
                BatteryHeightMapLegend {
                    legend: BatteryHeightMapLegendView {
                        enabled: true,
                        resolution: HeightMapResolution::Degraded,
                        completed: 12,
                        total: 12,
                        complete: true,
                        paused_for_drag: false,
                        degraded_notice: Some("Coarser grid active after slow drag frames.".to_owned()),
                        summary: Some(HeightMapScaleSummary {
                            min_height_mm: Some(18.0),
                            max_height_mm: Some(21.4),
                            max_height_limit_mm: Some(20.06),
                            unchanged_count: 5,
                            growth_count: 3,
                            over_limit_count: 2,
                            blocked_count: 1,
                            unknown_count: 1,
                        }),
                        low_growth_count: 2,
                        medium_growth_count: 1,
                        high_growth_count: 0,
                        accepted_height_mm: Some(18.0),
                    }
                }
            }
        }
        let mut dom = VirtualDom::new(Harness);
        dom.rebuild_to_vec();
        assert!(has_rendered_attr(
            &dom,
            "data-testid",
            "battery-height-map-legend"
        ));
        assert!(contains_rendered_text(&dom, "Coarse grid"));
        assert!(contains_rendered_substring(&dom, "18.00 mm"));
        assert!(contains_rendered_substring(&dom, "21.40 mm"));
        assert!(contains_rendered_substring(&dom, "20.06"));
        assert!(contains_rendered_text(
            &dom,
            "Coarser grid active after slow drag frames."
        ));
        assert!(contains_rendered_substring(&dom, "Samples cell centers"));
    }
}
