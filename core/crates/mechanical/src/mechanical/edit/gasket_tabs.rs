//! PCB gasket-tab auto-placement, removal, and preview delta.
//!
//! Switching a board to a floating-PCB gasket mounts editable
//! `BoardStudio:GasketTab` parts at the canonical sites of untabbed rings;
//! switching away removes auto-placed tabs while hand-placed and promoted
//! tabs are never removed. Both run inside `apply_staged` on the staged
//! document, so the architecture change and its tab side effects commit as
//! one Undo step. [`gasket_tab_delta`] reports the same gains and losses
//! for the [`preview_edit`] callout.
use crate::mechanical::gasket::shared::{
    AUTO_PLACED_GASKET_TAB_PROP, canonical_tab_part_id, canonical_tab_sites_for_board,
    is_auto_placed_gasket_tab, is_gasket_tab_definition, outer_rings, placed_tab_regions,
    placed_tab_regions_filtered, region_id, same_board_mirror_rings,
};
use crate::mechanical::outline_prep::pcb_tab_obstacles;
use crate::model::*;
use boardstudio_model::mirrored_half::{MirrorDestination, MirrorOverride};
use std::collections::{BTreeMap, BTreeSet};

/// Per-region summary of auto-placed PCB gasket tabs gained or lost by one
/// preview: `authored_count` source tabs live on the region ring,
/// `mirrored_count` arrive via mirror projection from `mirrored_from`.
#[derive(Clone, Debug, PartialEq)]
pub struct GasketTabRegionSummary {
    pub region_id: String,
    pub label: String,
    pub authored_count: usize,
    pub mirrored_count: usize,
    pub mirrored_from: Option<String>,
}

/// Whether `board_id` is the destination of a second-board mirror pair: such
/// boards are never authored directly; their geometry arrives via projection.
fn is_second_board_destination(document: &ProjectDoc, board_id: &str) -> bool {
    document.mirrored_pairs.iter().any(|pair| {
        matches!(
            &pair.destination,
            MirrorDestination::SecondBoard(id) if id == board_id
        )
    })
}

/// Ring indices on `board_id` whose tab roots belong to legacy/hand tabs:
/// placed tabs without the auto-placed mark, filtered in place so the shared
/// region attribution stays the single authority without cloning the document.
fn hand_tab_regions(document: &ProjectDoc, board_id: &str, rings: &[Contour]) -> BTreeSet<usize> {
    placed_tab_regions_filtered(document, board_id, rings, |part| {
        !is_auto_placed_gasket_tab(part)
    })
}

/// Switching a board to a floating-PCB gasket mounts editable
/// `BoardStudio:GasketTab` parts (`SimpleRounded` defaults) at the shared
/// canonical sites of each untabbed source ring, and adds the catalogue
/// definition when absent. The parts are ordinary board members, so they stay
/// editable and removable afterwards; each carries the auto-placed mark, a
/// stable canonical id and an edge anchor (Decision 3).
///
/// Rings that already carry tab roots keep their authored placements
/// untouched; second-board destinations place nothing (their tabs arrive via
/// projection); boards without a usable outline place nothing (the compiler's
/// synthesis still resolves them).
///
/// Auto-placed tabs join the board and their owning source layout but stay
/// out of the `PartEnvelope`: they are edge features resolved by tab-outline
/// composition, and envelope membership would feed their own solid back into
/// the base edge their anchors follow.
pub(super) fn auto_place_gasket_tabs(
    document: &mut ProjectDoc,
    configuration: &MechanicalConfiguration,
    board_contours: &[BoardContours],
    board_id: &str,
    changed: &mut Vec<String>,
) -> Result<(), String> {
    if is_second_board_destination(document, board_id) {
        return Ok(());
    }
    let Some(board_index) = document
        .boards
        .iter()
        .position(|board| board.id == board_id)
    else {
        return Ok(());
    };
    let (contours, _) =
        crate::mechanical::inputs::case_contours(document, board_contours, board_id);
    let rings = outer_rings(&contours);
    if rings.is_empty() {
        return Ok(());
    }
    // Per-region guard: tabbed rings keep their placements. Legacy guard: a
    // source ring whose destination already carries legacy/hand tabs stays
    // empty, so projection cannot double-place onto the hand tabs.
    let mut skipped = placed_tab_regions(document, board_id, &rings);
    let hand = hand_tab_regions(document, board_id, &rings);
    for (source, destination, _) in same_board_mirror_rings(document, board_id, &rings) {
        if !skipped.contains(&source) && hand.contains(&destination) {
            skipped.insert(source);
        }
    }
    // The compiler-identical obstacle snapshot: canonical sites nudge around
    // switches, components and port openings exactly like synthesis.
    let obstacles = pcb_tab_obstacles(document, configuration, &contours);
    let sites: Vec<(usize, crate::mechanical::gasket::shared::TabSite)> =
        canonical_tab_sites_for_board(document, board_id, &rings, &|solid| obstacles.clears(solid))
            .into_iter()
            .filter(|(region, _)| !skipped.contains(region))
            .collect();
    if sites.is_empty() {
        return Ok(());
    }
    let definition_id = match document
        .definitions
        .iter()
        .find(|definition| is_gasket_tab_definition(definition))
    {
        Some(existing) => existing.id.clone(),
        None => {
            let entry = crate::generators::catalogue()
                .map_err(|message| format!("Cannot auto-place gasket tabs: {message}"))?
                .into_iter()
                .find(|entry| {
                    entry
                        .generator
                        .as_ref()
                        .is_some_and(|generator| generator.source == "boardstudio/gasket_tab")
                })
                .ok_or_else(|| {
                    "Cannot auto-place gasket tabs: the boardstudio/gasket_tab generator is unavailable."
                        .to_string()
                })?;
            let normalized = crate::generators::normalize_definition(entry)
                .map_err(|message| format!("Cannot auto-place gasket tabs: {message}"))?;
            let id = normalized.id.clone();
            document.definitions.push(normalized);
            changed.push(id.clone());
            id
        }
    };
    let projected = boardstudio_core_mirrored_half::project_document(document);
    let geometry = projected.geometry();
    let mut taken_ids: BTreeSet<String> =
        document.parts.iter().map(|part| part.id.clone()).collect();
    // Derived copies share their source reference, so the lowest free GT
    // number scans the projected document.
    let mut taken_gt: BTreeSet<u32> = geometry
        .parts
        .iter()
        .filter_map(|part| part.reference.strip_prefix("GT")?.parse::<u32>().ok())
        .collect();
    for (region_index, site) in sites {
        let region = region_id(document, board_id, &rings[region_index], region_index);
        let base = canonical_tab_part_id(&region, &site);
        let id = if !taken_ids.contains(&base) {
            base
        } else {
            let mut suffix = 2u32;
            loop {
                let candidate = format!("{base}-{suffix}");
                if !taken_ids.contains(&candidate) {
                    break candidate;
                }
                suffix += 1;
            }
        };
        taken_ids.insert(id.clone());
        let mut number = 1u32;
        while taken_gt.contains(&number) {
            number += 1;
        }
        taken_gt.insert(number);
        let reference = format!("GT{number}");
        // Footprint-local +Y (tab outward) must map to the site outward:
        // `part_to_world` sends (0, 1) to (-sin θ, cos θ).
        let rotation = (-site.outward.x)
            .atan2(site.outward.y)
            .to_degrees()
            .rem_euclid(360.);
        let board_pose = Pose2 {
            at: site.at,
            rotation,
        };
        // The owning source layout when the region names one on this board;
        // `outline-{i}` regions and layout-less boards stay board-only.
        let layout_id = document
            .layouts
            .iter()
            .find(|layout| layout.id == region && layout.board_id == board_id)
            .map(|layout| layout.id.clone());
        // Decision 3: each auto-placed tab anchors to its edge so outline,
        // gap and margin edits move it; a degenerate ring leaves it detached
        // (still auto-placed and removable).
        let anchor = crate::matrix::part_anchors::edge_anchor_on_rings(
            board_id,
            &region,
            &rings,
            site.at,
            Some(site.outward),
        )
        .map(|edge| PartAnchor {
            edge: Some(edge),
            ..Default::default()
        });
        document.boards[board_index].part_ids.push(id.clone());
        if let Some(layout_id) = &layout_id
            && let Some(layout) = document
                .layouts
                .iter_mut()
                .find(|layout| &layout.id == layout_id)
        {
            layout.part_ids.push(id.clone());
        }
        // Stable ids can re-place a previously omitted source: drop the stale
        // non-linking overrides (Local copies stay user-owned).
        for pair in &mut document.mirrored_pairs {
            pair.overrides.retain(|item| {
                item.source_id != id || matches!(item.state, MirrorOverride::Local(_))
            });
        }
        // Ticket 12: storage is half-frame on stored-gap pairs, so convert at
        // insertion. Rotations are frame-free.
        let stored = crate::matrix::layout::stored_part_pose(document, &id, board_pose);
        let mut properties = BTreeMap::new();
        properties.insert(
            AUTO_PLACED_GASKET_TAB_PROP.to_owned(),
            serde_json::Value::Bool(true),
        );
        document.parts.push(Part {
            id: id.clone(),
            definition_id: definition_id.clone(),
            reference,
            pose: stored,
            side: Side::Front,
            anchor,
            locked: None,
            keycap: None,
            outline: None,
            properties: Some(properties),
            generator_parameters: None,
        });
        changed.push(id);
    }
    Ok(())
}

/// Decision 1: removes every auto-placed gasket tab on `board_id` — document
/// parts, board and layout memberships, envelopes, constraints and non-`Local`
/// mirror overrides — and drops the gasket-tab definition when nothing
/// references it anymore. Hand-placed and promoted tabs are never removed;
/// `Local` mirror copies survive as user-owned tabs.
pub(super) fn remove_auto_placed_gasket_tabs(
    document: &mut ProjectDoc,
    board_id: &str,
    changed: &mut Vec<String>,
) {
    let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
        return;
    };
    let members: BTreeSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    let tab_definitions: BTreeSet<&str> = document
        .definitions
        .iter()
        .filter(|definition| is_gasket_tab_definition(definition))
        .map(|definition| definition.id.as_str())
        .collect();
    if tab_definitions.is_empty() {
        return;
    }
    let removed: Vec<(String, String)> = document
        .parts
        .iter()
        .filter(|part| {
            members.contains(part.id.as_str())
                && tab_definitions.contains(part.definition_id.as_str())
                && is_auto_placed_gasket_tab(part)
        })
        .map(|part| (part.id.clone(), part.definition_id.clone()))
        .collect();
    if removed.is_empty() {
        return;
    }
    let gone: BTreeSet<&str> = removed.iter().map(|(id, _)| id.as_str()).collect();
    document
        .parts
        .retain(|part| !gone.contains(part.id.as_str()));
    for board in &mut document.boards {
        board.part_ids.retain(|id| !gone.contains(id.as_str()));
    }
    for layout in &mut document.layouts {
        layout.part_ids.retain(|id| !gone.contains(id.as_str()));
    }
    for feature in &mut document.outline {
        if let OutlineFeature::PartEnvelope { part_ids, .. } = feature {
            part_ids.retain(|id| !gone.contains(id.as_str()));
        }
    }
    document.constraints.retain(|constraint| {
        !gone.contains(constraint.source()) && !gone.contains(constraint.target())
    });
    for pair in &mut document.mirrored_pairs {
        pair.overrides.retain(|item| {
            !gone.contains(item.source_id.as_str())
                || matches!(item.state, MirrorOverride::Local(_))
        });
    }
    let removed_definitions: BTreeSet<&str> = removed
        .iter()
        .map(|(_, definition_id)| definition_id.as_str())
        .collect();
    for definition_id in removed_definitions {
        let referenced = document
            .parts
            .iter()
            .any(|part| part.definition_id == definition_id)
            || document
                .mirrored_pairs
                .iter()
                .flat_map(|pair| &pair.overrides)
                .any(|item| {
                    matches!(&item.state, MirrorOverride::Local(part) if part.definition_id == definition_id)
                });
        if !referenced {
            document
                .definitions
                .retain(|definition| definition.id != definition_id);
            changed.push(definition_id.to_owned());
        }
    }
    let removed_ids: Vec<String> = removed.into_iter().map(|(id, _)| id).collect();
    changed.extend(
        boardstudio_core_kernel::outline_versions::prune_removed_sources(document, &removed_ids),
    );
    changed.extend(removed_ids);
}

fn is_preview_gasket_tab(doc: &ProjectDoc, part: &Part) -> bool {
    part.id.starts_with("gasket-tab/")
        || doc.definitions.iter().any(|definition| {
            definition.id == part.definition_id
                && crate::mechanical::gasket::shared::is_gasket_tab_definition(definition)
        })
}

/// Gasket-tab parts gained (`placed`) or lost by one preview, with per-region
/// summaries: canonical ids in document order, then their mirror-projected
/// copies in projected order, against the target board's rings. Tabs without
/// an edge anchor (degenerate-ring placements) stay in `part_ids` but out of
/// `regions`; second-board copies list in `part_ids` only.
pub(super) fn gasket_tab_delta(
    before_doc: &ProjectDoc,
    after_doc: &ProjectDoc,
    board_contours: &[BoardContours],
    board_id: &str,
    placed: bool,
) -> (Vec<String>, Vec<GasketTabRegionSummary>) {
    use crate::mechanical::gasket::shared::{
        is_auto_placed_gasket_tab, outer_rings, region_id, same_board_mirror_rings,
    };
    let (source_doc, counter_doc) = if placed {
        (after_doc, before_doc)
    } else {
        (before_doc, after_doc)
    };
    let counter_ids: std::collections::BTreeSet<&str> = counter_doc
        .parts
        .iter()
        .map(|part| part.id.as_str())
        .collect();
    let canonical: Vec<&Part> = source_doc
        .parts
        .iter()
        .filter(|part| {
            !counter_ids.contains(part.id.as_str())
                && is_preview_gasket_tab(source_doc, part)
                && is_auto_placed_gasket_tab(part)
        })
        .collect();
    if canonical.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let canonical_ids: std::collections::BTreeSet<&str> =
        canonical.iter().map(|part| part.id.as_str()).collect();
    let projected = boardstudio_core_mirrored_half::project_document(source_doc);
    let geometry = projected.geometry();
    let source_ids: std::collections::BTreeSet<&str> = source_doc
        .parts
        .iter()
        .map(|part| part.id.as_str())
        .collect();
    let mut part_ids: Vec<String> = canonical.iter().map(|part| part.id.clone()).collect();
    let mut derived: Vec<&Part> = Vec::new();
    for part in &geometry.parts {
        if source_ids.contains(part.id.as_str()) {
            continue;
        }
        let derives_from_delta =
            boardstudio_model::mirrored_half::derived_part(source_doc, &part.id)
                .is_some_and(|(_, source, _)| canonical_ids.contains(source));
        if derives_from_delta {
            part_ids.push(part.id.clone());
            derived.push(part);
        }
    }
    // Region roots from the edge anchors (board-space by construction); the
    // accepted contours serve both directions since tabs never move the base.
    let (contours, _) =
        crate::mechanical::inputs::case_contours(source_doc, board_contours, board_id);
    let rings = outer_rings(&contours);
    let root_of = |part: &Part| {
        part.anchor.as_ref()?.edge.as_ref().map(|edge| {
            let [x, y] = [edge.reference.x, edge.reference.y];
            let [ox, oy] = [edge.outward.x, edge.outward.y];
            Vec2 {
                x: x - ox,
                y: y - oy,
            }
        })
    };
    let ring_of = |root: Vec2| {
        rings
            .iter()
            .position(|ring| crate::mechanical::inside_outline(root, std::slice::from_ref(ring)))
    };
    let mut authored = vec![0usize; rings.len()];
    let mut mirrored = vec![0usize; rings.len()];
    for part in canonical.iter().chain(derived.iter()) {
        let is_derived = !canonical_ids.contains(part.id.as_str());
        if let Some(root) = root_of(part)
            && let Some(index) = ring_of(root)
        {
            if is_derived {
                mirrored[index] += 1;
            } else {
                authored[index] += 1;
            }
        }
    }
    // Region attribution runs on the projected document so destination
    // halves resolve their layout names even while canonically empty.
    let region_ids: Vec<String> = rings
        .iter()
        .enumerate()
        .map(|(index, ring)| region_id(geometry, board_id, ring, index))
        .collect();
    let mirror_sources: std::collections::BTreeMap<usize, usize> =
        same_board_mirror_rings(geometry, board_id, &rings)
            .into_iter()
            .map(|(source, destination, _)| (destination, source))
            .collect();
    let label_of = |region: &str| {
        geometry
            .layouts
            .iter()
            .find(|layout| layout.id == region && layout.board_id == board_id)
            .map(|layout| layout.name.clone())
            .unwrap_or_else(|| region.to_owned())
    };
    let mut regions = Vec::new();
    for (index, region_id) in region_ids.iter().enumerate() {
        if authored[index] == 0 && mirrored[index] == 0 {
            continue;
        }
        let mirrored_from = if mirrored[index] > 0 {
            mirror_sources
                .get(&index)
                .and_then(|source| region_ids.get(*source).cloned())
        } else {
            None
        };
        regions.push(GasketTabRegionSummary {
            region_id: region_id.clone(),
            label: label_of(region_id),
            authored_count: authored[index],
            mirrored_count: mirrored[index],
            mirrored_from,
        });
    }
    (part_ids, regions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::change::{MechanicalChange, MechanicalEdit, MechanicalTarget};
    use crate::test_support::{board, configuration, definition, part_at, rectangle};
    use boardstudio_model::mirrored_half::MirroredPair;

    fn untabbed_split() -> (ProjectDoc, Vec<BoardContours>) {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        doc.boards
            .push(board("board", vec!["a".into(), "b".into()], 1.6));
        doc.parts = vec![
            part_at("a", "switch", 30.0, 20.0),
            part_at("b", "switch", 100.0, 20.0),
        ];
        doc.definitions = vec![switch];
        doc.mechanical = Some(configuration("board"));
        let contours = vec![BoardContours {
            board_id: "board".into(),
            contours: vec![
                rectangle(0.0, 0.0, 60.0, 40.0),
                rectangle(70.0, 0.0, 130.0, 40.0),
            ],
        }];
        (doc, contours)
    }

    /// The flat split with real outline features, for outline resolution.
    fn featured_split() -> (ProjectDoc, Vec<BoardContours>) {
        let (mut doc, contours) = untabbed_split();
        doc.outline = vec![
            OutlineFeature::Polygon {
                anchor_part_id: None,
                id: "left".into(),
                points: rectangle(0.0, 0.0, 60.0, 40.0).points,
                operation: Operation::Add,
            },
            OutlineFeature::Polygon {
                anchor_part_id: None,
                id: "right".into(),
                points: rectangle(70.0, 0.0, 130.0, 40.0).points,
                operation: Operation::Add,
            },
        ];
        doc.boards[0].outline_ids = vec!["left".into(), "right".into()];
        (doc, contours)
    }

    /// A mirrored split: `left`/`right` same-board layouts with a `right`
    /// pair reflecting about x = 65, plus outline features.
    fn mirrored_split() -> (ProjectDoc, Vec<BoardContours>) {
        let (mut doc, contours) = featured_split();
        doc.layouts = vec![
            Layout {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                matrix_ids: vec![],
                part_ids: vec!["a".into()],
                mirror_link: None,
            },
            Layout {
                id: "right".into(),
                name: "Right".into(),
                board_id: "board".into(),
                matrix_ids: vec![],
                part_ids: vec![],
                mirror_link: None,
            },
        ];
        doc.mirrored_pairs.push(MirroredPair {
            id: "right".into(),
            source: MirrorDestination::SameBoardLayout("left".into()),
            destination: MirrorDestination::SameBoardLayout("right".into()),
            mapping: Pose2 {
                at: Vec2 { x: 130.0, y: 0.0 },
                rotation: 0.0,
            },
            overrides: vec![],
        });
        (doc, contours)
    }

    fn switch_board_to_carrier(
        doc: &mut ProjectDoc,
        contours: &[BoardContours],
        board_id: &str,
        carrier: GasketCarrier,
    ) -> Vec<String> {
        crate::mechanical::edit::apply(
            doc,
            contours,
            &MechanicalEdit {
                target: MechanicalTarget::Board {
                    board_id: board_id.into(),
                },
                change: MechanicalChange::SetArchitecture(EnclosureArchitecture::Gasket {
                    style: GasketStyle::PoronStrip,
                    carrier,
                    plate_mode: PlateMode::Plated,
                    compression: GasketCompressionSpec::poron_default(),
                    closure: CaseClosureSpec::default_screws(),
                    tuning: GasketTuningSpec::default(),
                    pad: GasketPadSpec::default(),
                    two_piece: None,
                }),
                mounting_hole: None,
            },
        )
        .unwrap()
    }

    fn switch_to_carrier(
        doc: &mut ProjectDoc,
        contours: &[BoardContours],
        carrier: GasketCarrier,
    ) -> Vec<String> {
        switch_board_to_carrier(doc, contours, "board", carrier)
    }

    fn tab_parts(doc: &ProjectDoc) -> Vec<&Part> {
        doc.parts
            .iter()
            .filter(|part| part.id.starts_with("gasket-tab/"))
            .collect()
    }

    /// All gasket-tab parts by definition, including hand-placed ids.
    fn all_tab_parts(doc: &ProjectDoc) -> Vec<&Part> {
        let ids: std::collections::BTreeSet<&str> = doc
            .definitions
            .iter()
            .filter(|definition| is_gasket_tab_definition(definition))
            .map(|definition| definition.id.as_str())
            .collect();
        doc.parts
            .iter()
            .filter(|part| ids.contains(part.definition_id.as_str()))
            .collect()
    }

    fn seed_tab_definition(doc: &mut ProjectDoc) {
        if doc.definitions.iter().any(is_gasket_tab_definition) {
            return;
        }
        let entry = crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|entry| {
                entry
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == "boardstudio/gasket_tab")
            })
            .unwrap();
        let normalized = crate::generators::normalize_definition(entry).unwrap();
        doc.definitions.push(normalized);
    }

    fn tab_definition_id(doc: &ProjectDoc) -> String {
        doc.definitions
            .iter()
            .find(|definition| is_gasket_tab_definition(definition))
            .expect("gasket-tab definition")
            .id
            .clone()
    }

    /// A hand-placed tab (no auto mark): drops `changed` bookkeeping since the
    /// caller stages it directly.
    fn place_hand_tab(doc: &mut ProjectDoc, id: &str, reference: &str, x: f64, y: f64) {
        let definition_id = tab_definition_id(doc);
        doc.parts.push(Part {
            id: id.into(),
            definition_id,
            reference: reference.into(),
            pose: Pose2 {
                at: Vec2 { x, y },
                rotation: 180.0,
            },
            side: Side::Front,
            anchor: None,
            locked: None,
            keycap: None,
            outline: None,
            properties: None,
            generator_parameters: None,
        });
        doc.boards[0].part_ids.push(id.into());
    }

    #[test]
    fn switching_to_floating_pcb_gasket_auto_places_stable_marked_tabs() {
        let (mut doc, contours) = untabbed_split();
        let changed = switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        // Four canonical tabs per physical half, all reported as changed.
        let tabs = tab_parts(&doc);
        assert_eq!(tabs.len(), 8);
        let mut ids: Vec<&str> = tabs.iter().map(|tab| tab.id.as_str()).collect();
        ids.sort();
        assert_eq!(
            ids,
            [
                "gasket-tab/outline-0/e0/f33",
                "gasket-tab/outline-0/e0/f67",
                "gasket-tab/outline-0/e1/f33",
                "gasket-tab/outline-0/e1/f67",
                "gasket-tab/outline-1/e0/f33",
                "gasket-tab/outline-1/e0/f67",
                "gasket-tab/outline-1/e1/f33",
                "gasket-tab/outline-1/e1/f67",
            ]
        );
        let mut references: Vec<&str> = tabs.iter().map(|tab| tab.reference.as_str()).collect();
        references.sort();
        assert_eq!(
            references,
            ["GT1", "GT2", "GT3", "GT4", "GT5", "GT6", "GT7", "GT8"]
        );
        for tab in &tabs {
            assert!(changed.contains(&tab.id), "changed reports {}", tab.id);
            assert!(doc.boards[0].part_ids.contains(&tab.id));
            assert!(is_auto_placed_gasket_tab(tab), "{} is marked auto", tab.id);
            let edge = tab
                .anchor
                .as_ref()
                .and_then(|anchor| anchor.edge.as_ref())
                .unwrap_or_else(|| panic!("{} carries an edge anchor", tab.id));
            assert_eq!(edge.board_id, "board");
            assert!(
                edge.region == "outline-0" || edge.region == "outline-1",
                "unexpected region {}",
                edge.region
            );
        }
        let left = tabs.iter().filter(|tab| tab.pose.at.x < 65.).count();
        assert_eq!((left, tabs.len() - left), (4, 4));
        // The catalogue definition arrives with the first placement.
        let definition = doc
            .definitions
            .iter()
            .find(|definition| is_gasket_tab_definition(definition))
            .unwrap();
        assert!(changed.contains(&definition.id));
        assert_eq!(
            definition
                .generator
                .as_ref()
                .map(|generator| generator.source.as_str()),
            Some("boardstudio/gasket_tab")
        );
        // Tabs sit on board edges pointing outward.
        for tab in &tabs {
            let on_edge = [0., 40.]
                .iter()
                .any(|edge| (tab.pose.at.y - edge).abs() < 1e-9)
                || [0., 60., 70., 130.].iter().any(|edge| {
                    (tab.pose.at.x - edge).abs() < 1e-9 && tab.pose.at.y > 0. && tab.pose.at.y < 40.
                });
            assert!(on_edge, "tab {} sits on an edge", tab.id);
        }
        // Auto-placed tabs stay out of the part envelope.
        for feature in &doc.outline {
            if let OutlineFeature::PartEnvelope { part_ids, .. } = feature {
                assert!(
                    part_ids.iter().all(|id| !id.starts_with("gasket-tab/")),
                    "auto tabs must not join the envelope"
                );
            }
        }
    }

    #[test]
    fn leaving_pcb_gasket_removes_auto_tabs_and_keeps_hand_and_promoted() {
        let (mut doc, contours) = untabbed_split();
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        let placed: Vec<String> = tab_parts(&doc).iter().map(|tab| tab.id.clone()).collect();
        // A hand tab on ring 0 and a promoted (auto mark cleared) tab on ring 1.
        place_hand_tab(&mut doc, "hand-tab", "GT9", 30.0, 1.0);
        let promoted = placed
            .iter()
            .find(|id| id.contains("outline-1"))
            .unwrap()
            .clone();
        doc.parts
            .iter_mut()
            .find(|part| part.id == promoted)
            .unwrap()
            .properties
            .as_mut()
            .unwrap()
            .remove(AUTO_PLACED_GASKET_TAB_PROP);
        let changed = switch_to_carrier(&mut doc, &contours, GasketCarrier::Plate);
        let remaining = all_tab_parts(&doc);
        assert_eq!(remaining.len(), 2);
        assert!(remaining.iter().any(|tab| tab.id == "hand-tab"));
        assert!(remaining.iter().any(|tab| tab.id == promoted));
        for id in &placed {
            if *id != promoted {
                assert!(changed.contains(id), "changed reports removed {id}");
                assert!(!doc.boards[0].part_ids.contains(id));
                assert!(!doc.parts.iter().any(|part| &part.id == id));
            }
        }
        // The definition stays while survivors reference it.
        assert!(
            doc.definitions.iter().any(is_gasket_tab_definition),
            "definition stays for hand/promoted survivors"
        );
        // Re-entering Pcb fills no ring: both carry surviving tab roots.
        let refilled = switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        assert_eq!(all_tab_parts(&doc).len(), 2);
        assert!(
            refilled.iter().all(|id| !id.starts_with("gasket-tab/")),
            "tabbed rings place nothing: {refilled:?}"
        );
    }

    #[test]
    fn full_removal_drops_the_definition_and_reentry_replaces_stable_ids() {
        let (mut doc, contours) = untabbed_split();
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        let mut placed: Vec<String> = tab_parts(&doc).iter().map(|tab| tab.id.clone()).collect();
        placed.sort();
        let changed = switch_to_carrier(&mut doc, &contours, GasketCarrier::Plate);
        assert!(tab_parts(&doc).is_empty());
        for id in &placed {
            assert!(changed.contains(id), "changed reports removed {id}");
        }
        assert!(
            !doc.definitions.iter().any(is_gasket_tab_definition),
            "unreferenced definition drops with its tabs"
        );
        let definition_count = doc.definitions.len();
        let replaced = switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        let mut again: Vec<String> = tab_parts(&doc).iter().map(|tab| tab.id.clone()).collect();
        again.sort();
        assert_eq!(again, placed, "re-entry re-places the same stable ids");
        assert_eq!(doc.definitions.len(), definition_count + 1);
        let definition_id = tab_definition_id(&doc);
        assert!(replaced.contains(&definition_id));
    }

    #[test]
    fn stable_id_collisions_take_numeric_suffixes() {
        let (mut doc, contours) = untabbed_split();
        seed_tab_definition(&mut doc);
        // A squatter holding one canonical id off-board: its ring stays
        // untabbed (no root inside), so placement still runs and suffixes.
        place_hand_tab(&mut doc, "gasket-tab/outline-0/e0/f33", "GT9", 200.0, 200.0);
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        let tabs = tab_parts(&doc);
        // The squatter plus eight fresh tabs, one suffixed.
        assert_eq!(tabs.len(), 9);
        assert!(
            tabs.iter()
                .any(|tab| tab.id == "gasket-tab/outline-0/e0/f33-2"),
            "collision takes -2: {:?}",
            tabs.iter().map(|tab| &tab.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn legacy_guard_skips_sources_whose_destination_has_hand_tabs() {
        // Destination ring carries a hand tab while the source ring is empty:
        // placement must not double-place onto the hand tabs via projection.
        let (mut doc, contours) = mirrored_split();
        seed_tab_definition(&mut doc);
        place_hand_tab(&mut doc, "hand-right", "GT9", 100.0, 1.0);
        if let Some(layout) = doc.layouts.iter_mut().find(|layout| layout.id == "right") {
            layout.part_ids.push("hand-right".into());
        }
        let changed = switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        assert!(
            tab_parts(&doc).is_empty(),
            "legacy destination skips mirrored placement"
        );
        assert_eq!(all_tab_parts(&doc).len(), 1);
        assert!(
            changed.iter().all(|id| !id.starts_with("gasket-tab/")),
            "{changed:?}"
        );
    }

    #[test]
    fn mirrored_split_places_source_only_and_projects_clean_copies() {
        let (mut doc, contours) = mirrored_split();
        let changed = switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        // Canonical: four tabs on the left ring, homed on the left layout.
        let tabs = tab_parts(&doc);
        assert_eq!(tabs.len(), 4);
        for tab in &tabs {
            assert!(changed.contains(&tab.id));
            assert!(tab.pose.at.x < 65.0, "{} sits left", tab.id);
            assert!(tab.id.starts_with("gasket-tab/left/"), "{}", tab.id);
            let edge = tab
                .anchor
                .as_ref()
                .and_then(|anchor| anchor.edge.as_ref())
                .unwrap();
            assert_eq!(edge.region, "left");
        }
        let left = doc
            .layouts
            .iter()
            .find(|layout| layout.id == "left")
            .unwrap();
        assert_eq!(
            left.part_ids
                .iter()
                .filter(|id| id.starts_with("gasket-tab/"))
                .count(),
            4
        );
        let right = doc
            .layouts
            .iter()
            .find(|layout| layout.id == "right")
            .unwrap();
        assert!(
            right.part_ids.is_empty(),
            "canonical destination stays empty"
        );
        // Projected: eight tabs, the copies mirrored onto the right ring.
        let projected = boardstudio_core_mirrored_half::project_document(&doc);
        let geometry = projected.geometry();
        let projected_tabs: Vec<&Part> = geometry
            .parts
            .iter()
            .filter(|part| {
                part.id.starts_with("gasket-tab/") || part.id.contains("/part/gasket-tab/")
            })
            .collect();
        assert_eq!(projected_tabs.len(), 8);
        let mirrored = projected_tabs
            .iter()
            .filter(|tab| tab.pose.at.x > 65.0)
            .count();
        assert_eq!(mirrored, 4);
        for tab in projected_tabs
            .iter()
            .filter(|tab| tab.id.contains("/part/"))
        {
            let edge = tab
                .anchor
                .as_ref()
                .and_then(|anchor| anchor.edge.as_ref())
                .unwrap();
            assert_eq!(
                edge.region, "right",
                "derived copy evaluates on the mirrored ring"
            );
        }
        // Clean outline: every tab overlaps exactly one PCB body.
        let resolved = crate::geometry::resolve_board_outline_direct(geometry, "board").unwrap();
        assert_eq!(resolved.resolved_mounting_tabs.len(), 8);
        // The compiler resolves the projected tabs with no tab diagnostics
        // (the tiny fixture keeps its unrelated split-clearance error).
        let assembly = crate::mechanical::resolve(geometry, &resolved.board_contours);
        assert!(
            assembly.diagnostics.iter().all(|finding| {
                finding.severity != Severity::Error
                    || (!finding.message.contains("tab") && !finding.message.contains("Tab"))
            }),
            "{:?}",
            assembly.diagnostics
        );
    }

    #[test]
    fn second_board_destination_places_nothing_and_source_places_source_only() {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        doc.boards.push(board("source", vec!["a".into()], 1.6));
        doc.boards.push(board("destination", vec![], 1.6));
        doc.parts = vec![part_at("a", "switch", 30.0, 20.0)];
        doc.definitions = vec![switch];
        doc.mechanical = Some(configuration("source"));
        doc.mirrored_pairs.push(MirroredPair {
            id: "half".into(),
            source: MirrorDestination::SecondBoard("source".into()),
            destination: MirrorDestination::SecondBoard("destination".into()),
            mapping: Pose2 {
                at: Vec2 { x: 130.0, y: 0.0 },
                rotation: 0.0,
            },
            overrides: vec![],
        });
        let contours = vec![
            BoardContours {
                board_id: "source".into(),
                contours: vec![rectangle(0.0, 0.0, 60.0, 40.0)],
            },
            BoardContours {
                board_id: "destination".into(),
                contours: vec![rectangle(70.0, 0.0, 130.0, 40.0)],
            },
        ];
        // The destination architecture still switches, but places no tabs.
        doc.mechanical = Some(configuration("destination"));
        switch_board_to_carrier(&mut doc, &contours, "destination", GasketCarrier::Pcb);
        assert!(tab_parts(&doc).is_empty());
        let stored = doc.mechanical.as_ref().unwrap();
        assert!(matches!(
            stored.architecture,
            EnclosureArchitecture::Gasket {
                carrier: GasketCarrier::Pcb,
                ..
            }
        ));
        // The source board places source-only tabs.
        doc.mechanical = Some(configuration("source"));
        switch_board_to_carrier(&mut doc, &contours, "source", GasketCarrier::Pcb);
        let tabs = tab_parts(&doc);
        assert_eq!(tabs.len(), 4);
        let destination = doc
            .boards
            .iter()
            .find(|board| board.id == "destination")
            .unwrap();
        assert!(destination.part_ids.is_empty());
    }

    #[test]
    fn preview_reports_per_half_regions_for_mirrored_placement_and_removal() {
        use crate::mechanical::edit::{
            GasketTabRegionSummary, MechanicalDependentChange, preview_edit,
        };
        let (mut doc, contours) = mirrored_split();
        doc.revision = 11;
        let target = MechanicalTarget::Board {
            board_id: "board".into(),
        };
        let preview = preview_edit(
            &doc,
            &contours,
            11,
            &MechanicalEdit {
                target: target.clone(),
                change: MechanicalChange::SetArchitecture(
                    EnclosureArchitecture::floating_pcb_gasket_default(),
                ),
                mounting_hole: None,
            },
        )
        .unwrap();
        let (placed_ids, placed_regions) = preview
            .dependent_changes
            .iter()
            .find_map(|change| match change {
                MechanicalDependentChange::AutoPlacedGasketTabs { part_ids, regions } => {
                    Some((part_ids, regions))
                }
                _ => None,
            })
            .expect("placed tabs in preview");
        assert_eq!(placed_ids.len(), 8);
        assert_eq!(
            placed_regions,
            &vec![
                GasketTabRegionSummary {
                    region_id: "left".into(),
                    label: "Left".into(),
                    authored_count: 4,
                    mirrored_count: 0,
                    mirrored_from: None,
                },
                GasketTabRegionSummary {
                    region_id: "right".into(),
                    label: "Right".into(),
                    authored_count: 0,
                    mirrored_count: 4,
                    mirrored_from: Some("left".into()),
                },
            ]
        );
        // Apply, then preview the removal: same shape, removed.
        crate::mechanical::edit::apply(
            &mut doc,
            &contours,
            &MechanicalEdit {
                target: target.clone(),
                change: MechanicalChange::SetArchitecture(
                    EnclosureArchitecture::floating_pcb_gasket_default(),
                ),
                mounting_hole: None,
            },
        )
        .unwrap();
        let removal = preview_edit(
            &doc,
            &contours,
            11,
            &MechanicalEdit {
                target,
                change: MechanicalChange::SetArchitecture(
                    EnclosureArchitecture::plate_tab_gasket_default(),
                ),
                mounting_hole: None,
            },
        )
        .unwrap();
        let (removed_ids, removed_regions) = removal
            .dependent_changes
            .iter()
            .find_map(|change| match change {
                MechanicalDependentChange::RemovedAutoGasketTabs { part_ids, regions } => {
                    Some((part_ids, regions))
                }
                _ => None,
            })
            .expect("removed tabs in preview");
        assert_eq!(removed_ids.len(), 8);
        assert_eq!(removed_regions, placed_regions);
    }

    #[test]
    fn missing_edge_keeps_last_valid_pose_and_reports_the_tab() {
        let (mut doc, contours) = mirrored_split();
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Pcb);
        let tabs = tab_parts(&doc);
        assert_eq!(tabs.len(), 4);
        // Collapse the left ring's top edge: the top tabs' edges disappear.
        let OutlineFeature::Polygon { points, .. } = doc
            .outline
            .iter_mut()
            .find(|feature| feature.id() == "left")
            .unwrap()
        else {
            panic!("expected the left polygon");
        };
        *points = vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 60.0, y: 0.0 },
            Vec2 { x: 60.0, y: 20.0 },
            Vec2 { x: 0.0, y: 20.0 },
        ];
        let top: Vec<&Part> = doc
            .parts
            .iter()
            .filter(|part| part.id.starts_with("gasket-tab/left/e0/") && part.pose.at.y > 30.0)
            .collect();
        assert_eq!(top.len(), 2);
        for tab in top {
            let evaluated = crate::matrix::layout::evaluated_part_pose(&doc, tab);
            assert_eq!(
                evaluated.at, tab.pose.at,
                "{} keeps its last valid pose",
                tab.id
            );
        }
        let err = crate::geometry::resolve_board_outline_direct(&doc, "board")
            .err()
            .expect("the rootless tab fails outline resolution");
        assert!(
            err.contains("must overlap exactly one PCB body"),
            "unexpected diagnostic: {err}"
        );
    }

    #[test]
    fn other_architectures_do_not_auto_place_tabs() {
        let (mut doc, contours) = untabbed_split();
        switch_to_carrier(&mut doc, &contours, GasketCarrier::Plate);
        assert!(tab_parts(&doc).is_empty());
        assert!(
            !doc.definitions.iter().any(is_gasket_tab_definition),
            "no definition without a floating-PCB switch"
        );
    }
}
