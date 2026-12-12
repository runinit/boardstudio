//! Access-opening and opening-vertex changes.
use super::super::identity::{IdentityFloor, reserve_opening_identity, reserve_vertex_identity};
use super::super::validation::{find_item_mut, validate_openings};
use super::types::{OPENING_UNAVAILABLE, VERTEX_UNAVAILABLE, remove_item};
use crate::model::*;
use boardstudio_model::mechanical::change::{MechanicalChange, OpeningChange};

fn opening_mut<'a>(
    openings: &'a mut [MechanicalOpening],
    id: &str,
) -> Result<&'a mut MechanicalOpening, String> {
    find_item_mut(openings, |opening| opening.id == id, OPENING_UNAVAILABLE)
}

/// Applies one change in this domain, or `None` when another domain owns it.
pub(super) fn try_apply(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    identity_floor: IdentityFloor,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::Opening(OpeningChange::Add) => {
            let id = reserve_opening_identity(configuration, identity_floor.opening)?;
            let mut opening = MechanicalOpening {
                id: id.clone(),
                vertices: Vec::new(),
                z: 0.0,
                height: 10.0,
                next_vertex_identity: 0,
            };
            for point in [
                Vec2 { x: -2.5, y: -2.5 },
                Vec2 { x: 2.5, y: -2.5 },
                Vec2 { x: 2.5, y: 2.5 },
                Vec2 { x: -2.5, y: 2.5 },
            ] {
                let vertex_id = reserve_vertex_identity(&mut opening, identity_floor.vertex)?;
                opening.vertices.push(MechanicalOpeningVertex {
                    id: vertex_id,
                    point,
                });
            }
            configuration
                .openings
                .get_or_insert_with(Vec::new)
                .push(opening);
            changed.push(id);
        }
        MechanicalChange::Opening(OpeningChange::Remove { opening_id }) => {
            let removed = remove_item(
                configuration.openings.as_mut(),
                |item| item.id == *opening_id,
                OPENING_UNAVAILABLE,
            )?;
            changed.push(removed.id);
        }
        MechanicalChange::Opening(OpeningChange::AddVertex { opening_id }) => {
            let openings = configuration.openings.as_deref_mut().unwrap_or_default();
            let opening = opening_mut(openings, opening_id)?;
            let vertex_id = reserve_vertex_identity(opening, identity_floor.vertex)?;
            let first = opening.vertices.first().ok_or(OPENING_UNAVAILABLE)?.point;
            let last = opening.vertices.last().ok_or(OPENING_UNAVAILABLE)?.point;
            opening.vertices.push(MechanicalOpeningVertex {
                id: vertex_id.clone(),
                point: Vec2 {
                    x: f64::midpoint(first.x, last.x),
                    y: f64::midpoint(first.y, last.y),
                },
            });
            let opening_id = opening.id.clone();
            validate_openings(openings)?;
            changed.push(opening_id);
            changed.push(vertex_id);
        }
        MechanicalChange::Opening(OpeningChange::RemoveVertex {
            opening_id,
            vertex_id,
        }) => {
            let openings = configuration.openings.as_deref_mut().unwrap_or_default();
            let opening = opening_mut(openings, opening_id)?;
            let matches = |vertex: &MechanicalOpeningVertex| vertex.id == *vertex_id;
            if opening.vertices.len() <= 3 && opening.vertices.iter().any(matches) {
                return Err("An opening footprint needs at least three vertices.".into());
            }
            let removed = remove_item(Some(&mut opening.vertices), matches, VERTEX_UNAVAILABLE)?;
            let opening_id = opening.id.clone();
            validate_openings(openings)?;
            changed.extend([opening_id, removed.id]);
        }
        MechanicalChange::Opening(OpeningChange::SetBottomZ { opening_id, z }) => {
            let opening = opening_mut(
                configuration.openings.as_deref_mut().unwrap_or_default(),
                opening_id,
            )?;
            opening.z = *z;
            validate_openings(std::slice::from_ref(opening))?;
            changed.push(opening_id.clone());
        }
        MechanicalChange::Opening(OpeningChange::SetHeight { opening_id, height }) => {
            let opening = opening_mut(
                configuration.openings.as_deref_mut().unwrap_or_default(),
                opening_id,
            )?;
            opening.height = *height;
            validate_openings(std::slice::from_ref(opening))?;
            changed.push(opening_id.clone());
        }
        MechanicalChange::Opening(OpeningChange::SetVertexPosition {
            opening_id,
            vertex_id,
            at,
        }) => {
            let opening = opening_mut(
                configuration.openings.as_deref_mut().unwrap_or_default(),
                opening_id,
            )?;
            let vertex = find_item_mut(
                &mut opening.vertices,
                |vertex| vertex.id == *vertex_id,
                VERTEX_UNAVAILABLE,
            )?;
            vertex.point = *at;
            validate_openings(std::slice::from_ref(opening))?;
            changed.extend([opening_id.clone(), vertex_id.clone()]);
        }
        _ => return Ok(None),
    };
    Ok(Some(()))
}
