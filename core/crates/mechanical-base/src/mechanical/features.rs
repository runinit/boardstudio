//! Mechanical mirror pairs and linked features.
//!
//! Owns the persisted pair/feature rules: pair membership and mapping validation,
//! the shared-construction subset, per-feature linked/local/omitted states, and
//! counterpart geometry derived from the single authored value. Generated
//! clearance parts remain projections, not a second relationship store.
//!
//! # Rules enforced here
//!
//! * A pair names exactly two distinct physical instances that exist in
//!   [`ProjectDoc::hardware`], pair ids are unique in the document, and an
//!   instance belongs to at most one pair.
//! * A pair mapping is finite. A feature's kind must match its value variant
//!   (mounts and closure mounts share [`MechanicalFeatureValue::Mount`]), its
//!   relationship id is unique within the pair, and its `author` is one of the
//!   two members.
//! * Every feature carries exactly one member record per pair member, with a
//!   non-empty member feature id that is unique for that instance within the
//!   pair. The authoring member's record is [`MechanicalFeatureState::Linked`]:
//!   the stored value is the linked value, while `Local` and `Omitted` records
//!   are per-half exceptions.
//! * Construction consistency: a member that owns its construction locally
//!   ([`MechanicalConstructionOwnership::Local`]) must already store the pair's
//!   shared subset, because that member's own configuration stays authoritative.
//!   A [`MechanicalConstructionOwnership::Pair`] member takes the pair
//!   construction as authority, so its stored shared subset is only an overlay
//!   base and may differ. [`MechanicalConstructionOwnership::Legacy`] members
//!   resolve their shared subset through the legacy overlay in [`super::inputs`],
//!   which this module does not re-derive, so they are not compared here.
//!
//! # Stored frames
//!
//! A feature's authored value is stored in its authoring member's Case frame. The
//! other half's geometry is derived on demand by [`counterpart`] and never
//! persisted as a second writable value.

use crate::model::*;

mod validation;
pub use validation::validate;

/// The other half's derived geometry for a linked feature.
#[derive(Clone, Debug, PartialEq)]
pub struct Counterpart {
    /// The member that receives the derived geometry.
    pub instance_id: String,
    /// That member's own feature id for this relationship.
    pub feature_id: String,
    /// The derived geometry in that member's Case frame.
    pub value: MechanicalFeatureValue,
}

/// The direction a counterpart is derived in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    /// From the first pair member to the second, using the stored mapping.
    Forward,
    /// From the second pair member back to the first, using the exact inverse.
    Inverse,
}

impl Direction {
    fn point(self, mapping: Pose2, point: Vec2) -> Vec2 {
        match self {
            Direction::Forward => boardstudio_model::mechanical::pair::forward(mapping, point),
            Direction::Inverse => boardstudio_model::mechanical::pair::inverse(mapping, point),
        }
    }

    fn pose(self, mapping: Pose2) -> Pose2 {
        match self {
            Direction::Forward => mapping,
            Direction::Inverse => inverse_pose(mapping),
        }
    }
}

pub use boardstudio_model::mechanical::features::inverse_pose;

/// Derives the other half's geometry for a linked feature.
///
/// The authored value lives in its authoring member's Case frame. When
/// `from_instance_id` is the author, the counterpart is the other member and its
/// geometry is the authored value mapped through the pair map: mounts and closure
/// mounts map their `at` point, authored openings go through
/// [`boardstudio_model::mechanical::pair::reflect_opening`] (vertex ids preserved, winding reversed,
/// `z`/`height` preserved), and gasket anchors are carried over unchanged because
/// their region association is re-derived against the counterpart's own contours.
/// When `from_instance_id` is the non-authoring linked half, the counterpart is
/// the author and its geometry is the stored authored value itself.
///
/// Returns `Ok(None)` when either half is `Local` or `Omitted`: a local half owns
/// its own geometry and an omitted half has none, so neither has a derived
/// counterpart. Errors when the instance is not a pair member or a member record
/// is missing.
pub fn counterpart(
    pair: &MechanicalMirrorPair,
    feature: &MechanicalFeature,
    from_instance_id: &str,
) -> Result<Option<Counterpart>, String> {
    let from_index = pair
        .members
        .iter()
        .position(|member| member == from_instance_id)
        .ok_or_else(|| {
            format!(
                "physical instance {from_instance_id:?} is not a member of mechanical pair {:?}",
                pair.id
            )
        })?;
    let author_index = pair
        .members
        .iter()
        .position(|member| member == &feature.author)
        .ok_or_else(|| {
            format!(
                "mechanical feature {:?} authors from {:?}, which is not a member of pair {:?}",
                feature.id, feature.author, pair.id
            )
        })?;
    let other_id = &pair.members[1 - from_index];
    let from_member = feature_member(feature, from_instance_id).ok_or_else(|| {
        format!(
            "mechanical feature {:?} has no member record for {from_instance_id:?}",
            feature.id
        )
    })?;
    let other_member = feature_member(feature, other_id).ok_or_else(|| {
        format!(
            "mechanical feature {:?} has no member record for {other_id:?}",
            feature.id
        )
    })?;
    if from_member.state != MechanicalFeatureState::Linked
        || other_member.state != MechanicalFeatureState::Linked
    {
        return Ok(None);
    }
    // The authored value lives in the author's frame, so mapping it out uses the
    // direction of the authoring member, not of the caller.
    let value = if from_index == author_index {
        let direction = if from_index == 0 {
            Direction::Forward
        } else {
            Direction::Inverse
        };
        map_value(pair.mapping, &feature.value, direction)
    } else {
        feature.value.clone()
    };
    Ok(Some(Counterpart {
        instance_id: other_id.clone(),
        feature_id: other_member.feature_id.clone(),
        value,
    }))
}

/// The member record a linked feature carries for one half, by durable id.
pub fn feature_member<'a>(
    feature: &'a MechanicalFeature,
    instance_id: &str,
) -> Option<&'a MechanicalFeatureMember> {
    feature
        .members
        .iter()
        .find(|member| member.instance_id == instance_id)
}

fn map_value(
    mapping: Pose2,
    value: &MechanicalFeatureValue,
    direction: Direction,
) -> MechanicalFeatureValue {
    match value {
        MechanicalFeatureValue::Mount { mount } => MechanicalFeatureValue::Mount {
            mount: Mount {
                at: direction.point(mapping, mount.at),
                ..mount.clone()
            },
        },
        MechanicalFeatureValue::ClosureMount { closure } => MechanicalFeatureValue::ClosureMount {
            closure: ClosureMount {
                mount: Mount {
                    at: direction.point(mapping, closure.mount.at),
                    ..closure.mount.clone()
                },
                ..closure.clone()
            },
        },
        MechanicalFeatureValue::Opening { opening } => MechanicalFeatureValue::Opening {
            opening: boardstudio_model::mechanical::pair::reflect_opening(
                direction.pose(mapping),
                opening,
            ),
        },
        // The anchor keeps its identity, region association and fraction. Its
        // resolved placement is mirrored by `mirror_support` once the counterpart
        // has been resolved against that member's own contours.
        MechanicalFeatureValue::GasketSupport { anchor } => MechanicalFeatureValue::GasketSupport {
            anchor: anchor.clone(),
        },
        MechanicalFeatureValue::MagneticRail { rail } => {
            MechanicalFeatureValue::MagneticRail { rail: rail.clone() }
        }
    }
}

/// Mirrors a resolved gasket support through the pair map.
///
/// The support's `at` point maps through the pair map and its `tangent`/`normal`
/// through the linear part, so the reflected support keeps a consistent frame and
/// the contour's winding; `length`, `width`, `z`, `thickness`, identity, region
/// association and placement ownership are preserved. Pass
/// [`inverse_pose`]`(pair.mapping)` to mirror from the second member back to the
/// first.
pub fn mirror_support(
    mapping: Pose2,
    support: &MechanicalGasketSupport,
) -> MechanicalGasketSupport {
    MechanicalGasketSupport {
        at: boardstudio_model::mechanical::pair::forward(mapping, support.at),
        tangent: boardstudio_model::mechanical::pair::forward_vector(mapping, support.tangent),
        normal: boardstudio_model::mechanical::pair::forward_vector(mapping, support.normal),
        ..support.clone()
    }
}

/// Mirrors a resolved magnetic rail through the pair map.
///
/// The rail's `at`, `channel_center`, and every `disc_centers` point map
/// through the pair map while its `tangent`/`normal` transform through the
/// linear part; `length`, `channel_width`, `pocket_depth`, `land_width`, Z
/// bands, `profile`, identity, and placement ownership are preserved. Pass
/// [`inverse_pose`]`(pair.mapping)` to mirror from the second member back to
/// the first.
pub fn mirror_rail(mapping: Pose2, rail: &ResolvedMagneticRail) -> ResolvedMagneticRail {
    ResolvedMagneticRail {
        at: boardstudio_model::mechanical::pair::forward(mapping, rail.at),
        channel_center: boardstudio_model::mechanical::pair::forward(mapping, rail.channel_center),
        tangent: boardstudio_model::mechanical::pair::forward_vector(mapping, rail.tangent),
        normal: boardstudio_model::mechanical::pair::forward_vector(mapping, rail.normal),
        disc_centers: rail
            .disc_centers
            .iter()
            .map(|&point| boardstudio_model::mechanical::pair::forward(mapping, point))
            .collect(),
        ..rail.clone()
    }
}

/// The shared construction subset of a mechanical configuration.
///
/// Shared by a pair: plate/case `method` and `mount`, `integrated_plate_frame`,
/// `bottom_style`, `middle_frame`, the dimensional and foam settings
/// (`plate_thickness`, `plate_foam_thickness`, `bottom_foam_thickness`,
/// `bottom_thickness`, `plate_to_pcb`, `wall_thickness`, `clearance`), the common
/// gasket dimensions/material (`gasket`, `gasket_travel`, `opening_allowance`,
/// `internal_gasket`), manufacturing processes (`part_processes`) and the gasket
/// layout's common settings.
///
/// Local to each member: `board_id`/`pcb_thickness`, `battery`/`battery_height`,
/// `mounts`, `closure_mounts`, `openings`, `stabilizers`, `profiles`,
/// `hardware` and `critical_fits`. The gasket layout's `supports` are local too,
/// because each half resolves its own anchors against its own contours; they are
/// not captured here.
pub fn shared_construction(configuration: &MechanicalConfiguration) -> SharedEnclosureSpec {
    SharedEnclosureSpec::from_configuration(configuration)
}

/// Writes a pair's shared construction subset onto a member configuration.
///
/// Only the fields captured by [`shared_construction`] are written. Board
/// identity and thickness, batteries, mounts, closure mounts, openings,
/// stabilizers, profiles, hardware specifications and critical fits are left
/// untouched, and the member's own gasket supports are preserved. An absent
/// optional field in `construction` leaves the member's stored value in place,
/// matching the pair read path in [`super::inputs`].
pub fn apply_construction(
    configuration: &mut MechanicalConfiguration,
    construction: &SharedEnclosureSpec,
) {
    construction.apply_to(configuration);
}

/// The state a member holds for one of its features, addressed by the member's
/// own feature id. `None` when the pair has no such member feature.
pub fn member_state(
    pair: &MechanicalMirrorPair,
    instance_id: &str,
    feature_id: &str,
) -> Option<MechanicalFeatureState> {
    pair.features
        .iter()
        .flat_map(|feature| feature.members.iter())
        .find(|member| member.instance_id == instance_id && member.feature_id == feature_id)
        .map(|member| member.state)
}

/// Sets a member feature's state, the data-level Link/Rejoin, MakeLocal and Omit.
pub fn set_member_state(
    pair: &mut MechanicalMirrorPair,
    instance_id: &str,
    feature_id: &str,
    state: MechanicalFeatureState,
) -> Result<(), String> {
    for feature in &mut pair.features {
        for member in &mut feature.members {
            if member.instance_id == instance_id && member.feature_id == feature_id {
                member.state = state;
                return Ok(());
            }
        }
    }
    Err(format!(
        "mechanical pair {:?} has no member feature {feature_id:?} for physical instance {instance_id:?}",
        pair.id
    ))
}

/// Adds a linked feature with a `Linked` record for both pair members.
///
/// The member feature id is the authored value's own id (the mount, opening or
/// anchor id), which both halves keep when geometry is reflected. Adding a
/// feature to only one half is a `Local` exception on an existing relationship
/// ([`make_local`]) or an ordinary local feature in that instance's own
/// configuration; it is not a pair record.
pub fn add_linked_feature(
    pair: &mut MechanicalMirrorPair,
    mut feature: MechanicalFeature,
) -> Result<(), String> {
    if !pair.members.contains(&feature.author) {
        return Err(format!(
            "mechanical feature {:?} authors from {:?}, which is not a member of pair {:?}",
            feature.id, feature.author, pair.id
        ));
    }
    if pair
        .features
        .iter()
        .any(|existing| existing.id == feature.id)
    {
        return Err(format!(
            "mechanical pair {:?} already has a feature {:?}",
            pair.id, feature.id
        ));
    }
    let member_feature_id = value_id(&feature.value);
    if member_feature_id.trim().is_empty() {
        return Err(format!(
            "mechanical feature {:?} of pair {:?} has an authored value without an id",
            feature.id, pair.id
        ));
    }
    if let Some(member) = pair
        .features
        .iter()
        .flat_map(|existing| &existing.members)
        .find(|member| {
            pair.members.contains(&member.instance_id) && member.feature_id == member_feature_id
        })
    {
        return Err(format!(
            "member feature id {:?} is not unique for physical instance {:?} in pair {:?}",
            member_feature_id, member.instance_id, pair.id
        ));
    }
    feature.members = pair
        .members
        .iter()
        .map(|instance_id| MechanicalFeatureMember {
            instance_id: instance_id.clone(),
            feature_id: member_feature_id.into(),
            state: MechanicalFeatureState::Linked,
        })
        .collect();
    pair.features.push(feature);
    Ok(())
}

fn value_id(value: &MechanicalFeatureValue) -> &str {
    match value {
        MechanicalFeatureValue::Mount { mount } => &mount.id,
        MechanicalFeatureValue::ClosureMount { closure } => &closure.mount.id,
        MechanicalFeatureValue::Opening { opening } => &opening.id,
        MechanicalFeatureValue::GasketSupport { anchor } => &anchor.id,
        MechanicalFeatureValue::MagneticRail { rail } => &rail.id,
    }
}

/// Materializes a member's own geometry for a linked feature (Make local).
///
/// The caller copies the currently derived geometry into the instance's ordinary
/// configuration; this records the exception so the other half keeps deriving
/// from the stored linked value.
pub fn make_local(
    pair: &mut MechanicalMirrorPair,
    instance_id: &str,
    feature_id: &str,
) -> Result<(), String> {
    set_member_state(pair, instance_id, feature_id, MechanicalFeatureState::Local)
}

/// Records an omission on one half (Remove on this half).
pub fn omit_member(
    pair: &mut MechanicalMirrorPair,
    instance_id: &str,
    feature_id: &str,
) -> Result<(), String> {
    set_member_state(
        pair,
        instance_id,
        feature_id,
        MechanicalFeatureState::Omitted,
    )
}

/// Clears one half's local/omitted exception, re-deriving from the stored value.
pub fn rejoin_member(
    pair: &mut MechanicalMirrorPair,
    instance_id: &str,
    feature_id: &str,
) -> Result<(), String> {
    set_member_state(
        pair,
        instance_id,
        feature_id,
        MechanicalFeatureState::Linked,
    )
}

/// Removes a linked feature with both member records (linked Delete).
pub fn remove_linked_feature(
    pair: &mut MechanicalMirrorPair,
    feature_id: &str,
) -> Result<(), String> {
    let index = pair
        .features
        .iter()
        .position(|feature| feature.id == feature_id)
        .ok_or_else(|| {
            format!(
                "mechanical pair {:?} has no feature {feature_id:?}",
                pair.id
            )
        })?;
    pair.features.remove(index);
    Ok(())
}

#[cfg(test)]
mod tests;

fn upsert_feature_item<T>(items: &mut Vec<T>, value: T, key: impl Fn(&T) -> &str) {
    if let Some(existing) = items
        .iter_mut()
        .find(|existing| key(existing) == key(&value))
    {
        *existing = value;
    } else {
        items.push(value);
    }
}

/// Installs visible geometry under the destination member's durable identity.
/// The pair's authored value can carry a different member's id; vertex and anchor
/// associations remain part of the value and are preserved.
pub fn install_feature(
    configuration: &mut MechanicalConfiguration,
    kind: MechanicalFeatureKind,
    feature_id: &str,
    value: &MechanicalFeatureValue,
) -> Result<(), String> {
    match (kind, value) {
        (MechanicalFeatureKind::Mount, MechanicalFeatureValue::Mount { mount }) => {
            let mut mount = mount.clone();
            mount.id = feature_id.to_owned();
            upsert_feature_item(&mut configuration.mounts, mount, |entry| &entry.id);
        }
        (MechanicalFeatureKind::ClosureMount, MechanicalFeatureValue::ClosureMount { closure }) => {
            let mut closure = closure.clone();
            closure.mount.id = feature_id.to_owned();
            let closures = configuration.closure_mounts.get_or_insert_with(Vec::new);
            upsert_feature_item(closures, closure, |entry| &entry.mount.id);
        }
        (MechanicalFeatureKind::Opening, MechanicalFeatureValue::Opening { opening }) => {
            let mut opening = opening.clone();
            opening.id = feature_id.to_owned();
            let openings = configuration.openings.get_or_insert_with(Vec::new);
            upsert_feature_item(openings, opening, |entry| &entry.id);
        }
        (
            MechanicalFeatureKind::GasketSupport,
            MechanicalFeatureValue::GasketSupport { anchor },
        ) => {
            let mut anchor = anchor.clone();
            anchor.id = feature_id.to_owned();
            upsert_feature_item(&mut configuration.gasket_supports, anchor, |entry| {
                &entry.id
            });
        }
        (MechanicalFeatureKind::MagneticRail, MechanicalFeatureValue::MagneticRail { rail }) => {
            let mut rail = rail.clone();
            rail.id = feature_id.to_owned();
            let rails = configuration.magnetic_rails.get_or_insert_with(Vec::new);
            upsert_feature_item(rails, rail, |entry| &entry.id);
        }
        _ => {
            return Err(format!(
                "Mechanical feature {feature_id:?} has a value that does not match its kind."
            ));
        }
    }
    Ok(())
}

pub fn remove_feature(
    configuration: &mut MechanicalConfiguration,
    kind: MechanicalFeatureKind,
    feature_id: &str,
) {
    match kind {
        MechanicalFeatureKind::Mount => {
            configuration.mounts.retain(|mount| mount.id != feature_id);
        }
        MechanicalFeatureKind::ClosureMount => {
            if let Some(mounts) = configuration.closure_mounts.as_mut() {
                mounts.retain(|closure| closure.mount.id != feature_id);
            }
        }
        MechanicalFeatureKind::Opening => {
            if let Some(openings) = configuration.openings.as_mut() {
                openings.retain(|opening| opening.id != feature_id);
            }
        }
        MechanicalFeatureKind::GasketSupport => {
            configuration
                .gasket_supports
                .retain(|anchor| anchor.id != feature_id);
        }
        MechanicalFeatureKind::MagneticRail => {
            if let Some(rails) = configuration.magnetic_rails.as_mut() {
                rails.retain(|rail| rail.id != feature_id);
            }
        }
    }
}
