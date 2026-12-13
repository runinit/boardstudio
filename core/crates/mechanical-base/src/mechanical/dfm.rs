//! JLCPCB capability screening for the generated case geometry.

use super::profiles::default_material;
use super::rules::{JLC_DFM_VERSION, LEGACY_DFM_VERSION, body_process_record};
use crate::case::readers::{
    BodyDetails, OpFeatureDetail as FeatureDetail, OpFeatureKind, RegionDetails,
};
use crate::geometry::{
    ensure_ccw, ensure_cw, miter_offset_path, overlay_non_zero, tessellate_exact_ring,
};
use crate::geometry2d::{
    BooleanOverlayRule, FloatPath, aabbs_overlap, as_ccw, bounds_min_distance, cross, distance,
    non_zero_difference, point_ring_distance, point_segment_distance, points_bounds, polygon_path,
    polygon_within_contours, regular_polygon, ring_distance, shapes_ref_to_contours,
};
use crate::model::*;
use boardstudio_contracts::{polygon_contains, polygon_signed_area};

pub const LEGACY_VERSION: &str = LEGACY_DFM_VERSION;
pub const JLC_VERSION: &str = JLC_DFM_VERSION;
const EPSILON: f64 = 1e-7;
/// Minimum solid wall/floor/roof for blind magnet rails and pockets (mm).
const MIN_MAGNET_BLIND_WALL_MM: f64 = 1.0;

mod rules;
pub use rules::DfmRuleSet;
use rules::Minimum;

struct Process<'a> {
    profile: ManufacturingProcessProfile,
    material: &'a str,
    strict: bool,
}

fn process<'a>(config: &'a MechanicalConfiguration, part_id: &str) -> Option<Process<'a>> {
    let record = body_process_record(config, part_id);
    let method = record.map_or(&config.method, |p| &p.method);
    let material = record.map_or_else(|| default_material(part_id, method), |p| &p.material);
    let profile = record
        .and_then(|p| p.profile)
        .filter(|p| p.method() == *method)
        .or_else(|| ManufacturingProcessProfile::from_material(method, material))?;
    let strict =
        record.is_some_and(|p| p.profile.is_some() || p.constraints_version == JLC_VERSION);
    Some(Process {
        profile,
        material,
        strict,
    })
}

pub fn bottom_rules(config: &MechanicalConfiguration) -> Option<DfmRuleSet> {
    let process = process(config, "bottom")?;
    process
        .strict
        .then(|| DfmRuleSet::for_profile(process.profile))
}

pub fn process_profile(
    config: &MechanicalConfiguration,
    part_id: &str,
) -> Option<ManufacturingProcessProfile> {
    process(config, part_id).map(|entry| entry.profile)
}

pub fn cavity_corner_radius(
    config: &MechanicalConfiguration,
    part_id: &str,
    depth: f64,
) -> Option<f64> {
    let process = process(config, part_id)?;
    let tool = DfmRuleSet::for_profile(process.profile).pocket_tool?;
    process.strict.then(|| {
        tool.radius
            .1
            .max((10.0 * depth / tool.depth_to_radius).ceil() / 10.0)
    })
}

/// A mitered 90 degree pocket needs this much offset before the cutter rounds it.
pub fn cavity_clearance(clearance: f64, radius: Option<f64>) -> f64 {
    radius.map_or(clearance, |r| {
        clearance.max(r * (std::f64::consts::SQRT_2 - 1.0) + 0.1)
    })
}

struct BodyCheck<'a> {
    body: &'a CaseBody,
    process: Process<'a>,
    rules: DfmRuleSet,
    findings: &'a mut Vec<Finding>,
}

fn bounds_can_narrow_web(a: (Vec2, Vec2), b: (Vec2, Vec2), web: f64) -> bool {
    let ((a_min, a_max), (b_min, b_max)) = (a, b);
    // Either axis alone can rule out most pairs on a dense plate. Keep the
    // existing Euclidean bound and exact distance for nearby diagonal pairs.
    !(a_min.x - b_max.x > web
        || b_min.x - a_max.x > web
        || a_min.y - b_max.y > web
        || b_min.y - a_max.y > web
        || bounds_min_distance(a, b) >= web)
}

fn emit_case_finding(
    findings: &mut Vec<Finding>,
    part_id: &str,
    code: &str,
    feature: Option<&str>,
    severity: Severity,
    message: String,
) {
    let mut target_ids = vec![part_id.to_owned()];
    let mut id = format!("mechanical:dfm:{code}:{part_id}");
    if let Some(feature) = feature {
        target_ids.push(feature.into());
        id = format!("{id}:{feature}");
    }
    findings.push(Finding {
        id,
        severity,
        scope: Scope::Case,
        message,
        target_ids,
    });
}

impl BodyCheck<'_> {
    fn emit(&mut self, code: &str, feature: Option<&str>, severity: Severity, message: String) {
        emit_case_finding(
            self.findings,
            &self.body.id,
            code,
            feature,
            severity,
            message,
        );
    }

    fn minimum(
        &mut self,
        code: &str,
        feature: Option<&str>,
        actual: f64,
        minimum: Minimum,
        label: &str,
        fix: &str,
    ) {
        let Minimum(error, warning) = minimum;
        if actual + EPSILON < warning {
            // Legacy documents adopt inferred rules as advisory screening, except FR-4
            // drill/slot minimums which remain blocking errors for PCB fabrication export.
            let blocking_fr4 = self.process.profile == ManufacturingProcessProfile::JlcPcbFr4
                && matches!(code, "hole" | "slot");
            let severity = if (actual <= 0.0 && code == "pocket-floor")
                || ((self.process.strict || blocking_fr4) && actual + EPSILON < error)
            {
                Severity::Error
            } else {
                Severity::Warning
            };
            let limit = if actual + EPSILON < error {
                error
            } else {
                warning
            };
            let part = &self.body.id;
            self.emit(
                code,
                feature,
                severity,
                format!("{part} {label} is {actual:.3} mm. {fix} to reach {limit:.3} mm."),
            );
        }
    }

    fn pocket_tool(&mut self, depth: f64, radius: Option<f64>) {
        let Some(tool) = self.rules.pocket_tool else {
            return;
        };
        let radius = radius.unwrap_or(0.);
        if radius <= 0.0 {
            if !self.process.strict {
                return;
            }
            self.emit(
                "cavity-radius",
                None,
                Severity::Error,
                "CNC cavity has sharp internal corners. Specify an internal tool radius.".into(),
            );
            return;
        }
        self.minimum(
            "cavity-radius",
            None,
            radius,
            tool.radius,
            "cavity corner radius",
            "Increase the cutter radius",
        );
        if radius > tool.radius.1 + EPSILON {
            self.emit(
                "cavity-radius-adapted",
                None,
                Severity::Info,
                format!(
                    "Increased the CNC cavity corner radius to {radius:.1} mm for the pocket depth."
                ),
            );
        }
        if depth / radius > tool.depth_to_radius + EPSILON {
            let limit = tool.depth_to_radius;
            self.emit("cavity-depth", None, if self.process.strict { Severity::Error } else { Severity::Warning },
                format!("CNC cavity depth is {:.1} times its corner radius. Reduce depth or increase the radius to meet the {limit}:1 limit.", depth / radius));
        }
    }

    fn hardware(&mut self, hardware: &[MechanicalHardwareSpecification]) {
        for spec in hardware.iter().filter(|spec| spec.part_id == self.body.id) {
            let name = spec.designation.to_ascii_lowercase();
            if self.rules.pocket_tool.is_some() && name.contains("captive") && name.contains("nut")
            {
                self.emit("captive-nut", Some(&spec.feature_id), Severity::Error,
                    "CNC closure uses a captive nut pocket. Use a tapped hole or accessible hardware.".into());
            }
        }
    }

    fn check_geometry(&mut self, regions: &[RegionDetails<'_>]) {
        for (region_index, region) in regions.iter().enumerate() {
            // Hoist bounds once per region; pairs whose AABBs are already
            // farther apart than the running web cannot narrow it.
            let hole_bounds: Vec<(Vec2, Vec2)> = region
                .holes
                .iter()
                .map(|hole| points_bounds(hole))
                .collect();
            let cavity_bounds: Vec<(Vec2, Vec2)> = region
                .cavities
                .iter()
                .map(|cavity| points_bounds(&cavity.points))
                .collect();
            for (i, hole) in region.holes.iter().enumerate() {
                let feature = format!("contour:{region_index}:{i}");
                self.contour_hole(&feature, hole);
                let mut web = ring_distance(hole, &region.outer);
                for (j, other) in region.holes.iter().enumerate().skip(i + 1) {
                    if !bounds_can_narrow_web(hole_bounds[i], hole_bounds[j], web) {
                        continue;
                    }
                    web = web.min(ring_distance(hole, other));
                }
                for (k, cavity) in region.cavities.iter().enumerate() {
                    if !bounds_can_narrow_web(hole_bounds[i], cavity_bounds[k], web) {
                        continue;
                    }
                    let gap = ring_distance(hole, &cavity.points);
                    // Through cuts entirely inside the pocket are in the floor.
                    if gap > EPSILON && !polygon_contains(&cavity.points, hole[0]) {
                        web = web.min(gap);
                    }
                }
                self.web(Some(&feature), web);
            }
            for (i, mount) in region.mounts.iter().enumerate() {
                let Some(bore) = mount.bore else { continue };
                self.hole(Some(mount.id), bore.diameter);
                if let Some(boss) = mount.boss
                    && let Some((clearance, _)) = self.rules.boss_radial_wall
                {
                    self.minimum(
                        "boss-wall",
                        Some(mount.id),
                        (boss.diameter - bore.diameter) / 2.,
                        Minimum(clearance, clearance),
                        "boss radial wall",
                        "Increase the boss diameter",
                    );
                }
                let radius = bore.diameter / 2.;
                let mut web = point_ring_distance(mount.at, &region.outer) - radius;
                for hole in region.holes.iter() {
                    web = web.min(point_ring_distance(mount.at, hole) - radius);
                }
                for cavity in &region.cavities {
                    if !polygon_contains(&cavity.points, mount.at) {
                        web = web.min(point_ring_distance(mount.at, &cavity.points) - radius);
                    }
                }
                for other in region.mounts.iter().skip(i + 1) {
                    if let Some(other_bore) = other.bore {
                        web = web
                            .min(distance(mount.at, other.at) - radius - other_bore.diameter / 2.);
                    }
                }
                self.web(Some(mount.id), web);
            }
        }
    }

    fn contour_hole(&mut self, id: &str, hole: &[Vec2]) {
        let width = narrow_dimension(hole);
        if let Some(slot) = &self.rules.routed_slot {
            let radius = slot.corner_radius;
            let min_width = Minimum(slot.min_width, slot.min_width);
            self.minimum(
                "slot",
                Some(id),
                width,
                min_width,
                "routed slot width",
                "Widen the slot",
            );
            self.minimum(
                "routed-radius",
                Some(id),
                routed_radius(hole),
                Minimum(0., radius.1),
                "routed corner radius",
                "Use a larger tool radius",
            );
        } else {
            self.hole(Some(id), width);
            if self.rules.pocket_tool.is_some() && sharp_corner(hole) {
                self.emit("routed-radius", Some(id), Severity::Warning,
                    "CNC through-cut has sharp internal corners. Add tool-radius relief where functional fit allows.".into());
            }
        }
    }

    fn web(&mut self, feature: Option<&str>, gap: f64) {
        self.minimum(
            "web",
            feature,
            gap,
            self.rules.min_web,
            "remaining web",
            "Separate the cuts or widen the body",
        );
    }

    fn hole(&mut self, feature: Option<&str>, diameter: f64) {
        self.minimum(
            "hole",
            feature,
            diameter,
            self.rules.min_hole,
            "hole width",
            "Increase the opening diameter or width",
        );
    }

    fn pocket_floor(&mut self, feature: &str, remaining: f64) {
        self.minimum(
            "pocket-floor",
            Some(feature),
            remaining,
            self.rules.min_pocket_floor,
            "remaining pocket floor",
            "Thicken the stock or shallow the cut",
        );
    }

    /// Pocket stock under a battery pocket cut through a typing wedge is the
    /// perpendicular gap to the sloped underside, not a vertical measurement.
    /// A `SubtractSlopedPocket` follows the underside, so its parallel floor
    /// plane is measured point-by-point instead.
    fn battery_pocket_floor(&self, opening: &CaseOpening) -> Option<f64> {
        let sloped = self.body.ops.iter().find_map(|op| match op {
            BodyOp::ClipPlane {
                origin,
                normal,
                semantic: Some(FeatureSemantic::TypingWedge),
                ..
            } => crate::mechanical::tilt::SlopedUnderside::from_plane(*origin, *normal),
            _ => None,
        })?;
        let pocket = self.body.ops.iter().find_map(|op| match op {
            BodyOp::SubtractSlopedPocket {
                ring,
                floor_origin,
                floor_normal,
                semantic: Some(FeatureSemantic::BatteryPocket),
                ..
            } => Some((ring, *floor_origin, *floor_normal)),
            _ => None,
        });
        if let Some((ring, floor_origin, floor_normal)) = pocket {
            let pocket_plane =
                crate::mechanical::tilt::SlopedUnderside::from_plane(floor_origin, floor_normal)?;
            let sampled = crate::geometry::tessellate_exact_ring(ring, 0.05);
            let pts = if sampled.is_empty() {
                &opening.points[..]
            } else {
                &sampled[..]
            };
            return pts
                .iter()
                .copied()
                .map(|p| {
                    let z = pocket_plane.height_at(p);
                    -((p.x - sloped.origin.x) * sloped.normal.x
                        + (p.y - sloped.origin.y) * sloped.normal.y
                        + (z - sloped.origin.z) * sloped.normal.z)
                })
                .reduce(f64::min);
        }
        Some(sloped.perpendicular_thickness(&opening.points, opening.z))
    }

    fn seats(&mut self, features: &[FeatureDetail<'_>], base: f64, top: f64) {
        for detail in features {
            let sampled_ring;
            let (id, probe, low, height, width, narrow, square_end, arc_radius) = match &detail.kind
            {
                OpFeatureKind::RoundSeat {
                    at,
                    z,
                    height,
                    diameter,
                } => (
                    detail.id, *at, *z, *height, *diameter, *diameter, false, None,
                ),
                OpFeatureKind::ConicalSeat {
                    at,
                    z,
                    height,
                    diameter,
                    end_diameter,
                } => (
                    detail.id,
                    *at,
                    *z,
                    *height,
                    diameter.max(*end_diameter),
                    diameter.min(*end_diameter),
                    false,
                    None,
                ),
                OpFeatureKind::PrismPocket { ring, z, height } => {
                    sampled_ring = crate::geometry::tessellate_exact_ring(ring, 0.005);
                    if sampled_ring.len() < 3 {
                        continue;
                    }
                    let centroid = Vec2 {
                        x: sampled_ring.iter().map(|p| p.x).sum::<f64>()
                            / sampled_ring.len() as f64,
                        y: sampled_ring.iter().map(|p| p.y).sum::<f64>()
                            / sampled_ring.len() as f64,
                    };
                    let narrow = polygon_narrow_width(&sampled_ring);
                    let arc_radius = ring
                        .segments
                        .iter()
                        .filter_map(|seg| match seg {
                            RingSegment::Arc { end, center, .. } => {
                                Some((end.x - center.x).hypot(end.y - center.y))
                            }
                            RingSegment::Line { .. } => None,
                        })
                        .min_by(f64::total_cmp);
                    let square_end = arc_radius.is_none() || sharp_corner(&sampled_ring);
                    (
                        detail.id, centroid, *z, *height, narrow, narrow, square_end, arc_radius,
                    )
                }
                OpFeatureKind::SupportPrism { .. } => continue,
            };
            self.hole(Some(detail.id), narrow);
            let high = low + height;
            let semantic = detail.semantic;
            let insert = matches!(
                semantic,
                Some(FeatureSemantic::HeatSetInsert | FeatureSemantic::HeatSetInsertLead)
            );
            let tap = semantic == Some(FeatureSemantic::TappedHole);
            let cnc = self.rules.pocket_tool.is_some();
            if matches!(
                semantic,
                Some(FeatureSemantic::MagnetRail | FeatureSemantic::MagnetPocket)
            ) && let Some(tool) = self.rules.pocket_tool
            {
                if square_end {
                    self.emit(
                        "magnet-rail-square-end",
                        Some(id),
                        Severity::Warning,
                        "CNC magnetic rail channel has square ends; switch end cap to Rounded or Auto for endmill accessibility.".into(),
                    );
                }
                self.minimum(
                    "magnet-tool-diameter",
                    Some(id),
                    narrow,
                    Minimum(2.0 * tool.radius.0, 2.0 * tool.radius.1),
                    "magnet pocket width",
                    "Widen the pocket or use a smaller endmill",
                );
                if let Some(radius) = arc_radius {
                    self.minimum(
                        "magnet-tool-radius",
                        Some(id),
                        radius,
                        tool.radius,
                        "magnet pocket corner radius",
                        "Widen the pocket or use a smaller endmill",
                    );
                }
                let r = arc_radius.unwrap_or(narrow / 2.0);
                if r > EPSILON && height / r > tool.depth_to_radius + EPSILON {
                    let limit = tool.depth_to_radius;
                    self.emit(
                        "magnet-pocket-depth",
                        Some(id),
                        if self.process.strict {
                            Severity::Error
                        } else {
                            Severity::Warning
                        },
                        format!(
                            "CNC magnet pocket depth is {:.1} times its corner radius. Reduce depth or widen the pocket to meet the {limit}:1 limit.",
                            height / r
                        ),
                    );
                }
            }
            // The lead is part of the same bore; report hardware compatibility once.
            if semantic == Some(FeatureSemantic::HeatSetInsert)
                && (cnc || self.process.profile == ManufacturingProcessProfile::Jlc3dpSla)
            {
                self.emit("heat-set", Some(id), Severity::Error,
                    "Heat-set inserts are incompatible with this process. Specify a compatible fastening method.".into());
            }
            if tap
                && cnc
                && matches!(
                    self.process.material.trim().to_ascii_lowercase().as_str(),
                    "acrylic" | "pmma"
                )
            {
                self.emit("acrylic-tap", Some(id), Severity::Warning,
                    "Direct tapping can crack acrylic. Review pilot size and fastening with the supplier.".into());
            }
            let mut seat_base = base;
            let mut seat_top = top;
            for feature in features {
                if let OpFeatureKind::SupportPrism {
                    points, z, height, ..
                } = &feature.kind
                    && polygon_contains(points, probe)
                {
                    seat_base = seat_base.min(*z);
                    seat_top = seat_top.max(z + height);
                    if (insert || tap)
                        && let Some((_, surround)) = self.rules.boss_radial_wall
                    {
                        self.minimum(
                            "boss-wall",
                            Some(id),
                            point_ring_distance(probe, points) - width / 2.,
                            Minimum(surround, surround),
                            "insert or tap surround",
                            "Widen the closure boss",
                        );
                    }
                }
            }
            if matches!(
                semantic,
                Some(FeatureSemantic::Counterbore | FeatureSemantic::Countersink)
            ) {
                // The head seat opens from the underside into a coaxial through bore.
                self.pocket_floor(id, self.body.thickness - height);
            } else if let Some(remaining) = remaining_stock(seat_base, seat_top, low, high) {
                self.pocket_floor(id, remaining);
            }
            if remaining_stock(seat_base, seat_top, low, high).is_some() {
                self.powder_clearance(id, narrow);
            }
        }
    }

    fn powder_clearance(&mut self, feature: &str, width: f64) {
        if self.process.profile == ManufacturingProcessProfile::Jlc3dpMjfSls
            && width + EPSILON < 2.0
        {
            self.emit("powder-cavity", Some(feature), Severity::Warning,
                "Blind cavity is narrower than 2 mm. Widen it or provide access for powder removal.".into());
        }
    }

    fn openings(&mut self, details: &BodyDetails<'_>, base: f64, top: f64, nut_floor: Option<f64>) {
        let openings = &details.openings;
        let mut cavity_depth: f64 = 0.0;
        for (i, detail) in openings.iter().enumerate() {
            let opening = &detail.opening;
            let id = format!("opening:{i}");
            let high = opening.z + opening.height;
            if high <= base + EPSILON || opening.z >= top - EPSILON {
                continue;
            }
            let Some(region) = details.regions.iter().find(|region| {
                ring_distance(&opening.points, &region.outer) <= EPSILON
                    || opening
                        .points
                        .iter()
                        .any(|point| polygon_contains(&region.outer, *point))
            }) else {
                continue;
            };
            let edge = ring_distance(&opening.points, &region.outer);
            let side_access = edge <= EPSILON;
            let closed_top = high + EPSILON < top;
            let width = if side_access {
                side_port_width(&opening.points, &region.outer)
            } else {
                narrow_dimension(&opening.points)
            };
            // Port cutouts are connector-sized side ports: the bridge and
            // side-port rules below govern them, not the drilled-hole minimum.
            if detail.semantic != Some(FeatureSemantic::PortCutout) {
                self.hole(
                    Some(&id),
                    if side_access {
                        width.min(opening.height)
                    } else {
                        width
                    },
                );
            }
            if side_access && closed_top {
                if self.rules.pocket_tool.is_some() {
                    self.emit("side-port", Some(&id), Severity::Warning,
                        "Closed-top side port needs a side setup for CNC machining. Open it to the top for vertical tool access.".into());
                }
                if self.process.profile == ManufacturingProcessProfile::Jlc3dpFdm
                    && width > 10.0 + EPSILON
                {
                    self.emit("bridge", Some(&id), Severity::Warning,
                        format!("Side port has a {width:.2} mm unsupported roof. Shorten the span to 10 mm or provide print support."));
                }
            }
            let hex_nut_pocket = detail.semantic == Some(FeatureSemantic::HexNutPocket);
            let battery_floor = (detail.semantic == Some(FeatureSemantic::BatteryPocket))
                .then(|| self.battery_pocket_floor(opening))
                .flatten();
            let floor = if let Some(perpendicular) = battery_floor {
                Some(perpendicular)
            } else if let Some(floor) = nut_floor.filter(|_| hex_nut_pocket) {
                Some(base + floor - high)
            } else if side_access {
                (opening.z > base + EPSILON).then_some(opening.z - base)
            } else {
                remaining_stock(base, top, opening.z, high)
            };
            if let Some(floor) = floor {
                self.pocket_floor(&id, floor);
                if !side_access {
                    self.powder_clearance(&id, width);
                }
            }
            // BatteryPocket is an interior floor recess whose wall/mount
            // clearances are governed by `resolve_battery_space` and
            // `placement::battery_fit`; skip the generic through-opening web
            // pass so strict profiles do not fail valid cells near screw bores.
            if detail.semantic == Some(FeatureSemantic::BatteryPocket) {
                continue;
            }
            let mut web = if side_access { f64::INFINITY } else { edge };
            if !side_access
                && self.body.is_flat_plate()
                && high >= top - EPSILON
                && opening.z > base + EPSILON
            {
                cavity_depth = cavity_depth.max(top - opening.z);
            }
            for hole in region.holes.iter() {
                // Intentional joins (port to cavity, or counterbore to drill) have no web.
                let gap = ring_distance(&opening.points, hole);
                if gap > EPSILON
                    && !polygon_contains(&opening.points, hole[0])
                    && !polygon_contains(hole, opening.points[0])
                {
                    web = web.min(gap);
                }
            }
            for mount in &region.mounts {
                let Some(bore) = mount.bore else { continue };
                let gap = point_ring_distance(mount.at, &opening.points) - bore.diameter / 2.;
                if gap > EPSILON && !polygon_contains(&opening.points, mount.at) {
                    web = web.min(gap);
                }
            }
            for other in openings.iter().skip(i + 1) {
                let other = &other.opening;
                if high <= other.z + EPSILON || other.z + other.height <= opening.z + EPSILON {
                    continue;
                }
                let gap = crate::geometry2d::polygon_distance(&opening.points, &other.points);
                if gap > EPSILON {
                    web = web.min(gap);
                }
            }
            self.web(Some(&id), web);
        }
        if cavity_depth > 0.0 {
            let corner_radius = details
                .regions
                .iter()
                .flat_map(|region| &region.cavities)
                .filter_map(|cavity| cavity.corner_radius)
                .fold(None, |acc, radius| {
                    Some(acc.map_or(radius, |current: f64| current.max(radius)))
                });
            self.pocket_tool(cavity_depth, corner_radius);
        }
    }
}

fn remaining_stock(base: f64, top: f64, low: f64, high: f64) -> Option<f64> {
    if low >= top - EPSILON || high <= base + EPSILON {
        return None;
    }
    match (low <= base + EPSILON, high >= top - EPSILON) {
        (true, true) => None, // intentionally through
        (true, false) => Some(top - high),
        (false, true) => Some(low - base),
        (false, false) => Some((low - base).min(top - high)),
    }
}

fn polygon_narrow_width(points: &[Vec2]) -> f64 {
    if points.len() < 3 {
        return 0.0;
    }
    let mut min_width = f64::INFINITY;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = dx.hypot(dy);
        if len <= EPSILON {
            continue;
        }
        let nx = -dy / len;
        let ny = dx / len;
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for p in points {
            let proj = p.x * nx + p.y * ny;
            lo = lo.min(proj);
            hi = hi.max(proj);
        }
        min_width = min_width.min(hi - lo);
    }
    if min_width.is_finite() {
        min_width
    } else {
        narrow_dimension(points)
    }
}

fn narrow_dimension(points: &[Vec2]) -> f64 {
    let (min, max) = points_bounds(points);
    // Auto ports are rectangles oriented to the routing direction. Measuring
    // between their parallel edges keeps the roof span independent of rotation.
    if let [a, b, c, d] = *points
        && (distance(a, b) - distance(c, d)).abs() < EPSILON
        && (distance(b, c) - distance(d, a)).abs() < EPSILON
    {
        return point_segment_distance(c, a, b).min(point_segment_distance(d, b, c));
    }
    (max.x - min.x).min(max.y - min.y)
}

// Quantized routed arcs retain their radius in consecutive chord samples.
// A sharp corner is independently checked so long edges cannot conceal it.
fn routed_radius(points: &[Vec2]) -> f64 {
    if sharp_corner(points) {
        return 0.0;
    }
    let mut radius = f64::INFINITY;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        let c = points[(i + 2) % points.len()];
        let doubled_area = cross(a, b, c).abs();
        if doubled_area > EPSILON {
            radius =
                radius.min(distance(a, b) * distance(b, c) * distance(c, a) / (2.0 * doubled_area));
        }
    }
    radius
}

fn side_port_width(points: &[Vec2], outer: &[Vec2]) -> f64 {
    if points.len() == 4 {
        for i in 0..4 {
            let a = points[i];
            let b = points[(i + 1) % 4];
            let c = points[(i + 2) % 4];
            let d = points[(i + 3) % 4];
            if polygon_contains(outer, a) != polygon_contains(outer, b)
                && polygon_contains(outer, c) != polygon_contains(outer, d)
            {
                return point_segment_distance(c, a, b).min(point_segment_distance(d, a, b));
            }
        }
    }
    narrow_dimension(points)
}

#[doc(hidden)]
pub fn check(
    config: &MechanicalConfiguration,
    assembly: &MechanicalAssembly,
    prepared: &PreparedCaseAssemblyIR,
) -> Vec<Finding> {
    check_with_fixes(config, assembly, prepared).0
}

pub fn check_with_fixes(
    config: &MechanicalConfiguration,
    assembly: &MechanicalAssembly,
    prepared: &PreparedCaseAssemblyIR,
) -> (Vec<Finding>, Vec<DfmQuickFix>) {
    let mut findings = Vec::new();
    let mut quick_fixes = Vec::new();
    for part in &prepared.bodies {
        let body = &part.body;
        if body.role.is_soft_element() {
            continue;
        }
        check_blind_ops_and_seats(body, &mut findings);
        let Some(process) = process(config, &body.id) else {
            continue;
        };
        let rules = DfmRuleSet::for_profile(process.profile);
        let mut check = BodyCheck {
            body,
            process,
            rules,
            findings: &mut findings,
        };
        let wall_height = if body.is_flat_plate() {
            0.
        } else {
            body.wall_height.unwrap_or(0.)
        };
        if wall_height > 0.0
            && let (Some(wall), Some(min_wall)) = (body.wall_thickness, check.rules.min_wall)
        {
            let before = check.findings.len();
            check.minimum(
                "wall",
                None,
                wall,
                min_wall,
                "wall thickness",
                "Thicken the wall",
            );
            if check.findings.len() > before {
                quick_fixes.push(DfmQuickFix {
                    finding_id: format!("mechanical:dfm:wall:{}", body.id),
                    part_id: body.id.clone(),
                    field: crate::mechanical::change::MechanicalDimension::WallThickness,
                    value: min_wall.1,
                    label: format!("Set wall thickness to {:.2} mm", min_wall.1),
                });
            }
        }
        let floor = body.thickness;
        let before = check.findings.len();
        check.minimum(
            "floor",
            None,
            floor,
            check.rules.min_floor,
            "stock or floor thickness",
            "Increase the finished thickness",
        );
        if check.findings.len() > before
            && let Some(field) = floor_dimension_for_part(body.role, body.explosion_group)
        {
            let target = check.rules.min_floor.1;
            quick_fixes.push(DfmQuickFix {
                finding_id: format!("mechanical:dfm:floor:{}", body.id),
                part_id: body.id.clone(),
                field,
                value: target,
                label: format!("Set thickness to {:.2} mm", target),
            });
        }
        let details = BodyDetails::new(part);
        // Boolean splinters (micron-scale slivers sibling to the real pocket
        // at the same depth) must not shadow the milled pocket: break depth
        // ties by sampled area so tooling follows the dominant cavity.
        if let Some(cavity) = details
            .regions
            .iter()
            .flat_map(|region| &region.cavities)
            .max_by(|a, b| {
                (a.span.high - a.span.low)
                    .total_cmp(&(b.span.high - b.span.low))
                    .then_with(|| {
                        polygon_signed_area(&a.points)
                            .abs()
                            .total_cmp(&polygon_signed_area(&b.points).abs())
                    })
            })
        {
            check.pocket_tool(cavity.span.high - cavity.span.low, cavity.corner_radius);
        }
        if let Some(depth) = details.gasket_groove_depth {
            check.pocket_floor("gasket-groove", body.thickness + wall_height - depth);
        }
        let base = details.stock.low;
        let top = details.stock.high;
        check.check_geometry(&details.regions);
        let nut_floor =
            (body.role == BodyRole::BottomCase && config.architecture.is_gasket()).then_some(floor);
        check.openings(&details, base, top, nut_floor);
        check.seats(&details.features, base, top);
        check.hardware(&assembly.generated_hardware);
        check.hardware(config.hardware.as_deref().unwrap_or_default());
        let method =
            body_process_record(config, &body.id).map_or(&config.method, |record| &record.method);
        if *method == PlateMethod::Cnc && rules::requires_multi_setup(body) {
            check.emit(
                "multi-setup",
                None,
                Severity::Warning,
                format!(
                    "{} has horizontal cross-bores or oblique bevels that require multi-setup fixturing or 5-axis CNC machining.",
                    body.id
                ),
            );
        }
        if *method == PlateMethod::Printed && rules::requires_print_support(body) {
            check.emit(
                "overhang",
                None,
                Severity::Warning,
                format!(
                    "{} has steep overhangs or large horizontal bores that need print support or reorientation on the build plate.",
                    body.id
                ),
            );
        }
    }
    (findings, quick_fixes)
}

#[derive(Clone)]
enum BlindOpShape {
    Contours(Vec<Contour>),
    Cone {
        at: Vec2,
        r_bottom: f64,
        r_top: f64,
        z_min: f64,
        z_max: f64,
    },
}

struct BlindLayeredOp<'a> {
    id: &'a str,
    z_min: f64,
    z_max: f64,
    min: Vec2,
    max: Vec2,
    add: bool,
    shape: BlindOpShape,
    blind: Option<(f64, bool)>,
    is_receiver: bool,
}

fn blind_op_min_roof(op: &BodyOp) -> Option<(f64, bool)> {
    let (semantic, is_cone) = match op {
        BodyOp::SubtractPrism { semantic, .. } | BodyOp::SubtractCylinder { semantic, .. } => {
            ((*semantic)?, false)
        }
        BodyOp::SubtractCone { semantic, .. } => ((*semantic)?, true),
        _ => return None,
    };
    match semantic {
        FeatureSemantic::MagnetRail | FeatureSemantic::MagnetPocket => {
            Some((MIN_MAGNET_BLIND_WALL_MM, false))
        }
        FeatureSemantic::HeatSetInsert | FeatureSemantic::TappedHole => {
            Some((super::joints::MIN_BLIND_ROOF_MM, is_cone))
        }
        FeatureSemantic::HeatSetInsertLead => Some((super::joints::MIN_BLIND_ROOF_MM, true)),
        _ => None,
    }
}

fn sample_exact_ring(ring: &ExactRing) -> Vec<Vec2> {
    if let [RingSegment::Arc { center, ccw, .. }] = ring.segments.as_slice() {
        return tessellate_exact_ring(
            &ExactRing {
                start: ring.start,
                segments: vec![
                    RingSegment::Arc {
                        end: Vec2 {
                            x: 2.0 * center.x - ring.start.x,
                            y: 2.0 * center.y - ring.start.y,
                        },
                        center: *center,
                        ccw: *ccw,
                    },
                    RingSegment::Arc {
                        end: ring.start,
                        center: *center,
                        ccw: *ccw,
                    },
                ],
            },
            0.005,
        );
    }
    tessellate_exact_ring(ring, 0.005)
}

fn circle_polygon(at: Vec2, radius: f64) -> Vec<Vec2> {
    regular_polygon(at, radius, radius, 48, true)
}

fn as_cw(mut points: Vec<Vec2>) -> Vec<Vec2> {
    if polygon_signed_area(&points) > 0.0 {
        points.reverse();
    }
    points
}

fn orient_contours_near(contours: &[Contour], p_min: Vec2, p_max: Vec2) -> Vec<FloatPath> {
    contours
        .iter()
        .filter(|c| {
            !c.hole || {
                let (h_min, h_max) = points_bounds(&c.points);
                aabbs_overlap(h_min, h_max, p_min, p_max, 1e-3)
            }
        })
        .map(|c| {
            let path = polygon_path(&c.points);
            if c.hole {
                ensure_cw(&path)
            } else {
                ensure_ccw(&path)
            }
        })
        .collect()
}

fn filter_contours_near(contours: &[Contour], p_min: Vec2, p_max: Vec2) -> Vec<Contour> {
    contours
        .iter()
        .filter(|c| {
            !c.hole || {
                let (h_min, h_max) = points_bounds(&c.points);
                aabbs_overlap(h_min, h_max, p_min, p_max, 1e-3)
            }
        })
        .cloned()
        .collect()
}

fn contours_bounds(contours: &[Contour]) -> (Vec2, Vec2) {
    crate::geometry2d::iter_bounds(
        contours
            .iter()
            .filter(|c| !c.hole)
            .flat_map(|c| c.points.iter().copied()),
    )
}

fn lower_blind_layered_op(op: &BodyOp) -> Option<BlindLayeredOp<'_>> {
    let blind = blind_op_min_roof(op);
    let is_receiver = matches!(
        op,
        BodyOp::SubtractCylinder {
            semantic: Some(
                FeatureSemantic::HeatSetInsert
                    | FeatureSemantic::HeatSetInsertLead
                    | FeatureSemantic::TappedHole
            ),
            ..
        } | BodyOp::SubtractCone {
            semantic: Some(
                FeatureSemantic::HeatSetInsert
                    | FeatureSemantic::HeatSetInsertLead
                    | FeatureSemantic::TappedHole
            ),
            ..
        } | BodyOp::SubtractPrism {
            semantic: Some(
                FeatureSemantic::HeatSetInsert
                    | FeatureSemantic::HeatSetInsertLead
                    | FeatureSemantic::TappedHole
            ),
            ..
        }
    );
    match op {
        BodyOp::Extrude {
            id,
            outer,
            holes,
            z_min,
            z_max,
            ..
        } => {
            let outer_pts = as_ccw(sample_exact_ring(outer));
            if outer_pts.len() < 3 {
                return None;
            }
            let (min, max) = points_bounds(&outer_pts);
            let mut contours = Vec::with_capacity(1 + holes.len());
            contours.push(Contour {
                points: outer_pts,
                hole: false,
            });
            for hole in holes {
                let pts = as_cw(sample_exact_ring(hole));
                if pts.len() >= 3 {
                    contours.push(Contour {
                        points: pts,
                        hole: true,
                    });
                }
            }
            Some(BlindLayeredOp {
                id,
                z_min: *z_min,
                z_max: *z_max,
                min,
                max,
                add: true,
                shape: BlindOpShape::Contours(contours),
                blind,
                is_receiver,
            })
        }
        BodyOp::UnionPrism {
            id,
            ring,
            z_min,
            z_max,
            ..
        }
        | BodyOp::SubtractPrism {
            id,
            ring,
            z_min,
            z_max,
            ..
        } => {
            let pts = as_ccw(sample_exact_ring(ring));
            if pts.len() < 3 {
                return None;
            }
            let (min, max) = points_bounds(&pts);
            Some(BlindLayeredOp {
                id,
                z_min: *z_min,
                z_max: *z_max,
                min,
                max,
                add: matches!(op, BodyOp::UnionPrism { .. }),
                shape: BlindOpShape::Contours(vec![Contour {
                    points: pts,
                    hole: false,
                }]),
                blind,
                is_receiver,
            })
        }
        BodyOp::UnionCylinder {
            id,
            at,
            radius,
            z_min,
            z_max,
            ..
        }
        | BodyOp::SubtractCylinder {
            id,
            at,
            radius,
            z_min,
            z_max,
            ..
        } => {
            if !radius.is_finite() || *radius <= 0.0 {
                return None;
            }
            let pts = circle_polygon(*at, *radius);
            let min = Vec2 {
                x: at.x - radius,
                y: at.y - radius,
            };
            let max = Vec2 {
                x: at.x + radius,
                y: at.y + radius,
            };
            Some(BlindLayeredOp {
                id,
                z_min: *z_min,
                z_max: *z_max,
                min,
                max,
                add: matches!(op, BodyOp::UnionCylinder { .. }),
                shape: BlindOpShape::Contours(vec![Contour {
                    points: pts,
                    hole: false,
                }]),
                blind,
                is_receiver,
            })
        }
        BodyOp::SubtractCone {
            id,
            at,
            r_bottom,
            r_top,
            z_min,
            z_max,
            ..
        } => {
            let r_max = r_bottom.max(*r_top);
            if !r_max.is_finite() || r_max <= 0.0 {
                return None;
            }
            Some(BlindLayeredOp {
                id,
                z_min: *z_min,
                z_max: *z_max,
                min: Vec2 {
                    x: at.x - r_max,
                    y: at.y - r_max,
                },
                max: Vec2 {
                    x: at.x + r_max,
                    y: at.y + r_max,
                },
                add: false,
                shape: BlindOpShape::Cone {
                    at: *at,
                    r_bottom: *r_bottom,
                    r_top: *r_top,
                    z_min: *z_min,
                    z_max: *z_max,
                },
                blind,
                is_receiver,
            })
        }
        BodyOp::StepRabbet {
            id,
            ring,
            z_min,
            z_max,
            inset,
            ..
        } => {
            let outer_pts = as_ccw(sample_exact_ring(ring));
            if outer_pts.len() < 3 {
                return None;
            }
            let outer_path = polygon_path(&outer_pts);
            let inner_shapes = miter_offset_path(&outer_path, -inset.abs()).unwrap_or_default();
            let cutter = if *inset > 0.0 {
                if inner_shapes.is_empty() {
                    vec![Contour {
                        points: outer_pts,
                        hole: false,
                    }]
                } else {
                    let inner_paths: Vec<FloatPath> = inner_shapes.into_iter().flatten().collect();
                    shapes_ref_to_contours(&overlay_non_zero(
                        &vec![outer_path],
                        &inner_paths,
                        BooleanOverlayRule::Difference,
                    ))
                }
            } else {
                shapes_ref_to_contours(&inner_shapes)
            };
            if cutter.is_empty() {
                return None;
            }
            let (min, max) = contours_bounds(&cutter);
            Some(BlindLayeredOp {
                id,
                z_min: *z_min,
                z_max: *z_max,
                min,
                max,
                add: false,
                shape: BlindOpShape::Contours(cutter),
                blind,
                is_receiver,
            })
        }
        BodyOp::ClipPlane { .. }
        | BodyOp::CrossBore { .. }
        | BodyOp::PerimeterChamfer { .. }
        | BodyOp::SubtractSlopedPocket { .. } => None,
    }
}

fn bands_cover_footprint(
    ops: &[BlindLayeredOp<'_>],
    pocket: &[Vec2],
    p_min: Vec2,
    p_max: Vec2,
    req_lo: f64,
    req_hi: f64,
    include_op: impl Fn(&BlindLayeredOp<'_>) -> bool,
) -> bool {
    let required = req_hi - req_lo;
    if !required.is_finite() || required <= 0.0 {
        return false;
    }
    let relevant: Vec<&BlindLayeredOp<'_>> = ops
        .iter()
        .filter(|op| {
            include_op(op)
                && op.z_max > req_lo + 1e-9
                && op.z_min < req_hi - 1e-9
                && aabbs_overlap(op.min, op.max, p_min, p_max, 1e-3)
        })
        .collect();
    if !relevant.iter().any(|op| op.add) {
        return false;
    }
    let mut zs = Vec::with_capacity(2 + relevant.len() * 2);
    zs.push(req_lo);
    zs.push(req_hi);
    for op in &relevant {
        zs.push(op.z_min.clamp(req_lo, req_hi));
        zs.push(op.z_max.clamp(req_lo, req_hi));
    }
    zs.sort_by(f64::total_cmp);
    let mut breakpoints = Vec::with_capacity(zs.len());
    for z in zs {
        if breakpoints.last().is_none_or(|&prev| z - prev > 1e-9) {
            breakpoints.push(z);
        }
    }
    let mut covered = 0.0;
    for window in breakpoints.windows(2) {
        let [b_lo, b_hi] = [window[0], window[1]];
        let span = b_hi - b_lo;
        if span <= 1e-9 {
            continue;
        }
        let mid = 0.5 * (b_lo + b_hi);
        let mut solid: Vec<Contour> = Vec::new();
        for op in &relevant {
            if op.z_min > mid || op.z_max < mid {
                continue;
            }
            if op.add {
                if let BlindOpShape::Contours(contours) = &op.shape {
                    if solid.is_empty() {
                        solid = filter_contours_near(contours, p_min, p_max);
                    } else {
                        let subj = orient_contours_near(&solid, p_min, p_max);
                        let clip = orient_contours_near(contours, p_min, p_max);
                        solid = shapes_ref_to_contours(&overlay_non_zero(
                            &subj,
                            &clip,
                            BooleanOverlayRule::Union,
                        ));
                    }
                }
            } else if !solid.is_empty() {
                match &op.shape {
                    BlindOpShape::Contours(contours) => {
                        solid = non_zero_difference(&solid, contours);
                    }
                    BlindOpShape::Cone {
                        at,
                        r_bottom,
                        r_top,
                        z_min,
                        z_max,
                    } => {
                        let dz = z_max - z_min;
                        if dz > 1e-9 {
                            let r_at = |z: f64| {
                                let t = ((z - z_min) / dz).clamp(0.0, 1.0);
                                r_bottom + t * (r_top - r_bottom)
                            };
                            let r = r_at(b_lo.max(*z_min)).max(r_at(b_hi.min(*z_max)));
                            if r > 1e-9 {
                                let cone_poly = circle_polygon(*at, r);
                                solid = non_zero_difference(
                                    &solid,
                                    &[Contour {
                                        points: cone_poly,
                                        hole: false,
                                    }],
                                );
                            }
                        }
                    }
                }
            }
        }
        let ok = !solid.is_empty() && polygon_within_contours(pocket, &solid);
        if ok {
            covered += span;
        } else if span > 1e-6 {
            return false;
        }
    }
    covered + 1e-6 >= required
}

fn check_blind_ops_and_seats(body: &CaseBody, findings: &mut Vec<Finding>) {
    if !body.ops.iter().any(|op| blind_op_min_roof(op).is_some()) {
        return;
    }
    let mut layered = Vec::new();
    for op in &body.ops {
        if matches!(
            op,
            BodyOp::ClipPlane { .. }
                | BodyOp::CrossBore { .. }
                | BodyOp::PerimeterChamfer { .. }
                | BodyOp::SubtractSlopedPocket { .. }
        ) {
            break;
        }
        if let Some(entry) = lower_blind_layered_op(op) {
            layered.push(entry);
        }
    }
    for op in &layered {
        let Some((min_roof, is_lead)) = op.blind else {
            continue;
        };
        let pocket_poly;
        let pocket: &[Vec2] = match &op.shape {
            BlindOpShape::Contours(contours) => &contours[0].points,
            BlindOpShape::Cone {
                at,
                r_bottom,
                r_top,
                ..
            } => {
                pocket_poly = circle_polygon(*at, r_bottom.max(*r_top));
                &pocket_poly
            }
        };
        let (lo, hi) = (op.z_min, op.z_max);
        let include_backing = |other: &BlindLayeredOp<'_>| !is_lead || !other.is_receiver;
        let has_floor = bands_cover_footprint(
            &layered,
            pocket,
            op.min,
            op.max,
            lo - min_roof,
            lo,
            include_backing,
        );
        let has_roof = bands_cover_footprint(
            &layered,
            pocket,
            op.min,
            op.max,
            hi,
            hi + min_roof,
            include_backing,
        );
        let backing_ok = match body.role {
            BodyRole::BottomCase => has_floor,
            BodyRole::TopCase => has_roof,
            _ => has_floor || has_roof,
        };
        if !backing_ok {
            emit_case_finding(
                findings,
                &body.id,
                "blind-roof",
                Some(op.id),
                Severity::Error,
                format!(
                    "Blind seat '{}' leaves insufficient solid roof (< {min_roof:.2} mm) across its footprint.",
                    op.id
                ),
            );
        }
        if !bands_cover_footprint(&layered, pocket, op.min, op.max, lo, hi, |other| {
            other.blind.is_none()
        }) {
            emit_case_finding(
                findings,
                &body.id,
                "blind-containment",
                Some(op.id),
                Severity::Error,
                format!(
                    "Blind pocket '{}' ({lo:.2}..{hi:.2} mm) extends outside body stock without solid roof/floor containment.",
                    op.id
                ),
            );
        }
    }
}

fn floor_dimension_for_part(
    role: BodyRole,
    explosion_group: Option<ExplosionGroup>,
) -> Option<crate::mechanical::change::MechanicalDimension> {
    use crate::mechanical::change::MechanicalDimension;
    match (role, explosion_group) {
        (BodyRole::Plate, _) => Some(MechanicalDimension::PlateThickness),
        (BodyRole::BottomCase, _) => Some(MechanicalDimension::BottomThickness),
        (BodyRole::Foam, Some(ExplosionGroup::Plate)) => {
            Some(MechanicalDimension::PlateFoamThickness)
        }
        (BodyRole::Foam, Some(ExplosionGroup::BottomShell)) => {
            Some(MechanicalDimension::BottomFoamThickness)
        }
        _ => None,
    }
}

pub fn sharp_corner(points: &[Vec2]) -> bool {
    if points.len() < 3 {
        return false;
    }
    (0..points.len()).any(|i| {
        let a = points[(i + points.len() - 1) % points.len()];
        let b = points[i];
        let c = points[(i + 1) % points.len()];
        let u = Vec2 {
            x: a.x - b.x,
            y: a.y - b.y,
        };
        let v = Vec2 {
            x: c.x - b.x,
            y: c.y - b.y,
        };
        let lengths = (u.x * u.x + u.y * u.y).sqrt() * (v.x * v.x + v.y * v.y).sqrt();
        lengths > 1e-7 && (u.x * v.x + u.y * v.y) / lengths > -0.5
    })
}

pub fn bottom_process(config: &MechanicalConfiguration) -> Option<ManufacturingProcessProfile> {
    config
        .part_processes
        .iter()
        .flatten()
        .find(|process| process.part_id == "bottom")
        .and_then(|process| process.profile)
}

pub fn minimum_wall(config: &MechanicalConfiguration) -> f64 {
    bottom_rules(config)
        .and_then(|rules| rules.min_wall)
        .map_or(0.2, |minimum| minimum.0)
}

pub fn minimum_web(config: &MechanicalConfiguration) -> f64 {
    bottom_rules(config).map_or(0.8, |rules| rules.min_web.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{configuration, rect_points, rectangle};

    /// A wedge-sculpted bottom whose raw vertical stock is misleadingly thick:
    /// the sloped underside eats into the pocket floor toward the rear.
    fn wedge_bottom(pocket_z: f64) -> (MechanicalConfiguration, CaseIR) {
        let mut config = configuration("board");
        let mut process =
            crate::mechanical::profiles::default_layer_process("bottom", PlateMethod::Cnc, 7.0);
        process.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
        process.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
        process.constraints_version = JLC_VERSION.into();
        config.part_processes = Some(vec![process]);
        let mut body = crate::mechanical::profiles::plate_case_ir(
            0,
            "bottom",
            "Bottom",
            "board",
            Some(-4.0),
            7.0,
            vec![rectangle(0.0, 0.0, 50.0, 50.0)],
        );
        let theta = 10.0f64.to_radians();
        let (sin, cos) = theta.sin_cos();
        body.body.ops = vec![
            BodyOp::Extrude {
                id: "bottom-stock:0".into(),
                outer: ExactRing::from_polygon(&rect_points(0.0, 0.0, 50.0, 50.0)),
                holes: vec![],
                z_min: -4.0,
                z_max: 3.0,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "battery-pocket".into(),
                ring: ExactRing::from_polygon(&rect_points(10.0, 2.0, 40.0, 18.0)),
                z_min: pocket_z,
                z_max: 3.0,
                semantic: Some(FeatureSemantic::BatteryPocket),
            },
            BodyOp::ClipPlane {
                id: "typing-wedge".into(),
                origin: Vec3 {
                    x: 25.0,
                    y: 0.0,
                    z: -3.0,
                },
                normal: Vec3 {
                    x: 0.0,
                    y: -sin,
                    z: -cos,
                },
                semantic: Some(FeatureSemantic::TypingWedge),
            },
        ];
        (config, body)
    }

    #[test]
    fn battery_pocket_floor_is_measured_perpendicular_to_the_typing_wedge() {
        let (config, body) = wedge_bottom(-2.7);
        let prepared = crate::case::prepare(&CaseAssemblyIR {
            revision: 0,
            bodies: vec![body],
        })
        .expect("prepares");
        let findings = check(
            &config,
            &crate::mechanical::empty_assembly(0, &[]),
            &prepared,
        );
        // The raw `z_min - base` stock is 1.3 mm and would pass, but the
        // perpendicular gap to the sloped underside is only ~0.64 mm.
        let finding = findings
            .iter()
            .find(|finding| finding.id == "mechanical:dfm:pocket-floor:bottom:opening:0")
            .unwrap_or_else(|| panic!("expected a pocket-floor finding, got {findings:?}"));
        assert_eq!(finding.severity, Severity::Error);
        assert!(finding.target_ids.iter().any(|id| id == "opening:0"));
    }

    #[test]
    fn battery_pocket_with_thick_wedge_floor_passes() {
        let (config, body) = wedge_bottom(-1.0);
        let prepared = crate::case::prepare(&CaseAssemblyIR {
            revision: 0,
            bodies: vec![body],
        })
        .expect("prepares");
        let findings = check(
            &config,
            &crate::mechanical::empty_assembly(0, &[]),
            &prepared,
        );
        assert!(
            !findings
                .iter()
                .any(|finding| finding.id.starts_with("mechanical:dfm:pocket-floor:bottom")),
            "{findings:?}"
        );
    }

    /// A wedge-sculpted bottom whose battery pocket floor follows the sloped
    /// underside at `floor_stock` perpendicular distance.
    fn sloped_pocket_bottom(floor_stock: f64) -> (MechanicalConfiguration, CaseIR) {
        let mut config = configuration("board");
        let mut process =
            crate::mechanical::profiles::default_layer_process("bottom", PlateMethod::Cnc, 7.0);
        process.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
        process.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
        process.constraints_version = JLC_VERSION.into();
        config.part_processes = Some(vec![process]);
        let mut body = crate::mechanical::profiles::plate_case_ir(
            0,
            "bottom",
            "Bottom",
            "board",
            Some(-4.0),
            7.0,
            vec![rectangle(0.0, 0.0, 50.0, 50.0)],
        );
        let theta = 10.0f64.to_radians();
        let (sin, cos) = theta.sin_cos();
        let origin = Vec3 {
            x: 25.0,
            y: 0.0,
            z: -1.0,
        };
        let normal = Vec3 {
            x: 0.0,
            y: -sin,
            z: -cos,
        };
        let floor_origin = Vec3 {
            x: origin.x - normal.x * floor_stock,
            y: origin.y - normal.y * floor_stock,
            z: origin.z - normal.z * floor_stock,
        };
        body.body.ops = vec![
            BodyOp::Extrude {
                id: "bottom-stock:0".into(),
                outer: ExactRing::from_polygon(&rect_points(0.0, 0.0, 50.0, 50.0)),
                holes: vec![],
                z_min: -4.0,
                z_max: 3.0,
                semantic: None,
            },
            BodyOp::SubtractSlopedPocket {
                id: "battery-pocket".into(),
                ring: ExactRing::from_polygon(&rect_points(10.0, 2.0, 40.0, 18.0)),
                z_max: 3.0,
                floor_origin,
                floor_normal: normal,
                semantic: Some(FeatureSemantic::BatteryPocket),
            },
            BodyOp::ClipPlane {
                id: "typing-wedge".into(),
                origin,
                normal,
                semantic: Some(FeatureSemantic::TypingWedge),
            },
        ];
        (config, body)
    }

    #[test]
    fn battery_pocket_floor_is_constant_on_a_parallel_sloped_pocket() {
        let floor_stock = 1.2;
        let (config, body) = sloped_pocket_bottom(floor_stock);
        let process = process(&config, "bottom").expect("bottom process");
        let rules = DfmRuleSet::for_profile(process.profile);
        let mut findings = Vec::new();
        let check = BodyCheck {
            body: &body.body,
            process,
            rules,
            findings: &mut findings,
        };
        let opening = CaseOpening {
            points: rect_points(10.0, 2.0, 40.0, 18.0),
            z: -2.0,
            height: 5.0,
        };
        let floor = check
            .battery_pocket_floor(&opening)
            .expect("sloped battery pocket floor");
        assert!(
            (floor - floor_stock).abs() < 1e-9,
            "expected {floor_stock}, got {floor}"
        );
    }

    #[test]
    fn sloped_battery_pocket_with_thick_floor_passes() {
        let (config, body) = sloped_pocket_bottom(1.2);
        let prepared = crate::case::prepare(&CaseAssemblyIR {
            revision: 0,
            bodies: vec![body],
        })
        .expect("prepares");
        let findings = check(
            &config,
            &crate::mechanical::empty_assembly(0, &[]),
            &prepared,
        );
        assert!(
            !findings
                .iter()
                .any(|finding| finding.id.starts_with("mechanical:dfm:pocket-floor:bottom")),
            "{findings:?}"
        );
    }

    #[test]
    fn sloped_battery_pocket_with_thin_floor_errors() {
        let (config, body) = sloped_pocket_bottom(0.5);
        let prepared = crate::case::prepare(&CaseAssemblyIR {
            revision: 0,
            bodies: vec![body],
        })
        .expect("prepares");
        let findings = check(
            &config,
            &crate::mechanical::empty_assembly(0, &[]),
            &prepared,
        );
        let finding = findings
            .iter()
            .find(|finding| finding.id == "mechanical:dfm:pocket-floor:bottom:opening:0")
            .unwrap_or_else(|| panic!("expected a pocket-floor finding, got {findings:?}"));
        assert_eq!(finding.severity, Severity::Error);
        assert!(finding.message.contains("0.500 mm"), "{}", finding.message);
    }

    #[test]
    fn sloped_pocket_requires_multi_setup() {
        let (_, body) = sloped_pocket_bottom(1.2);
        assert!(rules::requires_multi_setup(&body.body));
    }

    #[test]
    fn horizontal_sloped_pocket_does_not_require_multi_setup() {
        let mut body = crate::mechanical::profiles::plate_case_ir(
            0,
            "bottom",
            "Bottom",
            "board",
            Some(-4.0),
            7.0,
            vec![rectangle(0.0, 0.0, 50.0, 50.0)],
        );
        body.body.ops = vec![
            BodyOp::Extrude {
                id: "bottom-stock:0".into(),
                outer: ExactRing::from_polygon(&rect_points(0.0, 0.0, 50.0, 50.0)),
                holes: vec![],
                z_min: -4.0,
                z_max: 3.0,
                semantic: None,
            },
            BodyOp::SubtractSlopedPocket {
                id: "battery-pocket".into(),
                ring: ExactRing::from_polygon(&rect_points(10.0, 2.0, 40.0, 18.0)),
                z_max: 3.0,
                floor_origin: Vec3 {
                    x: 25.0,
                    y: 10.0,
                    z: -2.0,
                },
                floor_normal: Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: -1.0,
                },
                semantic: Some(FeatureSemantic::BatteryPocket),
            },
        ];
        assert!(!rules::requires_multi_setup(&body.body));
    }

    #[test]
    fn strict_cnc_plastic_battery_pocket_near_mount_bore_does_not_fail_web() {
        let (mut config, mut body) = wedge_bottom(-0.5);
        let process = config
            .part_processes
            .as_mut()
            .and_then(|processes| processes.first_mut())
            .expect("bottom process");
        process.profile = Some(ManufacturingProcessProfile::JlcCncPlastic);
        process.material = ManufacturingProcessProfile::JlcCncPlastic.material_options()[0].into();
        // Place a 3 mm mount bore 0.8 mm from the pocket edge (< 1.2 mm CNC-plastic min_web).
        body.body.ops.insert(
            1,
            BodyOp::SubtractCylinder {
                id: "mount:m1".into(),
                at: Vec2 { x: 7.7, y: 10.0 },
                radius: 1.5,
                z_min: -4.0,
                z_max: 3.0,
                semantic: Some(FeatureSemantic::HeatSetInsert),
            },
        );
        let prepared = crate::case::prepare(&CaseAssemblyIR {
            revision: 0,
            bodies: vec![body],
        })
        .expect("prepares");
        let findings = check(
            &config,
            &crate::mechanical::empty_assembly(0, &[]),
            &prepared,
        );
        assert!(
            !findings.iter().any(|finding| {
                finding.id.starts_with("mechanical:dfm:web:bottom")
                    || finding.id.starts_with("mechanical:dfm:pocket-floor:bottom")
            }),
            "{findings:?}"
        );
    }
}
