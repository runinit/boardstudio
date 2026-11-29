//! JLCPCB capability screening for the generated case geometry.

use super::default_material;
use crate::geometry2d::{cross, distance, point_segment_distance, points_bounds, ring_distance};
use crate::model::*;
use boardstudio_contracts::polygon_contains;

pub(crate) const LEGACY_VERSION: &str = "2026-09-24";
pub(crate) const JLC_VERSION: &str = "2026-11-jlc-v1";
const EPSILON: f64 = 1e-7;

mod rules;
pub(crate) use rules::DfmRuleSet;
use rules::Minimum;

struct Process<'a> {
    profile: ManufacturingProcessProfile,
    material: &'a str,
    strict: bool,
}

fn process<'a>(config: &'a MechanicalConfiguration, part_id: &str) -> Option<Process<'a>> {
    let record = config
        .part_processes
        .iter()
        .flatten()
        .find(|p| p.part_id == part_id)
        .or_else(|| {
            if matches!(part_id, "retainer" | "middle-frame") || part_id.starts_with("spacer:") {
                config
                    .part_processes
                    .iter()
                    .flatten()
                    .find(|p| p.part_id == "plate")
            } else {
                None
            }
        });
    if part_id.ends_with("foam") || part_id.starts_with("gasket:") {
        return None;
    }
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

pub(crate) fn bottom_rules(config: &MechanicalConfiguration) -> Option<DfmRuleSet> {
    let process = process(config, "bottom")?;
    process
        .strict
        .then(|| DfmRuleSet::for_profile(process.profile))
}

/// A direct dimension edit for findings tied to the configured bottom wall or floor.
pub fn dfm_dimension_fix(
    config: &MechanicalConfiguration,
    finding: &Finding,
) -> Option<(super::change::MechanicalDimension, f64)> {
    use super::change::MechanicalDimension;
    let rules = DfmRuleSet::for_profile(process(config, "bottom")?.profile);
    match finding.id.as_str() {
        "mechanical:dfm:wall:bottom" => {
            Some((MechanicalDimension::WallThickness, rules.min_wall?.1))
        }
        "mechanical:dfm:floor:bottom" => {
            Some((MechanicalDimension::BottomThickness, rules.min_floor.1))
        }
        _ => None,
    }
}

pub(super) fn process_profile(
    config: &MechanicalConfiguration,
    part_id: &str,
) -> Option<ManufacturingProcessProfile> {
    process(config, part_id).map(|entry| entry.profile)
}

pub(super) fn cavity_corner_radius(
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

pub(super) fn base_cavity_radius(config: &MechanicalConfiguration, part_id: &str) -> Option<f64> {
    DfmRuleSet::for_profile(process(config, part_id)?.profile)
        .pocket_tool
        .map(|tool| tool.radius.1)
}

/// A mitered 90 degree pocket needs this much offset before the cutter rounds it.
pub(super) fn cavity_clearance(clearance: f64, radius: Option<f64>) -> f64 {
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

impl BodyCheck<'_> {
    fn emit(&mut self, code: &str, feature: Option<&str>, severity: Severity, message: String) {
        let part_id = &self.body.id;
        let mut target_ids = vec![part_id.clone()];
        let mut id = format!("mechanical:dfm:{code}:{part_id}");
        if let Some(feature) = feature {
            target_ids.push(feature.into());
            id = format!("{id}:{feature}");
        }
        self.findings.push(Finding {
            id,
            severity,
            scope: Scope::Case,
            message,
            target_ids,
        });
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
            // Legacy documents adopt inferred rules as advisory screening. Existing
            // assemblies (including 2 mm OuterGasket floors) remain buildable.
            let severity = if (actual <= 0.0 && code == "pocket-floor")
                || (self.process.strict && actual + EPSILON < error)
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

    fn pocket_tool(&mut self, depth: f64) {
        let Some(tool) = self.rules.pocket_tool else {
            return;
        };
        let radius = self.body.cavity_corner_radius.unwrap_or(0.);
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

    fn check_geometry(&mut self, regions: &[PreparedCaseRegion]) {
        for (region_index, region) in regions.iter().enumerate() {
            for (i, hole) in region.holes.iter().enumerate() {
                let feature = format!("contour:{region_index}:{i}");
                self.contour_hole(&feature, hole);
                let mut web = ring_distance(hole, &region.outer);
                for other in region.holes.iter().skip(i + 1) {
                    web = web.min(ring_distance(hole, other));
                }
                for cavity in &region.cavities {
                    let gap = ring_distance(hole, cavity);
                    // Through cuts entirely inside the pocket are in the floor.
                    if gap > EPSILON && !polygon_contains(cavity, hole[0]) {
                        web = web.min(gap);
                    }
                }
                self.web(Some(&feature), web);
            }
            for (i, mount) in region.mounts.iter().enumerate() {
                self.hole(Some(&mount.id), mount.hole_diameter);
                if mount.kind == MountKind::Boss
                    && let Some(diameter) = mount.boss_diameter
                    && let Some((clearance, _)) = self.rules.boss_radial_wall
                {
                    self.minimum(
                        "boss-wall",
                        Some(&mount.id),
                        (diameter - mount.hole_diameter) / 2.,
                        Minimum(clearance, clearance),
                        "boss radial wall",
                        "Increase the boss diameter",
                    );
                }
                let radius = mount.hole_diameter / 2.;
                let mut web = point_ring_distance(mount.at, &region.outer) - radius;
                for hole in &region.holes {
                    web = web.min(point_ring_distance(mount.at, hole) - radius);
                }
                for cavity in &region.cavities {
                    if !polygon_contains(cavity, mount.at) {
                        web = web.min(point_ring_distance(mount.at, cavity) - radius);
                    }
                }
                for other in region.mounts.iter().skip(i + 1) {
                    web = web.min(distance(mount.at, other.at) - radius - other.hole_diameter / 2.);
                }
                self.web(Some(&mount.id), web);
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
            if self.rules.pocket_tool.is_some() && crate::mechanical_checks::sharp_corner(hole) {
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

    fn seats(&mut self, base: f64, top: f64) {
        for feature in self.body.features.iter().flatten() {
            let (id, at, low, height, width, narrow) = match feature {
                CaseFeature::RoundSeat {
                    id,
                    at,
                    z,
                    height,
                    diameter,
                } => (id, at, *z, height, *diameter, *diameter),
                CaseFeature::ConicalSeat {
                    id,
                    at,
                    z,
                    height,
                    diameter,
                    end_diameter,
                } => (id, at, *z, height, *diameter, *end_diameter),
                CaseFeature::SupportPrism { .. } => continue,
            };
            self.hole(Some(id), narrow);
            let high = low + height;
            let insert = id.starts_with("insert:") || id.starts_with("insert-lead:");
            let tap = id.starts_with("tap:");
            let cnc = self.rules.pocket_tool.is_some();
            // The lead is part of the same bore; report hardware compatibility once.
            if id.starts_with("insert:")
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
            for feature in self.body.features.iter().flatten() {
                if let CaseFeature::SupportPrism {
                    points, z, height, ..
                } = feature
                    && polygon_contains(points, *at)
                {
                    seat_base = seat_base.min(*z);
                    seat_top = seat_top.max(z + height);
                    if (insert || tap)
                        && let Some((_, surround)) = self.rules.boss_radial_wall
                    {
                        self.minimum(
                            "boss-wall",
                            Some(id),
                            point_ring_distance(*at, points) - width / 2.,
                            Minimum(surround, surround),
                            "insert or tap surround",
                            "Widen the closure boss",
                        );
                    }
                }
            }
            if id.starts_with("head:") {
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

    fn openings(
        &mut self,
        regions: &[PreparedCaseRegion],
        base: f64,
        top: f64,
        nut_floor: Option<f64>,
    ) {
        let openings = self.body.openings.as_deref().unwrap_or_default();
        let mut cavity_depth: f64 = 0.0;
        for (i, opening) in openings.iter().enumerate() {
            let id = format!("opening:{i}");
            let high = opening.z + opening.height;
            if high <= base + EPSILON || opening.z >= top - EPSILON {
                continue;
            }
            let Some(region) = regions.iter().find(|region| {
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
            self.hole(
                Some(&id),
                if side_access {
                    width.min(opening.height)
                } else {
                    width
                },
            );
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
            let legacy_nut = nut_floor.is_some()
                && opening.points.len() == 6
                && region.mounts.iter().any(|mount| {
                    mount.id.starts_with("closure:") && polygon_contains(&opening.points, mount.at)
                })
                && opening.z <= base + EPSILON;
            let floor = if let Some(floor) = nut_floor.filter(|_| legacy_nut) {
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
            let mut web = if side_access { f64::INFINITY } else { edge };
            if !side_access
                && self.body.kind == CaseKind::Plate
                && high >= top - EPSILON
                && opening.z > base + EPSILON
            {
                cavity_depth = cavity_depth.max(top - opening.z);
            }
            for hole in &region.holes {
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
                let gap = point_ring_distance(mount.at, &opening.points) - mount.hole_diameter / 2.;
                if gap > EPSILON && !polygon_contains(&opening.points, mount.at) {
                    web = web.min(gap);
                }
            }
            for other in openings.iter().skip(i + 1) {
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
            self.pocket_tool(cavity_depth);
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

fn point_ring_distance(point: Vec2, ring: &[Vec2]) -> f64 {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .take(ring.len())
        .map(|(&a, &b)| point_segment_distance(point, a, b))
        .fold(f64::INFINITY, f64::min)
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
    if crate::mechanical_checks::sharp_corner(points) {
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

pub(super) fn check(
    config: &MechanicalConfiguration,
    assembly: &MechanicalAssembly,
    prepared: &PreparedCaseAssemblyIR,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for part in &prepared.bodies {
        let body = &part.body;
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
        let wall_height = if body.kind == CaseKind::Plate {
            0.
        } else {
            body.wall_height.unwrap_or(0.)
        };
        let outer_gasket_bottom = body.id == "bottom"
            && body.kind == CaseKind::Plate
            && config.mount == MechanicalMount::Gasket
            && config.internal_gasket.is_none();
        if (wall_height > 0.0 || outer_gasket_bottom)
            && let (Some(wall), Some(min_wall)) = (body.wall_thickness, check.rules.min_wall)
        {
            check.minimum(
                "wall",
                None,
                wall,
                min_wall,
                "wall thickness",
                "Thicken the wall",
            );
        }
        let floor = if outer_gasket_bottom {
            config.bottom_thickness
        } else {
            body.thickness
        };
        check.minimum(
            "floor",
            None,
            floor,
            check.rules.min_floor,
            "stock or floor thickness",
            "Increase the finished thickness",
        );
        if wall_height > 0.0
            && part
                .regions
                .iter()
                .any(|region| !region.cavities.is_empty())
        {
            check.pocket_tool(wall_height);
        }
        if let Some(gasket) = &body.gasket {
            check.pocket_floor("gasket-groove", body.thickness + wall_height - gasket.depth);
        }
        let base = body.z.unwrap_or(0.);
        let top = base + body.thickness + wall_height;
        check.check_geometry(&part.regions);
        check.openings(
            &part.regions,
            base,
            top,
            outer_gasket_bottom.then_some(floor),
        );
        check.seats(base, top);
        check.hardware(&assembly.generated_hardware);
        check.hardware(config.hardware.as_deref().unwrap_or_default());
    }
    findings
}

#[cfg(test)]
mod tests;
