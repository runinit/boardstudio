//! Outline preparation: placement geometry, automatic battery, gasket board outline.
use super::*;

/// Content-fingerprinted cache for [`gasket_board_outline`].
///
/// Keyed by `(fingerprint, exact_key)` over every outline-relevant input:
/// `board.id`, the config's `board_id`/`architecture`, the physical instance
/// selection (`physical_instance_id`, `hardware`), `doc.outline`,
/// `doc.board_outlines`, `board.outline_ids`, `board.part_ids`,
/// `doc.layouts`, `doc.mirrored_pairs`, `doc.flex_slots[board_id]`, each board
/// part's `id`/`definition_id`/`reference`/`pose`/`side`/`keycap`/`outline`/
/// `generator_parameters`/`visualOnly`, and the referenced definitions.
/// `doc.mechanical`, `doc.revision`, `doc.keycaps`, and `doc.keymap` are
/// explicitly excluded so Case-only edits stay cache-warm.
///
/// Exact-key equality (full key bytes, not just the hash) guarantees no stale
/// hits: two entries collide only when every outline-relevant field matches.
type OutlineCacheValue = Result<Option<OutlineCacheEntry>, String>;

/// Cloneable snapshot of [`crate::geometry::ResolvedBoardOutline`] (which
/// cannot derive `Clone` from this crate) for cache storage.
#[derive(Clone)]
struct OutlineCacheEntry {
    base_board_contours: Vec<Contour>,
    board_contours: Vec<Contour>,
    resolved_mounting_tabs: Vec<ResolvedMountingTab>,
}

fn outline_fingerprint(key: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn outline_cache_key(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
) -> String {
    fn field(key: &mut String, value: &str) {
        key.push_str(&value.len().to_string());
        key.push(':');
        key.push_str(value);
    }
    let mut key = String::new();
    field(&mut key, &board.id);
    field(&mut key, &config.board_id);
    field(&mut key, &format!("{:?}", config.architecture));
    field(&mut key, &format!("{:?}", document.physical_instance_id));
    field(&mut key, &format!("{:?}", document.hardware));
    field(&mut key, &format!("{:?}", document.outline));
    field(&mut key, &format!("{:?}", document.board_outlines));
    field(&mut key, &format!("{:?}", board.outline_ids));
    field(&mut key, &format!("{:?}", board.part_ids));
    field(&mut key, &format!("{:?}", document.layouts));
    field(&mut key, &format!("{:?}", document.mirrored_pairs));
    field(
        &mut key,
        &format!("{:?}", document.flex_slots.get(&board.id)),
    );
    let members: std::collections::BTreeSet<&str> =
        board.part_ids.iter().map(String::as_str).collect();
    for part in document
        .parts
        .iter()
        .filter(|part| members.contains(part.id.as_str()))
    {
        field(
            &mut key,
            &format!(
                "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}",
                part.id,
                part.definition_id,
                part.reference,
                part.pose,
                part.side,
                part.keycap,
                part.outline,
                part.generator_parameters,
                part.is_visual_only(),
            ),
        );
    }
    for definition in document.definitions.iter().filter(|definition| {
        document
            .parts
            .iter()
            .any(|part| members.contains(part.id.as_str()) && part.definition_id == definition.id)
    }) {
        field(&mut key, &format!("{definition:?}"));
    }
    key
}

fn outline_cache_lookup(fingerprint: u64, key: &str) -> Option<OutlineCacheValue> {
    thread_local! {
        static ENTRIES: std::cell::RefCell<std::collections::VecDeque<(u64, String, OutlineCacheValue)>> =
            const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    }
    ENTRIES.with(|entries| {
        let mut entries = entries.borrow_mut();
        let position = entries
            .iter()
            .position(|(cached_fingerprint, cached_key, _)| {
                *cached_fingerprint == fingerprint && cached_key == key
            })?;
        let entry = entries.remove(position)?;
        let value = entry.2.clone();
        entries.push_back(entry);
        Some(value)
    })
}

fn outline_cache_store(fingerprint: u64, key: String, value: &OutlineCacheValue) {
    thread_local! {
        static ENTRIES: std::cell::RefCell<std::collections::VecDeque<(u64, String, OutlineCacheValue)>> =
            const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    }
    ENTRIES.with(|entries| {
        let mut entries = entries.borrow_mut();
        if entries.len() >= 4 {
            entries.pop_front();
        }
        entries.push_back((fingerprint, key, value.clone()));
    })
}

pub(super) struct PlacementGeometry {
    pub(super) keepouts: KeepoutMap,
    pub(super) part_geometry: PartGeometry,
    pub(super) part_volume_count: usize,
    pub(super) modules: ModuleResolution,
    pub(super) auto_openings: Vec<ports::AutoPort>,
    pub(super) floor_z: f64,
}

/// Read-time settings use the same fixed interfaces as construction. This stops
/// after ports and battery placement, before resolving any pair-linked gaskets.
pub(super) fn preview_automatic_battery(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
) -> Option<MechanicalBattery> {
    if contours.is_empty() {
        return None;
    }
    let stage = resolve_profiles(document, config);
    let (config, incompatible_switches) = stage.as_ref().map_or((config, Vec::new()), |stage| {
        (&stage.config, stage.incompatible_switches.clone())
    });
    let mut resolver = MechanicalResolver {
        document,
        config,
        result: empty_assembly(document.revision, contours),
    };
    let frame = resolver.resolve_frame_contours(contours);
    let board = resolver.validate_base_inputs(contours, incompatible_switches)?;
    let geometry = resolver.prepare_placement(board, contours, &frame);
    placement::battery(config, contours, &geometry.keepouts)
}

pub(super) fn gasket_board_outline(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
) -> Result<Option<crate::geometry::ResolvedBoardOutline>, String> {
    let key = outline_cache_key(document, config, board);
    let fingerprint = outline_fingerprint(&key);
    if let Some(cached) = outline_cache_lookup(fingerprint, &key) {
        return cached.map(|entry| {
            entry.map(|entry| crate::geometry::ResolvedBoardOutline {
                base_board_contours: entry.base_board_contours,
                board_contours: entry.board_contours,
                resolved_mounting_tabs: entry.resolved_mounting_tabs,
            })
        });
    }
    let computed = compute_gasket_board_outline(document, config, board);
    outline_cache_store(
        fingerprint,
        key,
        &computed
            .as_ref()
            .map(|outline| {
                outline.as_ref().map(|outline| OutlineCacheEntry {
                    base_board_contours: outline.base_board_contours.clone(),
                    board_contours: outline.board_contours.clone(),
                    resolved_mounting_tabs: outline.resolved_mounting_tabs.clone(),
                })
            })
            .map_err(Clone::clone),
    );
    computed
}

fn compute_gasket_board_outline(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
) -> Result<Option<crate::geometry::ResolvedBoardOutline>, String> {
    let tabbed = document.definitions.iter().any(|definition| {
        (!definition.mounting_tabs.is_empty()
            || definition
                .generator
                .as_ref()
                .is_some_and(|g| g.source == "boardstudio/gasket_tab"))
            && document.parts.iter().any(|part| {
                part.definition_id == definition.id
                    && board.part_ids.contains(&part.id)
                    && !part.is_visual_only()
            })
    });
    let pcb_features = tabbed
        || document
            .flex_slots
            .get(&board.id)
            .is_some_and(|slots| !slots.is_empty());
    let pcb_carrier = matches!(
        config.architecture,
        Some(EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Pcb,
            ..
        })
    );
    if !pcb_features && !pcb_carrier {
        return Ok(None);
    }

    let flipped = document.physical_instance_id.as_ref().is_some_and(|id| {
        document
            .hardware
            .iter()
            .flat_map(|hardware| &hardware.instances)
            .any(|instance| &instance.id == id && instance.flipped)
    });
    // The outline sources remain canonical in effective documents while the
    // physical half's parts have already been reflected.
    let canonical;
    let source = if flipped {
        canonical = {
            let mut copy = document.clone();
            inputs::mirror_document_parts(&mut copy, document, &board.id);
            copy
        };
        &canonical
    } else {
        document
    };
    // Resolve this board's outline directly: the old `outlines()` pass
    // composed (and discarded) every board's geometry before this lookup.
    let mut outline = match crate::geometry::resolve_board_outline_direct(source, &board.id) {
        Ok(outline) if !outline.board_contours.is_empty() => outline,
        Ok(_) | Err(_) if !pcb_features => return Ok(None),
        Ok(_) => return Err("PCB tabs and flex slots need a resolved base board outline.".into()),
        Err(message) => return Err(message),
    };
    let authored_tabs =
        boardstudio_core_kernel::outline_versions::active_version(source, &board.id)
            .is_some_and(|version| version.ownership.is_fixed())
            && outline.resolved_mounting_tabs.iter().any(|tab| {
                tab.contact_pads.iter().any(|pad| {
                    crate::geometry2d::polygon_within_contours(
                        &pad.points,
                        &outline.base_board_contours,
                    )
                })
            });
    if flipped {
        outline.board_contours = inputs::mirror_contours(outline.board_contours);
        outline.base_board_contours = inputs::mirror_contours(outline.base_board_contours);
    }
    if authored_tabs || (pcb_features && outline.base_board_contours == outline.board_contours) {
        // Fixed fabrication geometry can already contain the ears and slots.
        // Use a part envelope that excludes PCB tab providers in that case.
        outline.base_board_contours = inputs::fallback_case_contours(document, &board.id);
        if outline.base_board_contours.is_empty()
            && !matches!(
                config.architecture,
                Some(EnclosureArchitecture::Gasket {
                    plate_mode: PlateMode::Plateless,
                    ..
                })
            )
        {
            return Err("The switch plate needs a base board outline or part envelope independent of PCB tabs and flex slots.".into());
        }
    }
    Ok(Some(outline))
}
