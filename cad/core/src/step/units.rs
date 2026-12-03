mod decode;
pub(super) mod precision;
use super::records::Matrix4;
use cgmath::SquareMatrix;
pub(in crate::step) use decode::decode_step_bytes;
use decode::{
    UnitKind, checked_records, entity_ref, is_shape_representation_kind, list_params,
    unit_factor_mm, unit_kind,
};

use std::collections::{HashMap, HashSet};

use step_p21::ast::{EntityInstance, Exchange, Parameter};
#[cfg(test)]
use step_p21::parser;

#[cfg(test)]
fn resolve_mm_per_unit(step: &str) -> Result<f64, String> {
    let factors = resolve_mm_per_unit_by_representation(step)?;
    let mut values = factors.values();
    let expected = *values
        .next()
        .ok_or("no shape representation factors found")?;
    if values.any(|factor| !same_factor(expected, *factor)) {
        return Err(format!(
            "mixed shape representation length contexts are unsupported: {factors:?}"
        ));
    }
    Ok(expected)
}

#[cfg(test)]
fn resolve_mm_per_unit_by_representation(step: &str) -> Result<HashMap<u64, f64>, String> {
    let exchange = parser::parse(step).map_err(|error| format!("STEP AST parse: {error}"))?;
    length_factors(&exchange)
}

pub(super) fn length_factors(exchange: &Exchange) -> Result<HashMap<u64, f64>, String> {
    if exchange.data.len() != 1 {
        return Err(format!(
            "unit resolver requires exactly one DATA section, got {}",
            exchange.data.len()
        ));
    }
    let records = checked_records(exchange)?;

    let mut assignments = HashMap::<u64, Vec<u64>>::new();
    let mut units = HashMap::<u64, f64>::new();
    for (id, entity_records) in &records {
        let assignment_records = entity_records
            .iter()
            .filter(|record| record.name == "GLOBAL_UNIT_ASSIGNED_CONTEXT")
            .collect::<Vec<_>>();
        if assignment_records.len() > 1 {
            return Err(format!(
                "context entity #{id} has {} GLOBAL_UNIT_ASSIGNED_CONTEXT records; exactly one is supported",
                assignment_records.len()
            ));
        }
        if let Some(record) = assignment_records.first() {
            let representation_context_records = entity_records
                .iter()
                .filter(|record| record.name == "REPRESENTATION_CONTEXT")
                .count();
            if representation_context_records != 1 {
                return Err(format!(
                    "assigned context entity #{id} has {representation_context_records} REPRESENTATION_CONTEXT records; exactly one is required"
                ));
            }
            let params = list_params(record, 1)?;
            let Parameter::List(references) = &params[0] else {
                return Err(format!(
                    "GLOBAL_UNIT_ASSIGNED_CONTEXT #{id} has no unit reference list"
                ));
            };
            let unit_ids = references
                .iter()
                .map(|parameter| entity_ref(parameter).ok_or_else(|| {
                    format!("GLOBAL_UNIT_ASSIGNED_CONTEXT #{id} contains a non-entity unit reference")
                }))
                .collect::<Result<Vec<_>, _>>()?;
            let mut unique_unit_ids = HashSet::new();
            for unit_id in &unit_ids {
                if !unique_unit_ids.insert(*unit_id) {
                    return Err(format!(
                        "GLOBAL_UNIT_ASSIGNED_CONTEXT #{id} repeats unit reference #{unit_id}"
                    ));
                }
                let unit_records = records.get(unit_id).ok_or_else(|| {
                    format!(
                        "GLOBAL_UNIT_ASSIGNED_CONTEXT #{id} references missing entity #{unit_id}"
                    )
                })?;
                unit_kind(*unit_id, unit_records)?;
            }
            assignments.insert(*id, unit_ids);
        }
    }
    let mut representation_contexts = Vec::new();
    for (id, entity_records) in &records {
        for record in entity_records {
            if is_shape_representation_kind(&record.name) {
                let params = match &record.parameter {
                    Parameter::List(params) => params,
                    _ => {
                        return Err(format!(
                            "shape representation #{id} has malformed parameters"
                        ));
                    }
                };
                let context_id = params.get(2).and_then(entity_ref).ok_or_else(|| {
                    format!("shape representation #{id} has no typed context reference")
                })?;
                representation_contexts.push((*id, context_id));
                break;
            }
        }
    }
    if representation_contexts.is_empty() {
        return Err("no typed shape representation contexts found".into());
    }

    let mut resolved = Vec::new();
    for (representation_id, context_id) in representation_contexts {
        let context_entity = records.get(&context_id).ok_or_else(|| {
            format!(
                "shape representation #{representation_id} references missing context entity #{context_id}"
            )
        })?;
        let representation_context_records = context_entity
            .iter()
            .filter(|record| record.name == "REPRESENTATION_CONTEXT")
            .count();
        if representation_context_records != 1 {
            return Err(format!(
                "shape representation #{representation_id} context #{context_id} has {representation_context_records} REPRESENTATION_CONTEXT records; exactly one is required"
            ));
        }
        let unit_ids = assignments.get(&context_id);
        if unit_ids.is_some_and(Vec::is_empty) {
            return Err(format!(
                "shape representation #{representation_id} context #{context_id} has an empty GLOBAL_UNIT_ASSIGNED_CONTEXT"
            ));
        }
        let length_ids = unit_ids
            .into_iter()
            .flatten()
            .filter(|unit_id| {
                records
                    .get(unit_id)
                    .and_then(|unit_records| unit_kind(**unit_id, unit_records).ok())
                    == Some(UnitKind::Length)
            })
            .copied()
            .collect::<Vec<_>>();
        if length_ids.len() > 1 {
            return Err(format!(
                "shape representation #{representation_id} context #{context_id} assigns {} length units; at most one is supported",
                length_ids.len()
            ));
        }
        let Some(unit_id) = length_ids.first().copied() else {
            // A missing length assignment means coordinates are already millimetres.
            resolved.push((representation_id, context_id, 0, 1.0));
            continue;
        };
        let factor = if let Some(factor) = units.get(&unit_id) {
            *factor
        } else {
            let mut stack = HashSet::new();
            let factor = unit_factor_mm(unit_id, &records, &mut stack)?;
            units.insert(unit_id, factor);
            factor
        };
        resolved.push((representation_id, context_id, unit_id, factor));
    }

    Ok(resolved
        .into_iter()
        .map(|(representation_id, _, _, factor)| (representation_id, factor))
        .collect())
}

pub(super) fn representation_items(exchange: &Exchange) -> Result<HashMap<u64, Vec<u64>>, String> {
    if exchange.data.len() != 1 {
        return Err(format!(
            "representation item resolver requires exactly one DATA section, got {}",
            exchange.data.len()
        ));
    }
    let mut item_lists = HashMap::new();
    for instance in &exchange.data[0].entities {
        let (id, entity_records) = match instance {
            EntityInstance::Simple { id, record } => (*id, std::slice::from_ref(record)),
            EntityInstance::Complex { id, subsuper } => (*id, subsuper.0.as_slice()),
        };
        for record in entity_records {
            if !is_shape_representation_kind(&record.name) {
                continue;
            }
            let params = list_params(record, 3)?;
            let Parameter::List(items) = &params[1] else {
                return Err(format!("shape representation #{id} has no typed item list"));
            };
            let items = items
                .iter()
                .map(|item| {
                    entity_ref(item)
                        .ok_or_else(|| format!("shape representation #{id} has a non-entity item"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            if item_lists.insert(id, items).is_some() {
                return Err(format!(
                    "entity #{id} contains duplicate shape representation records"
                ));
            }
        }
    }
    Ok(item_lists)
}

pub fn same_factor(a: f64, b: f64) -> bool {
    (a - b).abs() <= a.abs().max(b.abs()) * 1e-12
}

pub fn solid_representation_units(
    solid_ids: &[u64],
    representation_items: &HashMap<u64, Vec<u64>>,
    representation_units: &HashMap<u64, f64>,
) -> Result<HashMap<u64, f64>, String> {
    let mut result = HashMap::new();
    for solid_id in solid_ids {
        let mut owners = representation_items
            .iter()
            .filter(|(_, items)| items.contains(solid_id))
            .map(|(representation_id, _)| {
                representation_units
                    .get(representation_id)
                    .map(|factor| (*representation_id, *factor))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| format!("solid #{solid_id} is directly referenced by a representation without a resolved context"))?;
        owners.sort_unstable_by_key(|(representation_id, _)| *representation_id);
        if owners.is_empty() {
            return Err(format!(
                "solid #{solid_id} has no direct shape representation owner; indirect/shared ownership is unsupported"
            ));
        }
        let expected = owners[0].1;
        if owners
            .iter()
            .any(|(_, factor)| !same_factor(*factor, expected))
        {
            return Err(format!(
                "solid #{solid_id} is shared across representation contexts with conflicting length units: {owners:?}"
            ));
        }
        result.insert(*solid_id, expected);
    }
    Ok(result)
}

pub fn validate_placement_matrix(matrix: Matrix4) -> Result<(), String> {
    let values = [
        matrix.x.x, matrix.x.y, matrix.x.z, matrix.x.w, matrix.y.x, matrix.y.y, matrix.y.z,
        matrix.y.w, matrix.z.x, matrix.z.y, matrix.z.z, matrix.z.w, matrix.w.x, matrix.w.y,
        matrix.w.z, matrix.w.w,
    ];
    if values.iter().any(|value| !value.is_finite()) {
        return Err("non-finite placement matrix".into());
    }
    let determinant = matrix.determinant();
    let x_norm = (matrix.x.x.powi(2) + matrix.x.y.powi(2) + matrix.x.z.powi(2)).sqrt();
    let y_norm = (matrix.y.x.powi(2) + matrix.y.y.powi(2) + matrix.y.z.powi(2)).sqrt();
    let z_norm = (matrix.z.x.powi(2) + matrix.z.y.powi(2) + matrix.z.z.powi(2)).sqrt();
    let scale = x_norm * y_norm * z_norm;
    if !scale.is_finite() || scale == 0.0 || determinant.abs() <= scale * 1e-12 {
        return Err("singular placement axes".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod step_byte_decode_tests;

#[cfg(test)]
mod test_fixture;
