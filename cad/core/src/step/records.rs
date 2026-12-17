use cgmath::{InnerSpace, Vector3};
use std::collections::{HashMap, HashSet};
use step_p21::ast::{EntityInstance, Exchange, Name, Parameter, Record};

pub(super) type Matrix4 = cgmath::Matrix4<f64>;
pub(super) type SourceRecords<'a> = HashMap<u64, Vec<&'a Record>>;

pub(super) fn source_records(exchange: &Exchange) -> Result<SourceRecords<'_>, String> {
    if exchange.data.len() != 1 {
        return Err("STEP input requires exactly one DATA section".into());
    }
    let records: SourceRecords<'_> = exchange.data[0]
        .entities
        .iter()
        .map(|entity| match entity {
            EntityInstance::Simple { id, record } => (*id, vec![record]),
            EntityInstance::Complex { id, subsuper } => (*id, subsuper.0.iter().collect()),
        })
        .collect();
    if records.len() != exchange.data[0].entities.len() {
        return Err("duplicate STEP entity identity".into());
    }
    Ok(records)
}

pub(super) fn simple_record<'a>(
    records: &SourceRecords<'a>,
    id: u64,
) -> Result<&'a Record, String> {
    let records = records
        .get(&id)
        .ok_or_else(|| format!("missing representation item #{id}"))?;
    match records.as_slice() {
        [record] => Ok(record),
        _ => Err(format!("unsupported complex representation item #{id}")),
    }
}

pub(super) fn named_record<'a>(
    records: &SourceRecords<'a>,
    id: u64,
    name: &str,
) -> Result<&'a Record, String> {
    let record = simple_record(records, id)?;
    if record.name != name {
        return Err(format!("entity #{id} is {}, expected {name}", record.name));
    }
    Ok(record)
}

pub(super) fn parameters(record: &Record, count: usize) -> Result<&[Parameter], String> {
    match &record.parameter {
        Parameter::List(p) if p.len() == count => Ok(p),
        _ => Err(format!("malformed {} parameters", record.name)),
    }
}

pub(super) fn reference(parameter: &Parameter) -> Result<u64, String> {
    match parameter {
        Parameter::Ref(Name::Entity(id)) => Ok(*id),
        _ => Err("expected STEP entity reference".into()),
    }
}

/// Minimum-arity parameter list for unit/representation records whose optional
/// trailing attributes may be omitted; exact-arity callers use [`parameters`].
pub(super) fn list_params(record: &Record, count: usize) -> Result<&[Parameter], String> {
    let Parameter::List(params) = &record.parameter else {
        return Err(format!("{} record is not a parameter list", record.name));
    };
    if params.len() < count {
        return Err(format!(
            "{} record has {} parameters, expected {count}",
            record.name,
            params.len()
        ));
    }
    Ok(params)
}

/// Entity reference as `Option`, for optional links where a missing/non-ref value
/// is an expected `None` rather than a hard parse error.
pub(super) fn entity_ref(parameter: &Parameter) -> Option<u64> {
    match parameter {
        Parameter::Ref(Name::Entity(id)) => Some(*id),
        _ => None,
    }
}

/// Real or integer STEP number, rejecting non-finite overflow before geometry.
pub(super) fn real(parameter: &Parameter) -> Result<f64, String> {
    let value = match parameter {
        Parameter::Real(v) => *v,
        Parameter::Integer(v) => *v as f64,
        _ => return Err("expected numeric STEP parameter".into()),
    };
    if !value.is_finite() {
        return Err("nonfinite STEP numeric value".into());
    }
    Ok(value)
}

/// Scale-safe unit normalization: divide by the largest component first so a very
/// large direction cannot overflow its square, matching the assembly frame path.
pub(super) fn normalize_direction(direction: Vector3<f64>) -> Vector3<f64> {
    let scale = direction
        .x
        .abs()
        .max(direction.y.abs())
        .max(direction.z.abs());
    if direction.x.is_finite() && direction.y.is_finite() && direction.z.is_finite() && scale > 0.0
    {
        (direction / scale).normalize()
    } else {
        direction
    }
}

/// Read a named CARTESIAN_POINT/DIRECTION three-vector entity's coordinate or
/// direction-ratios list (parameter index 1) as finite values.
pub(super) fn named_vec3(
    records: &SourceRecords<'_>,
    id: u64,
    kind: &str,
) -> Result<Vector3<f64>, String> {
    let record = named_record(records, id, kind)?;
    let params = parameters(record, 2)?;
    let values = match &params[1] {
        Parameter::List(values) => values,
        _ => return Err(format!("{kind} #{id} lacks a coordinate list")),
    };
    let [x, y, z] = values.as_slice() else {
        return Err(format!("{kind} #{id} is not three-dimensional"));
    };
    let vector = Vector3::new(real(x)?, real(y)?, real(z)?);
    if ![vector.x, vector.y, vector.z].iter().all(|c| c.is_finite()) {
        return Err(format!("{kind} #{id} has non-finite coordinates"));
    }
    Ok(vector)
}

/// AXIS2_PLACEMENT_3D axis/ref_direction parameter (indices 2 and 3), where an
/// omitted optional (`$`/`*`) means the STEP default. Returned directions are
/// scale-safe normalized; a zero or non-finite direction rejects the frame.
pub(super) fn optional_direction(
    records: &SourceRecords<'_>,
    parameter: &Parameter,
) -> Result<Option<Vector3<f64>>, String> {
    if matches!(parameter, Parameter::NotProvided) {
        return Ok(None);
    }
    let direction = named_vec3(records, reference(parameter)?, "DIRECTION")?;
    if !direction.x.is_finite()
        || !direction.y.is_finite()
        || !direction.z.is_finite()
        || direction == Vector3::new(0.0, 0.0, 0.0)
    {
        return Err("axis placement has a zero or non-finite direction".into());
    }
    Ok(Some(normalize_direction(direction)))
}

const MIN_DIRECTION_SINE: f64 = 1e-12;

/// STEP AXIS2 placement axes: `z` is the axis direction (default +Z), `x` the
/// reference direction projected perpendicular to `z` with the standard ±X
/// fallback. An explicitly parallel reference rejects; the returned triple is
/// `(x, y = z × x, z)`.
pub(super) fn axis2_axes(
    z: Option<Vector3<f64>>,
    reference_direction: Option<Vector3<f64>>,
) -> Result<(Vector3<f64>, Vector3<f64>, Vector3<f64>), String> {
    let z = z.unwrap_or_else(Vector3::unit_z);
    let fallback = if z == Vector3::unit_x() || z == -Vector3::unit_x() {
        Vector3::unit_y()
    } else {
        Vector3::unit_x()
    };
    let x = reference_direction.unwrap_or(fallback);
    if reference_direction.is_some() && z.cross(x).magnitude() <= MIN_DIRECTION_SINE {
        return Err("axis and reference directions are parallel or near-parallel".into());
    }
    let projected = x - x.dot(z) * z;
    let x = if projected.magnitude2() <= MIN_DIRECTION_SINE * MIN_DIRECTION_SINE {
        let fallback_projected = fallback - fallback.dot(z) * z;
        if fallback_projected.magnitude2() <= MIN_DIRECTION_SINE * MIN_DIRECTION_SINE {
            return Err("parallel mapped placement axes".into());
        }
        fallback_projected.normalize()
    } else {
        projected.normalize()
    };
    Ok((x, z.cross(x), z))
}

/// Decode an AXIS2_PLACEMENT_3D record (name, location, axis, ref_direction) into a
/// column-major frame, scaling the origin by the representation length factor;
/// directions are dimensionless and stay unscaled.
pub(super) fn axis2_placement_frame(
    records: &SourceRecords<'_>,
    record: &Record,
    factor: f64,
) -> Result<Matrix4, String> {
    let params = parameters(record, 4)?;
    let origin = named_vec3(records, reference(&params[1])?, "CARTESIAN_POINT")? * factor;
    let z = optional_direction(records, &params[2])?;
    let reference_direction = optional_direction(records, &params[3])?;
    let (x, y, z) = axis2_axes(z, reference_direction)?;
    Ok(Matrix4::from_cols(
        x.extend(0.0),
        y.extend(0.0),
        z.extend(0.0),
        origin.extend(1.0),
    ))
}

// Admission limits per import, shared across all roots and assembly paths.
// A traversal step is one representation visit, item visit, assembly path or edge.
// Occurrences count both solids and curve sets, before geometry is materialized.
pub(super) const MAX_OCCURRENCE_TRAVERSAL_STEPS: usize = 16_384;
pub(super) const MAX_STEP_OCCURRENCES: usize = 1_024;

#[derive(Default)]
pub(super) struct OccurrenceBudget {
    traversal_steps: usize,
    pub(super) instances: Vec<(u64, Matrix4, u64)>,
    pub(super) seen_mappings: HashSet<u64>,
}

impl OccurrenceBudget {
    pub(super) fn traverse(&mut self) -> Result<(), String> {
        if self.traversal_steps == MAX_OCCURRENCE_TRAVERSAL_STEPS {
            return Err(format!(
                "STEP traversal limit exceeded ({MAX_OCCURRENCE_TRAVERSAL_STEPS} steps)"
            ));
        }
        self.traversal_steps += 1;
        Ok(())
    }

    pub(super) fn emit(&mut self, instance: (u64, Matrix4, u64)) -> Result<(), String> {
        if self.instances.len() == MAX_STEP_OCCURRENCES {
            return Err(format!(
                "STEP occurrence limit exceeded ({MAX_STEP_OCCURRENCES} occurrences)"
            ));
        }
        self.instances.push(instance);
        Ok(())
    }
}

pub(super) fn validate_assembly_completeness(
    declared_occurrences: usize,
    decoded_edges: usize,
    traversed_edges: usize,
) -> Result<(), String> {
    if declared_occurrences != decoded_edges {
        return Err(format!(
            "incomplete assembly import: {declared_occurrences} NEXT_ASSEMBLY_USAGE_OCCURRENCE records but {decoded_edges} decoded graph edges"
        ));
    }
    if decoded_edges != traversed_edges {
        return Err(format!(
            "incomplete assembly import: {decoded_edges} decoded graph edges but only {traversed_edges} occur in assembly paths"
        ));
    }
    Ok(())
}

pub(super) fn source_occurrence_ids(exchange: &Exchange) -> HashSet<u64> {
    exchange
        .data
        .iter()
        .flat_map(|section| &section.entities)
        .filter_map(|entity| match entity {
            EntityInstance::Simple { id, record } => {
                (record.name == "NEXT_ASSEMBLY_USAGE_OCCURRENCE").then_some(*id)
            }
            EntityInstance::Complex { id, subsuper } => subsuper
                .0
                .iter()
                .any(|record: &Record| record.name == "NEXT_ASSEMBLY_USAGE_OCCURRENCE")
                .then_some(*id),
        })
        .collect()
}

pub(super) fn validate_occurrence_identity(
    source_ids: &HashSet<u64>,
    pds_ids_by_nauo: &HashMap<u64, Vec<u64>>,
    cdsr_links_by_pds: &HashMap<u64, usize>,
) -> Result<(), String> {
    for id in source_ids {
        let pds_ids = pds_ids_by_nauo
            .get(id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if pds_ids.len() != 1 {
            return Err(format!(
                "incomplete assembly import: NEXT_ASSEMBLY_USAGE_OCCURRENCE #{id} has {} PRODUCT_DEFINITION_SHAPE definition links; exactly one is supported",
                pds_ids.len()
            ));
        }
        let cdsr_links = cdsr_links_by_pds.get(&pds_ids[0]).copied().unwrap_or(0);
        if cdsr_links != 1 {
            return Err(format!(
                "incomplete assembly import: occurrence PRODUCT_DEFINITION_SHAPE #{} has {cdsr_links} CONTEXT_DEPENDENT_SHAPE_REPRESENTATION links; exactly one is supported",
                pds_ids[0]
            ));
        }
    }
    if pds_ids_by_nauo.keys().any(|id| !source_ids.contains(id)) {
        return Err(
            "incomplete assembly import: typed PDS links reference a non-source NAUO".into(),
        );
    }
    Ok(())
}
