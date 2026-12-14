//! Socket contact-group editing for the Parts fit-profile editor.
//!
//! The effective [`SocketLayout`] follows Core precedence: authored
//! `mechanical_profile.socket_layout`, declared generator groups, then
//! through-hole auto-grouping for imported/custom footprints. These pure
//! helpers attribute the source, materialize the effective layout into an
//! editable draft, and edit groups (construction, requirement, population,
//! pad membership) ahead of the existing whole-definition profile save.

use boardstudio_model::model::{
    Pad, PartDefinition, SocketConstruction, SocketContactGroup, SocketLayout, SocketRequirement,
};

/// Where the effective socket layout comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayoutSource {
    /// Authored on the definition's mechanical profile.
    Authored,
    /// Declared by the footprint generator with catalogue defaults.
    Generator,
    /// Auto-grouped from suitable through-hole pads.
    Automatic,
    /// No mounting contacts.
    None,
}

/// Effective layout plus its source. Generator groups use catalogue-default
/// parameters (part-level overrides apply at resolve time in Core).
pub(crate) fn effective_layout(
    definition: &PartDefinition,
) -> (Option<SocketLayout>, LayoutSource) {
    if let Some(layout) = definition
        .mechanical_profile
        .as_ref()
        .and_then(|profile| profile.socket_layout.clone())
    {
        return (Some(layout), LayoutSource::Authored);
    }
    if let Some(generator) = definition.generator.as_ref()
        && let Some(layout) = boardstudio_footprints::registry::socket_layout(
            &generator.source,
            &generator.parameters,
        )
    {
        return (Some(layout), LayoutSource::Generator);
    }
    if definition.kind == boardstudio_model::model::PartKind::Controller
        && let Some(layout) = definition.auto_socket_layout()
    {
        return (Some(layout), LayoutSource::Automatic);
    }
    (None, LayoutSource::None)
}

/// Clones the effective layout for draft editing: authored layouts edit in
/// place, generator/automatic ones materialize so edits never mutate the
/// inferred source. `None` when no layout exists to customize.
pub(crate) fn materialize_layout(definition: &PartDefinition) -> Option<SocketLayout> {
    effective_layout(definition).0
}

/// Total populated positions across groups.
pub(crate) fn populated_pins(layout: &SocketLayout) -> usize {
    layout
        .groups
        .iter()
        .map(|group| group.populated_count as usize)
        .sum()
}

fn group_mut<'a>(
    layout: &'a mut SocketLayout,
    group_id: &str,
) -> Option<&'a mut SocketContactGroup> {
    layout
        .groups
        .iter_mut()
        .find(|group| group.id.as_str() == group_id)
}

pub(crate) fn set_group_construction(
    layout: &SocketLayout,
    group_id: &str,
    construction: SocketConstruction,
) -> SocketLayout {
    let mut next = layout.clone();
    if let Some(group) = group_mut(&mut next, group_id) {
        group.construction = construction;
    }
    next
}

pub(crate) fn set_group_requirement(
    layout: &SocketLayout,
    group_id: &str,
    requirement: SocketRequirement,
) -> SocketLayout {
    let mut next = layout.clone();
    if let Some(group) = group_mut(&mut next, group_id) {
        group.requirement = requirement;
    }
    next
}

/// Sets the populated prefix length, clamped to the position count. Zero is
/// only valid on optional groups; save-time validation rejects the rest.
pub(crate) fn set_group_populated(
    layout: &SocketLayout,
    group_id: &str,
    populated_count: u32,
) -> SocketLayout {
    let mut next = layout.clone();
    if let Some(group) = group_mut(&mut next, group_id) {
        #[allow(clippy::cast_possible_truncation)]
        let max = group.positions.len() as u32;
        group.populated_count = populated_count.min(max);
    }
    next
}

pub(crate) fn remove_group(layout: &SocketLayout, group_id: &str) -> SocketLayout {
    let mut next = layout.clone();
    next.groups.retain(|group| group.id != group_id);
    next
}

/// Through-hole pads with MCU-class drill/copper that no group claims yet.
/// Mirrors the auto-grouping candidate filter so the picker only offers pads
/// the resolver would accept.
pub(crate) fn ungrouped_pads<'a>(
    definition: &'a PartDefinition,
    layout: &SocketLayout,
) -> Vec<&'a Pad> {
    definition
        .pads
        .iter()
        .filter(|pad| {
            pad.drill
                .is_some_and(|drill| drill.is_finite() && drill >= 0.8)
                && pad.plated != Some(false)
                && pad.at.x.is_finite()
                && pad.at.y.is_finite()
                && !layout
                    .groups
                    .iter()
                    .flat_map(|group| group.pad_ids.iter())
                    .any(|id| id == &pad.id)
        })
        .collect()
}

/// Appends a pad's id and footprint position to a group. `None` when the
/// group is missing or already claims the pad.
pub(crate) fn add_pad_to_group(
    layout: &SocketLayout,
    group_id: &str,
    pad: &Pad,
) -> Option<SocketLayout> {
    let mut next = layout.clone();
    let group = group_mut(&mut next, group_id)?;
    if group.pad_ids.iter().any(|id| id == &pad.id) {
        return None;
    }
    // Coordinate-only groups (no pad ids) cannot take pad members: positions
    // and pad ids must stay parallel.
    if group.pad_ids.is_empty() && !group.positions.is_empty() {
        return None;
    }
    group.pad_ids.push(pad.id.clone());
    group.positions.push(pad.at);
    Some(next)
}

/// Removes a pad (and its parallel position) from a group. `None` when the
/// group is missing or does not claim the pad.
pub(crate) fn remove_pad_from_group(
    layout: &SocketLayout,
    group_id: &str,
    pad_id: &str,
) -> Option<SocketLayout> {
    let mut next = layout.clone();
    let group = group_mut(&mut next, group_id)?;
    let index = group.pad_ids.iter().position(|id| id == pad_id)?;
    group.pad_ids.remove(index);
    if index < group.positions.len() {
        group.positions.remove(index);
    }
    #[allow(clippy::cast_possible_truncation)]
    let max = group.positions.len() as u32;
    group.populated_count = group.populated_count.min(max);
    Some(next)
}

/// Starts a new required strip group from one ungrouped pad. `None` when the
/// id is taken or the pad is already grouped.
pub(crate) fn add_group_for_pad(
    layout: &SocketLayout,
    group_id: &str,
    pad: &Pad,
) -> Option<SocketLayout> {
    if group_id.trim().is_empty()
        || layout.groups.iter().any(|group| group.id == group_id)
        || layout
            .groups
            .iter()
            .flat_map(|group| group.pad_ids.iter())
            .any(|id| id == &pad.id)
    {
        return None;
    }
    let mut next = layout.clone();
    next.groups.push(SocketContactGroup {
        id: group_id.to_owned(),
        pad_ids: vec![pad.id.clone()],
        positions: vec![pad.at],
        pitch_mm: 2.54,
        orientation_deg: 90.0,
        spacing_mm: None,
        populated_count: 1,
        construction: SocketConstruction::Strip,
        requirement: SocketRequirement::Required,
    });
    Some(next)
}

/// Next free `group-N` id for a fresh group.
pub(crate) fn next_group_id(layout: &SocketLayout) -> String {
    let mut index = layout.groups.len() + 1;
    loop {
        let id = format!("group-{index}");
        if layout.groups.iter().all(|group| group.id != id) {
            return id;
        }
        index += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::{PadShape, Vec2};
    use serde_json::json;

    fn pad(id: &str, x: f64, y: f64, drill: Option<f64>) -> Pad {
        Pad {
            id: id.into(),
            number: id.into(),
            at: Vec2 { x, y },
            size: Vec2 { x: 1.6, y: 1.6 },
            shape: PadShape::Oval,
            drill,
            plated: None,
            side: None,
            rotation: None,
            net_id: None,
        }
    }

    fn imported_controller() -> PartDefinition {
        let mut definition: PartDefinition = serde_json::from_value(json!({
            "id": "usb-cyan", "name": "USB Cyan", "kind": "controller",
            "courtyard": [], "pads": [],
        }))
        .unwrap();
        definition.pads = vec![
            pad("1", -7.62, 0.0, Some(1.0)),
            pad("2", -7.62, 2.54, Some(1.0)),
            pad("3", 7.62, 0.0, Some(1.0)),
            pad("4", 7.62, 2.54, Some(1.0)),
            pad("via", 0.0, 0.0, Some(0.4)),
        ];
        definition
    }

    #[test]
    fn effective_layout_prefers_authored_then_generator_then_automatic() {
        // Imported controller: automatic rows, jumper via excluded.
        let imported = imported_controller();
        let (layout, source) = effective_layout(&imported);
        assert_eq!(source, LayoutSource::Automatic);
        let layout = layout.expect("automatic rows");
        assert_eq!(layout.groups.len(), 2);
        assert_eq!(populated_pins(&layout), 4);
        // Non-controllers never auto-group.
        let mut passive = imported.clone();
        passive.kind = boardstudio_model::model::PartKind::Passive;
        assert_eq!(effective_layout(&passive).1, LayoutSource::None);
        // Authored layouts win over every inference.
        let mut authored = imported.clone();
        authored.mechanical_profile = Some(boardstudio_model::model::MechanicalPartProfile {
            socket_layout: Some(SocketLayout {
                groups: vec![SocketContactGroup {
                    id: "custom".into(),
                    pad_ids: vec!["1".into()],
                    positions: vec![Vec2 { x: 0.0, y: 0.0 }],
                    pitch_mm: 2.54,
                    orientation_deg: 0.0,
                    spacing_mm: None,
                    populated_count: 1,
                    construction: SocketConstruction::Individual,
                    requirement: SocketRequirement::Required,
                }],
            }),
            ..authored_profile(&authored)
        });
        let (layout, source) = effective_layout(&authored);
        assert_eq!(source, LayoutSource::Authored);
        assert_eq!(layout.expect("authored").groups[0].id, "custom");
    }

    fn authored_profile(
        definition: &PartDefinition,
    ) -> boardstudio_model::model::MechanicalPartProfile {
        crate::parts_mechanical_profile::initial_profile(definition, None)
    }

    #[test]
    fn group_edits_keep_pad_and_position_parallelism() {
        let definition = imported_controller();
        let mut layout = materialize_layout(&definition).expect("materialized rows");
        let row = &layout.groups[0];
        assert_eq!(row.pad_ids.len(), row.positions.len());
        // Requirement, construction and population edit in place; population
        // clamps to the position count.
        layout = set_group_requirement(&layout, "row-1", SocketRequirement::Optional);
        layout = set_group_construction(&layout, "row-1", SocketConstruction::Individual);
        layout = set_group_populated(&layout, "row-1", 9);
        let row = &layout.groups[0];
        assert_eq!(row.requirement, SocketRequirement::Optional);
        assert_eq!(row.construction, SocketConstruction::Individual);
        assert_eq!(row.populated_count, 2);
        layout.validate().expect("edits stay valid");
        // Removing a pad drops its parallel position and clamps population.
        layout = remove_pad_from_group(&layout, "row-1", "1").expect("pad removed");
        let row = &layout.groups[0];
        assert_eq!(row.pad_ids, vec!["2".to_owned()]);
        assert_eq!(row.positions.len(), 1);
        assert_eq!(row.populated_count, 1);
        assert_eq!(remove_pad_from_group(&layout, "row-1", "missing"), None);
        // The freed pad rejoins the ungrouped picker (the 0.4 mm via never does).
        let free: Vec<_> = ungrouped_pads(&definition, &layout)
            .iter()
            .map(|pad| pad.id.as_str())
            .collect();
        assert_eq!(free, vec!["1"]);
        let pad = definition.pads.iter().find(|pad| pad.id == "1").unwrap();
        layout = add_pad_to_group(&layout, "row-1", pad).expect("pad re-added");
        assert_eq!(layout.groups[0].pad_ids.len(), 2);
        assert_eq!(add_pad_to_group(&layout, "row-1", pad), None);
        assert_eq!(add_pad_to_group(&layout, "missing", pad), None);
    }

    #[test]
    fn groups_add_and_remove_with_unique_ids() {
        let definition = imported_controller();
        let layout = materialize_layout(&definition).expect("materialized rows");
        assert_eq!(next_group_id(&layout), "group-3");
        // New groups start from one ungrouped pad; grouped pads and taken ids fail.
        let mut trimmed = remove_pad_from_group(&layout, "row-1", "1").expect("trimmed");
        trimmed = remove_group(&trimmed, "row-1");
        assert_eq!(trimmed.groups.len(), 1);
        let free = ungrouped_pads(&definition, &trimmed);
        assert_eq!(free.len(), 2);
        let added = add_group_for_pad(&trimmed, "group-3", free[0]).expect("group added");
        assert_eq!(added.groups.len(), 2);
        added.validate().expect("added group validates");
        assert_eq!(add_group_for_pad(&added, "group-3", free[1]), None);
        assert_eq!(add_group_for_pad(&added, "other", free[0]), None);
        assert_eq!(add_group_for_pad(&added, "  ", free[1]), None);
        // Dropping every group fails save-time validation.
        let emptied = remove_group(&remove_group(&added, "group-3"), "row-2");
        assert!(emptied.groups.is_empty());
        assert!(emptied.validate().is_err());
    }
}
