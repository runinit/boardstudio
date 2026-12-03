//! Finite source LINE presentation, kept separate from surface triangles.
use super::assembly;
use super::records::{
    Matrix4, SourceRecords, named_record, parameters as record_parameters, reference,
    simple_record, source_records,
};
use super::units;
use super::units::precision::StepPrecision;
use crate::layered::brep::{Point3, Vector3};
use cgmath::{InnerSpace, Transform};
use std::collections::{HashMap, HashSet};
use step_p21::ast::{Exchange, Parameter};

// The original typed point/vector frame and scalar trim are retained. An
// endpoint-pair line would lose that frame when q - p cancels at a large origin.
struct SourceLine {
    _basis_id: u64,
    _interval: (f64, f64),
    _sense_agreement: bool,
    endpoints: [Point3; 2],
}

struct CurveOccurrence {
    _curve_id: u64,
    _set_id: u64,
    _representation_id: u64,
    _mm_per_unit: f64,
    _placement: Matrix4,
    _declared_uncertainty_mm: Option<f64>,
}

/// Source identity and composed placement for one finite line occurrence.
#[derive(Clone, Debug, PartialEq)]
pub struct StepLineOccurrence {
    pub line_occurrence_index: usize,
    pub trimmed_curve_id: u64,
    pub source_line_id: u64,
    pub curve_set_id: u64,
    pub representation_id: u64,
    pub source_unit_to_mm: f64,
    /// Column-major occurrence placement, applied after source-unit conversion.
    pub placement_f64: [f64; 16],
    pub declared_uncertainty_mm: Option<f64>,
}

/// Borrowed source-line presentation; endpoints are already placed in world millimetres.
pub struct StepLinePresentation<'a> {
    wireframe: &'a Wireframe,
}

impl StepLinePresentation<'_> {
    pub fn occurrences(&self) -> impl ExactSizeIterator<Item = StepLineOccurrence> + '_ {
        self.wireframe
            .occurrences
            .iter()
            .enumerate()
            .map(|(index, occurrence)| {
                let placement = occurrence._placement;
                StepLineOccurrence {
                    line_occurrence_index: index,
                    trimmed_curve_id: occurrence._curve_id,
                    source_line_id: self.wireframe._definitions[&occurrence._curve_id]._basis_id,
                    curve_set_id: occurrence._set_id,
                    representation_id: occurrence._representation_id,
                    source_unit_to_mm: occurrence._mm_per_unit,
                    placement_f64: [
                        placement.x.x,
                        placement.x.y,
                        placement.x.z,
                        placement.x.w,
                        placement.y.x,
                        placement.y.y,
                        placement.y.z,
                        placement.y.w,
                        placement.z.x,
                        placement.z.y,
                        placement.z.z,
                        placement.z.w,
                        placement.w.x,
                        placement.w.y,
                        placement.w.z,
                        placement.w.w,
                    ],
                    declared_uncertainty_mm: occurrence._declared_uncertainty_mm,
                }
            })
    }

    pub fn segments_mm(&self) -> impl ExactSizeIterator<Item = [[f64; 3]; 2]> + '_ {
        self.wireframe
            .segments
            .iter()
            .map(|segment| segment.map(|point| [point.x, point.y, point.z]))
    }

    pub fn render_positions(&self) -> &[[f32; 3]] {
        &self.wireframe.render_positions
    }

    pub fn segment_occurrences(&self) -> &[usize] {
        &self.wireframe._segment_occurrences
    }
}

enum CurveSetMember {
    Line(SourceLine),
    Point(Point3),
}

/// Retained source data; delivery borrows a view without exposing its storage.
#[derive(Default)]
pub(super) struct Wireframe {
    _definitions: HashMap<u64, SourceLine>,
    _members: HashMap<u64, CurveSetMember>,
    _sets: HashMap<u64, Vec<u64>>,
    retained_ids: HashSet<u64>,
    occurrences: Vec<CurveOccurrence>,
    segments: Vec<[Point3; 2]>,
    points: Vec<Point3>,
    render_positions: Vec<[f32; 3]>,
    _segment_occurrences: Vec<usize>,
}

impl Wireframe {
    pub(super) fn presentation(&self) -> StepLinePresentation<'_> {
        StepLinePresentation { wireframe: self }
    }

    pub(super) fn build(
        exchange: &Exchange,
        occurrences: &[(u64, Matrix4, u64)],
        units: &HashMap<u64, f64>,
        precision: &[StepPrecision],
    ) -> Result<Self, String> {
        let records = source_records(exchange);
        let curve_sets = assembly::curve_sets(&records);
        if curve_sets.is_empty() && occurrences.is_empty() {
            return Ok(Self::default());
        }
        let mut result = Self::default();
        for (set_id, placement, representation_id) in occurrences {
            units::validate_placement_matrix(*placement)?;
            let factor = *units
                .get(representation_id)
                .ok_or("wireframe representation lacks units")?;
            if !factor.is_finite() || factor <= 0. {
                return Err("invalid wireframe representation unit".into());
            }
            if !result._sets.contains_key(set_id) {
                let parameters =
                    record_parameters(named_record(&records, *set_id, "GEOMETRIC_CURVE_SET")?, 2)?;
                let Parameter::List(elements) = &parameters[1] else {
                    return Err("source curve set lacks its member SET".into());
                };
                if elements.is_empty() {
                    return Err("source curve set is empty".into());
                }
                let mut ids = Vec::new();
                let mut seen = HashSet::new();
                for element in elements {
                    let curve_id = reference(element)?;
                    if !seen.insert(curve_id) {
                        return Err("source curve set repeats a member".into());
                    }
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        result._members.entry(curve_id)
                    {
                        let member = curve_set_member(&records, curve_id)
                            .map_err(|error| format!("source curve #{curve_id}: {error}"))?;
                        if let CurveSetMember::Line(ref line) = member {
                            result._definitions.insert(
                                curve_id,
                                SourceLine {
                                    _basis_id: line._basis_id,
                                    _interval: line._interval,
                                    _sense_agreement: line._sense_agreement,
                                    endpoints: line.endpoints,
                                },
                            );
                        }
                        entry.insert(member);
                    }
                    ids.push(curve_id);
                }
                result._sets.insert(*set_id, ids);
            }
            let world = *placement * Matrix4::from_scale(factor);
            let owner = precision
                .iter()
                .find(|owner| owner.representation_id == *representation_id)
                .ok_or("wireframe representation precision is missing")?;
            let scale = placement.x.truncate().magnitude();
            let uncertainty = owner.uncertainty_mm().map(|bound| bound * scale);
            if uncertainty.is_some_and(|bound| !bound.is_finite()) {
                return Err("nonfinite placed wireframe declaration".into());
            }
            for curve_id in &result._sets[set_id] {
                match &result._members[curve_id] {
                    CurveSetMember::Line(line) => {
                        let endpoints = line.endpoints.map(|p| world.transform_point(p));
                        let rendered = render_segment(endpoints)?;
                        let index = result.occurrences.len();
                        result.occurrences.push(CurveOccurrence {
                            _curve_id: *curve_id,
                            _set_id: *set_id,
                            _representation_id: *representation_id,
                            _mm_per_unit: factor,
                            _placement: *placement,
                            _declared_uncertainty_mm: uncertainty,
                        });
                        result.segments.push(endpoints);
                        result.render_positions.extend(rendered);
                        result._segment_occurrences.push(index);
                    }
                    CurveSetMember::Point(point) => {
                        let placed = world.transform_point(*point);
                        if ![placed.x, placed.y, placed.z]
                            .iter()
                            .all(|v| v.is_finite() && (*v as f32).is_finite())
                        {
                            return Err("nonfinite placed source point coordinate".into());
                        }
                        result.points.push(placed);
                    }
                }
                result.retained_ids.insert(*curve_id);
            }
            result.retained_ids.insert(*set_id);
            result.retained_ids.insert(*representation_id);
        }
        if curve_sets.iter().any(|id| !result._sets.contains_key(id)) {
            return Err("unreferenced source curve set was not traversed".into());
        }
        Ok(result)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.occurrences.is_empty()
    }

    pub(super) fn retained_ids(&self) -> &HashSet<u64> {
        &self.retained_ids
    }

    pub(super) fn include_bounds(&self, bounds: &mut [[f64; 3]; 2]) {
        for point in self
            .segments
            .iter()
            .flatten()
            .chain(&self.points)
            .map(|p| [p.x, p.y, p.z])
            .chain(self.render_positions.iter().map(|p| p.map(f64::from)))
        {
            for axis in 0..3 {
                bounds[0][axis] = bounds[0][axis].min(point[axis]);
                bounds[1][axis] = bounds[1][axis].max(point[axis]);
            }
        }
    }
}

fn read_vec3(records: &SourceRecords<'_>, id: u64, kind: &str) -> Result<Vector3, String> {
    let values = record_parameters(named_record(records, id, kind)?, 2)?;
    let Parameter::List(values) = &values[1] else {
        return Err(format!("{kind} #{id} lacks values"));
    };
    let [x, y, z] = values.as_slice() else {
        return Err("invalid finite three-dimensional source LINE frame".into());
    };
    let value = |p: &Parameter| match p {
        Parameter::Real(v) => Ok(*v),
        Parameter::Integer(v) => Ok(*v as f64),
        _ => Err("invalid finite three-dimensional source LINE frame".to_string()),
    };
    let v = Vector3::new(value(x)?, value(y)?, value(z)?);
    if ![v.x, v.y, v.z].iter().all(|c| c.is_finite()) {
        return Err("invalid finite three-dimensional source LINE frame".into());
    }
    Ok(v)
}

/// ISO 10303-42 `geometric_curve_set` allows `point | curve` (`geometric_set_select`).
/// Validate `CARTESIAN_POINT` construction points (as emitted by FreeCAD/OCCT) and retain
/// them in bounds; extract finite `TRIMMED_CURVE` lines as wireframe occurrences.
fn curve_set_member(records: &SourceRecords<'_>, id: u64) -> Result<CurveSetMember, String> {
    let record = simple_record(records, id)?;
    if record.name == "CARTESIAN_POINT" {
        let v = read_vec3(records, id, "CARTESIAN_POINT")?;
        return Ok(CurveSetMember::Point(Point3::new(v.x, v.y, v.z)));
    }
    source_line(records, id).map(CurveSetMember::Line)
}

fn source_line(records: &SourceRecords<'_>, id: u64) -> Result<SourceLine, String> {
    let parameters = record_parameters(named_record(records, id, "TRIMMED_CURVE")?, 6)?;
    if !matches!(&parameters[0], Parameter::String(_))
        || !matches!(&parameters[5], Parameter::Enumeration(kind) if kind == "PARAMETER")
    {
        return Err("only authored finite PARAMETER line trims are supported".into());
    }
    let basis_id = reference(&parameters[1])?;
    let line = record_parameters(named_record(records, basis_id, "LINE")?, 3)?;
    let origin = read_vec3(records, reference(&line[1])?, "CARTESIAN_POINT")?;
    let vector_record =
        record_parameters(named_record(records, reference(&line[2])?, "VECTOR")?, 3)?;
    let direction = read_vec3(records, reference(&vector_record[1])?, "DIRECTION")?;
    let magnitude = match &vector_record[2] {
        Parameter::Real(v) => *v,
        Parameter::Integer(v) => *v as f64,
        _ => return Err("invalid finite three-dimensional source LINE frame".into()),
    };
    if !magnitude.is_finite() || magnitude <= 0. {
        return Err("invalid finite three-dimensional source LINE frame".into());
    }
    if !direction.magnitude2().is_finite() || direction.magnitude2() == 0. {
        return Err("invalid source LINE direction".into());
    }
    let vector = direction.normalize() * magnitude;
    let interval = (
        trim_parameter(records, &parameters[2])?,
        trim_parameter(records, &parameters[3])?,
    );
    if interval.0 >= interval.1 {
        return Err("source LINE trim interval must be finite and ordered".into());
    }
    let sense = match &parameters[4] {
        Parameter::Enumeration(value) if value == "T" => true,
        Parameter::Enumeration(value) if value == "F" => false,
        _ => return Err("invalid source curve sense agreement".into()),
    };
    let origin = Point3::new(origin.x, origin.y, origin.z);
    let mut endpoints = [origin + vector * interval.0, origin + vector * interval.1];
    if !sense {
        endpoints.swap(0, 1);
    }
    if endpoints
        .iter()
        .any(|p| !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite())
        || endpoints[0] == endpoints[1]
    {
        return Err("nonfinite or zero-extent source LINE trim".into());
    }
    Ok(SourceLine {
        _basis_id: basis_id,
        _interval: interval,
        _sense_agreement: sense,
        endpoints,
    })
}

fn render_segment(endpoints: [Point3; 2]) -> Result<[[f32; 3]; 2], String> {
    if endpoints.iter().any(|p| {
        [p.x, p.y, p.z].iter().any(|v| {
            !v.is_finite() || !(*v as f32).is_finite() || (v * 1e7).abs() >= i64::MAX as f64
        })
    }) {
        return Err("nonfinite or unsupported source line coordinate range".into());
    }
    let rendered = endpoints.map(|p| [p.x as f32, p.y as f32, p.z as f32]);
    let rendered_direction =
        Point3::from(rendered[1].map(f64::from)) - Point3::from(rendered[0].map(f64::from));
    if rendered_direction.dot(endpoints[1] - endpoints[0]) <= 0. {
        return Err("source line endpoints collapse or reverse at f32 render precision".into());
    }
    Ok(rendered)
}

/// ISO 10303-42 `trimming_select` is `SET [1:2]` containing `PARAMETER_VALUE`
/// and/or a `CARTESIAN_POINT` reference (FreeCAD/OCCT emits both).
fn trim_parameter(records: &SourceRecords<'_>, parameter: &Parameter) -> Result<f64, String> {
    let Parameter::List(selectors) = parameter else {
        return Err("source curve trim lacks a SET".into());
    };
    if selectors.is_empty() || selectors.len() > 2 {
        return Err("source curve requires one parameter trim selector".into());
    }
    let mut param_value = None;
    let mut saw_point = false;
    for selector in selectors {
        match selector {
            Parameter::Typed { keyword, parameter } if keyword == "PARAMETER_VALUE" => {
                if param_value.is_some() {
                    return Err("source curve repeats PARAMETER_VALUE trim selector".into());
                }
                let value = match parameter.as_ref() {
                    Parameter::Real(value) => *value,
                    Parameter::Integer(value) => *value as f64,
                    _ => return Err("source curve parameter is not numeric".into()),
                };
                if !value.is_finite() {
                    return Err("nonfinite source curve parameter".into());
                }
                param_value = Some(value);
            }
            Parameter::Ref(_) if !saw_point => {
                read_vec3(records, reference(selector)?, "CARTESIAN_POINT")?;
                saw_point = true;
            }
            _ => return Err("source curve trim is not PARAMETER_VALUE".into()),
        }
    }
    param_value.ok_or_else(|| "source curve trim is not PARAMETER_VALUE".into())
}
