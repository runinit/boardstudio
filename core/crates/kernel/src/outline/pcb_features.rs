//! PCB-composed outline features: gasket-tab placement, flex slots, and their boolean composition.
use super::*;
use i_overlay::core::{fill_rule::FillRule, overlay_rule::OverlayRule};

pub(super) struct PlacedTab {
    part_id: String,
    tab_id: String,
    interface: MountingTabInterface,
}

pub(super) fn is_tab_provider(definition: &crate::model::PartDefinition) -> bool {
    !definition.mounting_tabs.is_empty() || crate::generators::is_gasket_tab(definition)
}

pub fn has_pcb_tabs(doc: &ProjectDoc) -> bool {
    doc.definitions
        .iter()
        .filter(|definition| is_tab_provider(definition))
        .any(|definition| {
            doc.parts
                .iter()
                .any(|part| part.definition_id == definition.id && !part.is_visual_only())
        })
}

pub fn has_pcb_features(doc: &ProjectDoc) -> bool {
    doc.flex_slots.values().any(|slots| !slots.is_empty()) || has_pcb_tabs(doc)
}

pub(super) fn placed_tabs(doc: &ProjectDoc, board: &Board) -> Result<Vec<PlacedTab>, String> {
    let definitions: BTreeMap<_, _> = doc
        .definitions
        .iter()
        .filter(|definition| is_tab_provider(definition))
        .map(|definition| (&definition.id, definition))
        .collect();
    if definitions.is_empty() {
        return Ok(Vec::new());
    }
    let members: BTreeSet<_> = board.part_ids.iter().collect();
    let mut tabs = Vec::new();
    let mut ids = BTreeSet::new();
    for part in doc
        .parts
        .iter()
        .filter(|part| members.contains(&part.id) && !part.is_visual_only())
    {
        let Some(definition) = definitions.get(&part.definition_id) else {
            continue;
        };
        let pose = crate::matrix::layout::evaluated_part_pose(doc, part);
        let world = |p| crate::geometry2d::part_to_world(p, &pose, part.side.clone());
        let world_ring = |ring: &mut ExactRing| {
            ring.start = world(ring.start);
            for segment in &mut ring.segments {
                match segment {
                    RingSegment::Line { end } => *end = world(*end),
                    RingSegment::Arc { end, center, ccw } => {
                        *end = world(*end);
                        *center = world(*center);
                        *ccw ^= part.side == Side::Back;
                    }
                }
            }
        };
        for mut interface in crate::generators::mounting_tabs(part, definition)? {
            let tab_id = format!("{}:{}", part.id, interface.local_id);
            if interface.local_id.is_empty() || !ids.insert(tab_id.clone()) {
                return Err(format!("Gasket tab {tab_id} needs a unique local ID"));
            }
            interface.outward_normal = crate::geometry2d::part_to_world(
                interface.outward_normal,
                &Pose2 {
                    at: Vec2::default(),
                    rotation: pose.rotation,
                },
                part.side.clone(),
            );
            world_ring(&mut interface.material_polygon);
            interface
                .root_relief_cutouts
                .iter_mut()
                .for_each(world_ring);
            for pad in &mut interface.contact_pads {
                pad.points
                    .iter_mut()
                    .for_each(|point| *point = world(*point));
            }
            tabs.push(PlacedTab {
                part_id: part.id.clone(),
                tab_id,
                interface,
            });
        }
    }
    Ok(tabs)
}

pub(super) fn slot_ring(slot: &FlexSlotSpec) -> Result<ExactRing, String> {
    let length = distance(slot.start, slot.end);
    let radius = slot.end_radius_mm;
    if !length.is_finite()
        || length <= 0.0
        || !radius.is_finite()
        || radius <= 0.0
        || !slot.width_mm.is_finite()
        || (slot.width_mm - 2.0 * radius).abs() > 1e-9
    {
        return Err(format!(
            "Flex slot {} needs distinct endpoints and a positive width twice its end radius",
            slot.id
        ));
    }
    let direction = delta(slot.end, slot.start);
    let offset = scale(
        Vec2 {
            x: -direction.y,
            y: direction.x,
        },
        radius / length,
    );
    let start = add(slot.start, offset);
    Ok(ExactRing {
        start,
        segments: vec![
            RingSegment::Line {
                end: add(slot.end, offset),
            },
            RingSegment::Arc {
                end: delta(slot.end, offset),
                center: slot.end,
                ccw: false,
            },
            RingSegment::Line {
                end: delta(slot.start, offset),
            },
            RingSegment::Arc {
                end: start,
                center: slot.start,
                ccw: false,
            },
        ],
    })
}

fn slots<'a>(doc: &'a ProjectDoc, board: &Board) -> impl Iterator<Item = &'a FlexSlotSpec> {
    doc.flex_slots.get(&board.id).into_iter().flatten()
}

fn arc_parameters(start: Vec2, end: Vec2, center: Vec2, ccw: bool) -> Option<(f64, f64, f64)> {
    let a = delta(start, center);
    let b = delta(end, center);
    let radius = a.x.hypot(a.y);
    let first = a.y.atan2(a.x);
    let direction = if ccw { 1.0 } else { -1.0 };
    let sweep = ((b.y.atan2(b.x) - first) * direction).rem_euclid(TAU) * direction;
    (radius.is_finite()
        && radius > 0.0
        && (b.x.hypot(b.y) - radius).abs() <= 1e-8
        && sweep.is_finite()
        && sweep.abs() > 1e-9)
        .then_some((first, sweep, radius))
}

fn arc_point(center: Vec2, angle: f64, radius: f64) -> Vec2 {
    let (sin, cos) = angle.sin_cos();
    add(
        center,
        Vec2 {
            x: radius * cos,
            y: radius * sin,
        },
    )
}

// Flex slots keep 0.00025 mm chord error to preserve near-tangent 0.4 mm slot eligibility
// and 0.381 mm semicircle arc precision after grid rounding within KiCad's 0.001 mm tolerance.
const SLOT_CHORD_ERROR_MM: f64 = 0.00025;
// Gasket tabs match `CASE_CHORD_ERROR_MM` so tab fillets do not inflate PCB contours.
const TAB_CHORD_ERROR_MM: f64 = 0.005;

fn fabrication_path(ring: &ExactRing, chord_error_mm: f64) -> Option<Path> {
    let mut previous = ring.start;
    let mut path = vec![ring.start];
    for &segment in &ring.segments {
        let end =
            match segment {
                RingSegment::Line { end } => end,
                RingSegment::Arc { end, center, ccw } => {
                    let (first, sweep, radius) = arc_parameters(previous, end, center, ccw)?;
                    let step = 2.0 * (1.0 - chord_error_mm / radius).clamp(-1.0, 1.0).acos();
                    let count = (sweep.abs() / step).ceil().max(4.0) as usize;
                    if count > MAX_ARC_SEGMENTS {
                        return None;
                    }
                    path.extend((1..count).map(|i| {
                        arc_point(center, first + sweep * i as f64 / count as f64, radius)
                    }));
                    end
                }
            };
        previous = end;
        path.push(end);
    }
    if previous != ring.start {
        return None;
    }
    let mut path = polygon_path(&path);
    crate::geometry2d::snap_path(&mut path);
    simple(&path).then_some(path)
}

pub fn pcb_feature_arcs(doc: &ProjectDoc, board: &Board) -> Vec<[Vec2; 3]> {
    let mut rings: Vec<_> = slots(doc, board)
        .filter_map(|slot| slot_ring(slot).ok())
        .collect();
    if let Ok(tabs) = placed_tabs(doc, board) {
        for tab in tabs {
            rings.push(tab.interface.material_polygon);
            rings.extend(tab.interface.root_relief_cutouts);
        }
    }
    let mut arcs = Vec::new();
    for ring in rings {
        let mut start = ring.start;
        for segment in ring.segments {
            match segment {
                RingSegment::Line { end } => start = end,
                RingSegment::Arc { end, center, ccw } => {
                    if let Some((first, sweep, radius)) = arc_parameters(start, end, center, ccw) {
                        arcs.push([start, arc_point(center, first + sweep / 2.0, radius), end]);
                    }
                    start = end;
                }
            }
        }
    }
    arcs
}

pub(super) fn one_region(
    clipper: &mut OutlineClipper,
    shapes: &Shapes,
    path: &Path,
) -> Option<usize> {
    let mut regions = shapes.iter().enumerate().filter(|(_, shape)| {
        !clipper
            .overlay(*shape, path, OverlayRule::Intersect, FillRule::EvenOdd)
            .is_empty()
    });
    let (index, _) = regions.next()?;
    regions.next().is_none().then_some(index)
}

pub fn compose_pcb_features(
    doc: &ProjectDoc,
    board: &Board,
    base: &[Contour],
    fixed: bool,
) -> Result<super::PcbFeatures, String> {
    compose_pcb_features_with_tab_chord(doc, board, base, fixed, TAB_CHORD_ERROR_MM)
}

pub fn compose_exact_pcb_features(
    doc: &ProjectDoc,
    board: &Board,
    base: &[Contour],
    fixed: bool,
) -> Result<super::PcbFeatures, String> {
    compose_pcb_features_with_tab_chord(doc, board, base, fixed, SLOT_CHORD_ERROR_MM)
}

fn compose_pcb_features_with_tab_chord(
    doc: &ProjectDoc,
    board: &Board,
    base: &[Contour],
    fixed: bool,
    tab_chord_error_mm: f64,
) -> Result<super::PcbFeatures, String> {
    let tabs = placed_tabs(doc, board)?;
    let mut slots = slots(doc, board).peekable();
    if tabs.is_empty() && slots.peek().is_none() {
        return Ok(super::PcbFeatures::default());
    }
    let mut shapes: Shapes = Vec::new();
    // The base boolean emits each outer ring followed by its own holes.
    for contour in base {
        let path = polygon_path(&contour.points);
        if contour.hole {
            if let Some(shape) = shapes.last_mut() {
                shape.push(path);
            }
        } else {
            shapes.push(vec![path]);
        }
    }
    if !fixed && shapes.len() != crate::outline_versions::expected_regions(doc, &board.id) {
        return Err("PCB tabs and flex slots need one base perimeter per physical half".into());
    }
    let mut clipper = OutlineClipper::default();
    let mut prepared = Vec::with_capacity(tabs.len());
    // Resolve ownership against the base so one tab cannot serve as another's root.
    for PlacedTab {
        part_id,
        tab_id,
        interface,
    } in tabs
    {
        let path = fabrication_path(&interface.material_polygon, tab_chord_error_mm)
            .ok_or_else(|| format!("Gasket tab {tab_id} has an invalid material polygon"))?;
        let region_id = one_region(&mut clipper, &shapes, &path)
            .ok_or_else(|| format!("Gasket tab {tab_id} must overlap exactly one PCB body"))?;
        let tab = ResolvedMountingTab {
            part_id,
            tab_id,
            region_id,
            outward_normal: interface.outward_normal,
            contact_pads: interface.contact_pads,
            tab_outline: path.iter().map(|&[x, y]| Vec2 { x, y }).collect(),
            keepout_policy: interface.keepout_policy,
        };
        prepared.push((tab, path, interface.root_relief_cutouts));
    }
    // Fixed outlines imported from KiCad may already include the tab geometry;
    // BoardStudio fixed snapshots taken from the pre-tab base outline do not,
    // so compose tabs whenever any tab's contact pad is not yet enclosed.
    let needs_tab_union = !fixed
        || prepared.iter().any(|(tab, _, _)| {
            let shape = &shapes[tab.region_id];
            tab.contact_pads.iter().any(|pad| {
                let path = polygon_path(&pad.points);
                !simple(&path) || !clipper.difference(&path, shape).is_empty()
            })
        });
    if needs_tab_union {
        for (tab, path, _) in &prepared {
            let shape = &mut shapes[tab.region_id];
            *shape = apply_to_region(&mut clipper, shape, path, OverlayRule::Union)
                .ok_or_else(|| format!("Gasket tab {} must join PCB material", tab.tab_id))?;
        }
        for (tab, _, cutouts) in &prepared {
            let shape = &mut shapes[tab.region_id];
            for ring in cutouts {
                let path = fabrication_path(ring, tab_chord_error_mm)
                    .ok_or_else(|| format!("Gasket tab {} has invalid root relief", tab.tab_id))?;
                *shape = apply_to_region(&mut clipper, shape, &path, OverlayRule::Difference)
                    .ok_or_else(|| {
                        format!(
                            "Gasket tab {} root relief disconnects PCB material",
                            tab.tab_id
                        )
                    })?;
            }
        }
    }
    let changed = needs_tab_union || slots.peek().is_some();
    for slot in slots {
        let path = fabrication_path(&slot_ring(slot)?, SLOT_CHORD_ERROR_MM)
            .ok_or_else(|| format!("Flex slot {} collapses at PCB outline precision", slot.id))?;
        let contained = || {
            format!(
                "Flex slot {} must form a separate cutout entirely inside one PCB body",
                slot.id
            )
        };
        let region_id = one_region(&mut clipper, &shapes, &path).ok_or_else(contained)?;
        let shape = &mut shapes[region_id];
        if !clipper.difference(&path, shape).is_empty() {
            return Err(contained());
        }
        let cut = apply_to_region(&mut clipper, shape, &path, OverlayRule::Difference)
            .filter(|cut| cut.len() == shape.len() + 1);
        *shape = cut.ok_or_else(contained)?;
    }
    if changed {
        for path in shapes.iter_mut().flatten() {
            crate::geometry2d::snap_path(path);
        }
        validate_finished_shapes(&shapes).map_err(|message| {
            format!("PCB tabs or flex slots create invalid outline geometry: {message}")
        })?;
    }
    for (tab, _, _) in &prepared {
        let shape = &shapes[tab.region_id];
        if tab.contact_pads.iter().any(|pad| {
            let path = polygon_path(&pad.points);
            !simple(&path) || !clipper.difference(&path, shape).is_empty()
        }) {
            return Err(format!(
                "Gasket tab {} has a contact pad outside its PCB body",
                tab.tab_id
            ));
        }
    }
    Ok(super::PcbFeatures {
        contours: changed.then(|| shapes_ref_to_contours(&shapes)),
        tabs: prepared.into_iter().map(|(tab, _, _)| tab).collect(),
    })
}

pub(super) fn apply_to_region(
    clipper: &mut OutlineClipper,
    shape: &[Path],
    path: &Path,
    rule: OverlayRule,
) -> Option<Vec<Path>> {
    let mut result = clipper.overlay(shape, path, rule, FillRule::EvenOdd);
    (result.len() == 1).then(|| result.remove(0))
}
