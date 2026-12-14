//! Top-face display windows, acrylic recess pockets, and bottom access pinholes.
//!
//! Each part's declarative [`TopInterface`]s compile into three cuts:
//!
//! - a body cutout through the switch plate so the component clears it,
//! - a window aperture through every upper shell above the plate
//!   ([`BodyRole::TopCase`], sandwich [`BodyRole::MidLayer`]s, or a
//!   recessed-tray rim the aperture overlaps), plus an underside recess pocket
//!   seating the acrylic window ledge when the interface carries a [`RecessSpec`],
//! - a pinhole through the bottom floor for interfaces targeting the physical
//!   bottom face.
//!
//! Every cut lands as a tagged [`BodyOp::SubtractPrism`]; a bridged display
//! roof over a framed bezel lands as a [`BodyOp::UnionPrism`].

pub mod usb_relief;

use crate::geometry2d::{as_ccw, outer_rings};
use crate::mechanical::clearance::resolve_top_interfaces;
use crate::mechanical::datums::{body_ops_z_span, body_z_span};
use crate::mechanical::keepouts::edge_distance;
use crate::mechanical::profiles::transform_part_points;
use crate::mechanical::rules::effective_wall_thickness;
use crate::mechanical::types::case_finding;
use crate::model::*;

/// Minimum plate clearance ring around a top-interface body (mm).
const MIN_PLATE_CLEARANCE_MM: f64 = 0.15;

/// Minimum solid lip kept above an acrylic recess pocket so the pocket never
/// blows out through the bezel exterior (mm).
const MIN_RECESS_RETENTION_MM: f64 = 0.8;

pub fn apply(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
) {
    let Some(board) = document
        .boards
        .iter()
        .find(|board| board.id == config.board_id)
    else {
        return;
    };
    let enclosure_top_z = bodies
        .iter()
        .filter(|body| !body.body.role.is_soft_element())
        .filter_map(body_z_span)
        .map(|(_, top)| top)
        .fold(f64::NEG_INFINITY, f64::max);
    // Swept USB footprints for bridge-overlap warnings (Lane B); empty when no
    // USB cable ports sit on the board.
    let usb_footprints = usb_relief::usb_footprints(document, config);
    let mut cutter = Cutter {
        config,
        bodies,
        diagnostics,
        enclosure_top_z,
        usb_footprints: &usb_footprints,
    };
    let definitions: std::collections::HashMap<&str, &PartDefinition> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(document);
    for part in document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id) && !part.is_visual_only())
    {
        let Some(&definition) = definitions.get(part.definition_id.as_str()) else {
            continue;
        };
        let interfaces = resolve_top_interfaces(part, definition);
        if interfaces.is_empty() {
            continue;
        }
        let evaluated = poses.evaluated_part(part);
        let base_z = crate::mechanical::clearance::part_z_offset_mm(
            document,
            &config.board_id,
            part,
            &definitions,
        )
        .unwrap_or(0.0);
        for iface in &interfaces {
            cutter.cut_one(part, &evaluated, base_z, iface);
        }
    }
}

struct Cutter<'a> {
    config: &'a MechanicalConfiguration,
    bodies: &'a mut [CaseIR],
    diagnostics: &'a mut Vec<Finding>,
    enclosure_top_z: f64,
    usb_footprints: &'a [(String, Vec<Vec2>, f64, f64)],
}

impl Cutter<'_> {
    fn cut_one(&mut self, part: &Part, evaluated: &Part, base_z: f64, iface: &TopInterface) {
        if !valid_interface(iface) {
            self.diagnostics.push(case_finding(
                format!("mechanical:top-interface-invalid:{}:{}", part.id, iface.id),
                Severity::Warning,
                format!(
                    "Part '{}' interface '{}' has invalid geometry and was skipped.",
                    part.id, iface.id
                ),
                vec![part.id.clone()],
            ));
            return;
        }
        // `TopInterfaceFace` is relative to the part's own mounting side, so a
        // back-side part with a `Top` face (e.g. a reset switch) targets the
        // physical bottom face, and vice versa.
        let physical_top = matches!(
            (&evaluated.side, iface.face),
            (Side::Front, TopInterfaceFace::Top) | (Side::Back, TopInterfaceFace::Bottom)
        );
        if physical_top {
            self.cut_top(part, evaluated, base_z, iface);
        } else {
            self.cut_bottom(part, evaluated, iface);
        }
    }

    fn cut_top(&mut self, part: &Part, evaluated: &Part, base_z: f64, iface: &TopInterface) {
        let body_world = as_ccw(transform_part_points(evaluated, &iface.body));
        let aperture_local: &[Vec2] = iface.aperture.as_deref().unwrap_or(&iface.body);
        let aperture_world = as_ccw(transform_part_points(evaluated, aperture_local));
        let semantic = interface_semantic(iface);
        let top_shell = self.topmost_upper_shell(&aperture_world);
        self.cut_intermediate_layers(part, base_z, iface, &body_world, semantic, top_shell);
        if let Some(index) = top_shell {
            self.cut_exterior_roof(index, part, iface, &body_world, &aperture_world, semantic);
        }
        self.check_proud(part, base_z, iface);
    }

    fn topmost_upper_shell(&self, aperture_world: &[Vec2]) -> Option<usize> {
        let plate_to_pcb = self.config.plate_to_pcb;
        self.bodies
            .iter()
            .enumerate()
            .filter(|(_, body)| is_upper_shell(body, plate_to_pcb, aperture_world, self.config))
            .max_by(|(_, a), (_, b)| {
                let top_a = body_z_span(a).map_or(f64::NEG_INFINITY, |(_, hi)| hi);
                let top_b = body_z_span(b).map_or(f64::NEG_INFINITY, |(_, hi)| hi);
                top_a.total_cmp(&top_b)
            })
            .map(|(index, _)| index)
    }

    fn cut_intermediate_layers(
        &mut self,
        part: &Part,
        base_z: f64,
        iface: &TopInterface,
        body_world: &[Vec2],
        semantic: FeatureSemantic,
        top_shell: Option<usize>,
    ) {
        let distance = self.config.clearance.max(MIN_PLATE_CLEARANCE_MM);
        let rings = self.offset_rings(body_world, distance, "plate", part, iface);
        if rings.is_empty() {
            return;
        }
        let part_lo = base_z + iface.z_bottom;
        let part_hi = part_lo + iface.height;
        for (index, body_ir) in self.bodies.iter_mut().enumerate() {
            if Some(index) == top_shell {
                continue;
            }
            let role = body_ir.body.role;
            if role.is_soft_element() || role == BodyRole::BottomCase {
                continue;
            }
            let Some((layer_lo, layer_hi)) = body_z_span(body_ir) else {
                continue;
            };
            let is_plate = role == BodyRole::Plate;
            let crosses_z = layer_hi > part_lo + 1e-6 && layer_lo < part_hi - 1e-6;
            if !is_plate && !crosses_z {
                continue;
            }
            for ring in &rings {
                push_cut(
                    &mut body_ir.body,
                    &cut_id(part, iface, "plate"),
                    ExactRing::from_polygon(ring),
                    layer_lo,
                    layer_hi,
                    semantic,
                );
            }
        }
    }

    fn cut_exterior_roof(
        &mut self,
        index: usize,
        part: &Part,
        iface: &TopInterface,
        body_world: &[Vec2],
        aperture_world: &[Vec2],
        semantic: FeatureSemantic,
    ) {
        let (shell_lo, shell_hi, is_tray, has_holes, body_id) = {
            let Some(body_ir) = self.bodies.get(index) else {
                return;
            };
            let Some((lo, hi)) = roof_band(body_ir) else {
                return;
            };
            (
                lo,
                hi,
                // Tray = bottom shell only: top-case lids carry skirt walls
                // too, and must still bridge roof stock over the keywell.
                body_ir.body.role == BodyRole::BottomCase,
                body_ir.contours.iter().any(|c| c.hole),
                body_ir.body.id.clone(),
            )
        };

        // On framed bezels (Gasket top-case, TopMount top-case, Sandwich top
        // bezel), reserve real roof stock over the interface by bridging its
        // cover polygon across the interior keywell hole, then hollow beneath
        // the roof for module body clearance before cutting the aperture and
        // acrylic recess ledge.
        let (bridge, cover_rings) = if !is_tray && has_holes {
            let cover_margin = (self.config.wall_thickness).max(2.0);
            let cover = self.offset_rings(body_world, cover_margin, &body_id, part, iface);
            let bridge = self
                .bodies
                .get_mut(index)
                .and_then(|body_ir| bridge_frame_holes(body_ir, &cover));
            (bridge, cover)
        } else {
            (None, Vec::new())
        };
        let bridged = bridge.is_some();

        // A display bridge covering a swept USB footprint blocks the cable
        // path (the boot cannot seat under solid roof stock), so fail loudly;
        // Wave 2 moves hardware. Never silently clip the connector.
        if bridged && !self.usb_footprints.is_empty() {
            let hits = usb_relief::bridge_usb_overlaps(
                &cover_rings,
                self.usb_footprints,
                shell_lo,
                shell_hi,
            );
            for usb_part in hits {
                self.diagnostics.push(case_finding(
                    format!("mechanical:usb-bridge-overlap:{usb_part}:{}", part.id),
                    Severity::Error,
                    format!(
                        "Display '{}' roof bridge overlaps the USB-C cable corridor of '{usb_part}'; move one of them so the boot seats.",
                        part.id,
                    ),
                    vec![part.id.clone(), usb_part],
                ));
            }
        }

        let (roof_lo, roof_hi) = if bridged {
            let desired_roof = iface
                .recess
                .as_ref()
                .map_or(2.0, |r| (r.depth_mm + 1.0).max(2.0));
            ((shell_hi - desired_roof).max(shell_lo), shell_hi)
        } else {
            (shell_lo, shell_hi)
        };

        // Hollow the full bridged overhang beneath `roof_lo` so the display
        // roof forms a clean horizontal slab without hanging skirts dipping
        // into the PCB/MCU cavity below.
        let body_clearance = if bridged && roof_lo > shell_lo + 1e-6 {
            cover_rings
        } else {
            Vec::new()
        };

        // Never carve an underside acrylic recess into a Tray rim wall.
        let pocket = (!is_tray)
            .then(|| recess_pocket(iface, roof_lo, roof_hi))
            .flatten();
        let wide = pocket
            .map(|(ledge, _)| self.offset_rings(aperture_world, ledge, &body_id, part, iface))
            .unwrap_or_default();

        let Some(body_ir) = self.bodies.get_mut(index) else {
            return;
        };
        // The bridged cover becomes real roof stock before any cut: insert it
        // right after the base extrusions so earlier and later cuts still apply.
        for ring in bridge.into_iter().flatten() {
            let ops = &mut body_ir.body.ops;
            let id = unique_op_id(ops, &cut_id(part, iface, "roof"));
            let at = ops
                .iter()
                .rposition(|op| matches!(op, BodyOp::Extrude { .. }))
                .map_or(0, |last| last + 1);
            ops.insert(
                at,
                BodyOp::UnionPrism {
                    id,
                    ring: ExactRing::from_polygon(&ring),
                    z_min: roof_lo,
                    z_max: roof_hi,
                    allow_exterior: false,
                    semantic: None,
                },
            );
        }
        for ring in body_clearance {
            push_cut(
                &mut body_ir.body,
                &cut_id(part, iface, "cavity"),
                ExactRing::from_polygon(&ring),
                shell_lo,
                roof_lo,
                semantic,
            );
        }
        push_cut(
            &mut body_ir.body,
            &cut_id(part, iface, "window"),
            ExactRing::from_polygon(aperture_world),
            roof_lo,
            roof_hi,
            semantic,
        );
        if let Some((_, pocket_top)) = pocket {
            for ring in wide {
                push_cut(
                    &mut body_ir.body,
                    &cut_id(part, iface, "recess"),
                    ExactRing::from_polygon(&ring),
                    roof_lo,
                    pocket_top,
                    semantic,
                );
            }
        }
    }

    fn cut_bottom(&mut self, part: &Part, evaluated: &Part, iface: &TopInterface) {
        let local: &[Vec2] = iface.aperture.as_deref().unwrap_or(&iface.body);
        let points = as_ccw(transform_part_points(evaluated, local));
        for body_ir in self
            .bodies
            .iter_mut()
            .filter(|body| body.body.role == BodyRole::BottomCase)
        {
            let (Some(z), thickness) = (body_ir.body.z, body_ir.body.thickness) else {
                continue;
            };
            if !z.is_finite() || !thickness.is_finite() || thickness <= 0.0 {
                continue;
            }
            push_cut(
                &mut body_ir.body,
                &cut_id(part, iface, "pinhole"),
                ExactRing::from_polygon(&points),
                z,
                z + thickness,
                FeatureSemantic::AccessHole,
            );
        }
    }

    fn check_proud(&mut self, part: &Part, base_z: f64, iface: &TopInterface) {
        if !self.enclosure_top_z.is_finite() {
            return;
        }
        let max_proud = if iface.max_proud_mm.is_finite() {
            iface.max_proud_mm
        } else {
            0.0
        };
        let part_top_z = base_z + iface.z_bottom + iface.height;
        let limit = self.enclosure_top_z + max_proud;
        if part_top_z > limit + 1e-6 {
            let overshoot = part_top_z - limit;
            self.diagnostics.push(case_finding(
                format!("mechanical:top-interface-proud:{}:{}", part.id, iface.id),
                Severity::Warning,
                format!(
                    "Part '{}' interface '{}' rises {overshoot:.2} mm above the enclosure top (part top {part_top_z:.2} mm, limit {limit:.2} mm).",
                    part.id, iface.id
                ),
                vec![part.id.clone()],
            ));
        }
    }

    fn offset_rings(
        &mut self,
        points: &[Vec2],
        distance: f64,
        body_id: &str,
        part: &Part,
        iface: &TopInterface,
    ) -> Vec<Vec<Vec2>> {
        match crate::case::offset_polygon(points, distance, body_id) {
            Ok(rings) => rings.into_iter().filter(|ring| ring.len() >= 3).collect(),
            Err(message) => {
                self.diagnostics.push(case_finding(
                    format!("mechanical:top-interface-offset:{}:{}", part.id, iface.id),
                    Severity::Warning,
                    format!(
                        "Part '{}' interface '{}' could not be offset: {message}",
                        part.id, iface.id
                    ),
                    vec![part.id.clone()],
                ));
                Vec::new()
            }
        }
    }
}

/// Bridge a display bezel cover polygon across the interior hole contours of
/// a framed top shell so solid roof material exists over the display before
/// cutting the viewing aperture and acrylic recess pocket. Returns the cover
/// rings that fill hole area (empty when the cover misses every hole), or
/// `None` when the shell has no holes to bridge. The body's profile contours
/// keep the bridged keywell for preparation and port fitting.
fn bridge_frame_holes(body_ir: &mut CaseIR, cover: &[Vec<Vec2>]) -> Option<Vec<Vec<Vec2>>> {
    if cover.is_empty() {
        return None;
    }
    let outers = outer_rings(&body_ir.contours);
    let hole_as_solids: Vec<Contour> = body_ir
        .contours
        .iter()
        .filter(|c| c.hole)
        .map(|c| Contour {
            hole: false,
            points: c.points.clone(),
        })
        .collect();
    if hole_as_solids.is_empty() || outers.is_empty() {
        return None;
    }
    let cover_contours: Vec<Contour> = cover
        .iter()
        .map(|points| Contour {
            hole: false,
            points: points.clone(),
        })
        .collect();
    let overlay = |rule| {
        crate::geometry2d::shapes_ref_to_contours(&crate::geometry::overlay(
            &crate::geometry2d::paths(&hole_as_solids),
            &crate::geometry2d::paths(&cover_contours),
            rule,
        ))
    };
    let remaining_holes = overlay(crate::geometry::BooleanOverlayRule::Difference);
    // Islands inside a fill are frame stock already, so only exteriors union.
    let fill = overlay(crate::geometry::BooleanOverlayRule::Intersect)
        .into_iter()
        .filter(|ring| !ring.hole && ring.points.len() >= 3)
        .map(|ring| ring.points)
        .collect();
    let mut updated = outers;
    for ring in remaining_holes {
        if ring.points.len() >= 3 {
            // `!ring.hole` is the remaining keywell opening (hole in the top shell);
            // `ring.hole` is an isolated cover island inside the opening (solid stock).
            updated.push(Contour {
                hole: !ring.hole,
                points: ring.points,
            });
        }
    }
    body_ir.contours = updated;
    Some(fill)
}

/// Push a tagged prism cut with an id unique within the body (`{hint}:{n}`).
fn push_cut(
    body: &mut CaseBody,
    id_hint: &str,
    ring: ExactRing,
    z_min: f64,
    z_max: f64,
    semantic: FeatureSemantic,
) {
    let id = format!("{id_hint}:{}", body.ops.len());
    body.ops.push(BodyOp::SubtractPrism {
        id,
        ring,
        z_min,
        z_max,
        semantic: Some(semantic),
    });
}

fn unique_op_id(ops: &[BodyOp], base: &str) -> String {
    let taken = |id: &str| ops.iter().any(|op| op.id() == id);
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|counter| format!("{base}:{counter}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| base.to_string())
}

/// Z band of the body's top solid that a downward window aperture must pierce:
/// the full slab for plates, the roof slab at the top of stock for lids, and
/// the rim-wall band above the floor for trays (the tray floor itself is never
/// cut).
fn roof_band(body: &CaseIR) -> Option<(f64, f64)> {
    let z = body.body.z?;
    let thickness = body.body.thickness;
    if !z.is_finite() || !thickness.is_finite() || thickness <= 0.0 {
        return None;
    }
    if body.body.is_lid_shell() {
        // Lid roofs sit at the top of stock. Thickness covers the roof slab
        // (two-piece or integrated plate) or the full shell height (gasket),
        // so anchor the band to the stock top instead of stacking slab below
        // wall like a tray.
        let top = body_ops_z_span(&body.body.ops).map_or(z + thickness, |(_, hi)| hi);
        if !top.is_finite() || top <= z {
            return None;
        }
        return Some(((top - thickness).max(z), top));
    }
    match body.body.role {
        BodyRole::BottomCase => {
            let wall = body.body.wall_height_from_ops();
            if !wall.is_finite() || wall <= 0.0 {
                return None;
            }
            Some((z + thickness, z + thickness + wall))
        }
        _ => Some((z, z + thickness)),
    }
}

/// Upper shells a top-face window must pierce: top cases and sandwich mid
/// layers whose top sits above the plate, plus a recessed-tray bottom whose
/// rim crosses the aperture.
fn is_upper_shell(
    body: &CaseIR,
    plate_to_pcb: f64,
    aperture: &[Vec2],
    config: &MechanicalConfiguration,
) -> bool {
    let Some((_, top)) = body_z_span(body) else {
        return false;
    };
    if !top.is_finite() || top <= plate_to_pcb {
        return false;
    }
    if body.body.is_lid_shell() {
        return true;
    }
    match body.body.role {
        BodyRole::MidLayer => true,
        BodyRole::BottomCase => rim_overlaps_aperture(body, aperture, config),
        _ => false,
    }
}

/// Whether a recessed-tray `bottom` rim crosses the window aperture: an
/// aperture vertex buried in the rim band, or an exterior vertex inside the
/// aperture. Interior displays under the open tub need no rim cut.
fn rim_overlaps_aperture(
    body: &CaseIR,
    aperture: &[Vec2],
    config: &MechanicalConfiguration,
) -> bool {
    if aperture.len() < 3 {
        return false;
    }
    let wall = effective_wall_thickness(config);
    let reach = if wall.is_finite() { wall.max(0.0) } else { 0.0 };
    body.contours.iter().filter(|ring| !ring.hole).any(|ring| {
        aperture.iter().any(|vertex| {
            polygon_contains(&ring.points, *vertex) && edge_distance(&ring.points, *vertex) <= reach
        }) || ring
            .points
            .iter()
            .any(|vertex| polygon_contains(aperture, *vertex))
    })
}

/// Underside pocket `(ledge_width, pocket_top)` for an interface recess, or
/// `None` when the recess is absent/invalid or the roof band is too thin to
/// keep the retention lip.
fn recess_pocket(iface: &TopInterface, roof_lo: f64, roof_hi: f64) -> Option<(f64, f64)> {
    let recess = iface.recess.as_ref()?;
    if !recess.depth_mm.is_finite() || recess.depth_mm <= 0.0 {
        return None;
    }
    if !recess.ledge_width_mm.is_finite() || recess.ledge_width_mm <= 0.0 {
        return None;
    }
    let pocket_top = (roof_lo + recess.depth_mm).min(roof_hi - MIN_RECESS_RETENTION_MM);
    (pocket_top > roof_lo).then_some((recess.ledge_width_mm, pocket_top))
}

fn interface_semantic(iface: &TopInterface) -> FeatureSemantic {
    if iface.recess.is_some() || iface.id.contains("display") {
        FeatureSemantic::DisplayWindow
    } else {
        FeatureSemantic::AccessHole
    }
}

fn valid_interface(iface: &TopInterface) -> bool {
    iface.body.len() >= 3
        && iface
            .body
            .iter()
            .all(|point| point.x.is_finite() && point.y.is_finite())
        && iface.aperture.as_ref().is_none_or(|ring| {
            ring.len() >= 3
                && ring
                    .iter()
                    .all(|point| point.x.is_finite() && point.y.is_finite())
        })
        && iface.z_bottom.is_finite()
        && iface.height.is_finite()
        && iface.height > 0.0
}

fn cut_id(part: &Part, iface: &TopInterface, kind: &str) -> String {
    format!("top-{kind}:{}:{}", part.id, iface.id)
}

#[cfg(test)]
mod tests;
