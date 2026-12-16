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
