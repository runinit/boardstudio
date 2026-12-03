use crate::export::export_step;
use std::collections::{BTreeMap, BTreeSet};
use step_p21::ast::{EntityInstance, Exchange, Name, Parameter, Record};

pub(crate) struct StepRecords(BTreeMap<u64, Vec<Record>>);

impl StepRecords {
    pub(crate) fn parse(text: &str) -> Self {
        let exchange: Exchange = text.parse().expect("valid independent Part 21 parse");
        Self(
            exchange
                .data
                .into_iter()
                .flat_map(|section| section.entities)
                .map(|entity| match entity {
                    EntityInstance::Simple { id, record } => (id, vec![record]),
                    EntityInstance::Complex { id, subsuper } => (id, subsuper.0),
                })
                .collect(),
        )
    }

    pub(crate) fn named<'a>(
        &'a self,
        name: &'a str,
    ) -> impl Iterator<Item = (u64, &'a [Parameter])> {
        self.0.iter().filter_map(move |(&id, records)| {
            records
                .iter()
                .find(|record| record.name.as_str() == name)
                .map(|record| (id, list(&record.parameter)))
        })
    }

    pub(crate) fn args(&self, id: u64, name: &str) -> &[Parameter] {
        let record = self.0[&id]
            .iter()
            .find(|record| record.name.as_str() == name)
            .unwrap_or_else(|| panic!("required {name} at #{id}"));
        list(&record.parameter)
    }

    pub(crate) fn xyz(&self, id: u64, name: &str) -> [f64; 3] {
        let coordinates = list(&self.args(id, name)[1]);
        assert_eq!(coordinates.len(), 3);
        std::array::from_fn(|axis| num(&coordinates[axis]))
    }
}

pub(crate) fn list(p: &Parameter) -> &[Parameter] {
    match p {
        Parameter::List(p) => p,
        _ => panic!("expected Part 21 list"),
    }
}

pub(crate) fn id(p: &Parameter) -> u64 {
    match p {
        Parameter::Ref(Name::Entity(id)) => *id,
        _ => panic!("expected Part 21 reference"),
    }
}

pub(crate) fn num(p: &Parameter) -> f64 {
    match p {
        Parameter::Real(v) => *v,
        Parameter::Integer(v) => *v as f64,
        _ => panic!("expected Part 21 number"),
    }
}

pub(crate) fn step_text(model: &crate::profile::ExactModel) -> String {
    String::from_utf8(export_step(model).expect("exact STEP export")).unwrap()
}

pub(crate) fn assert_step_round_trip(
    text: &str,
    bounds: [[f64; 3]; 2],
    faces: usize,
) -> crate::step::ImportedStep {
    let imported =
        crate::step::import_step(text.as_bytes().to_vec()).expect("generated STEP round-trip");
    assert_eq!(imported.solid_count(), 1);
    assert_eq!(imported.occurrence_count(), 1);
    assert_eq!(imported.source_faces().len(), faces);
    assert_eq!(imported.face_occurrences().len(), faces);
    assert_eq!(
        imported
            .triangle_faces()
            .iter()
            .collect::<BTreeSet<_>>()
            .len(),
        faces,
    );
    assert!(imported.accuracy().bounds_from_source_geometry);
    for (actual, expected) in imported
        .bounds()
        .into_iter()
        .flatten()
        .zip(bounds.into_iter().flatten())
    {
        assert!(
            (actual - expected).abs() < 1.0e-6,
            "bound {actual} != {expected}"
        );
    }
    imported
}

// The independent direct-solid oracle measures the actual child records in isolation.
// Assembly placement is authenticated separately by importing the original STEP.
pub(super) fn assembly_child_geometry(text: &str) -> String {
    let records = StepRecords::parse(text);
    let mut removed: BTreeSet<_> = [
        "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION",
        "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION",
        "ITEM_DEFINED_TRANSFORMATION",
        "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
    ]
    .into_iter()
    .flat_map(|name| records.named(name).map(|(entity, _)| entity))
    .collect();
    for (shape, args) in records.named("PRODUCT_DEFINITION_SHAPE") {
        if removed.contains(&id(&args[2])) {
            removed.insert(shape);
        }
    }
    for (assembly_rep, _) in records.named("SHAPE_REPRESENTATION") {
        let (sdr, args) = records
            .named("SHAPE_DEFINITION_REPRESENTATION")
            .find(|(_, args)| id(&args[1]) == assembly_rep)
            .unwrap();
        let shape = id(&args[0]);
        let definition = id(&records.args(shape, "PRODUCT_DEFINITION_SHAPE")[2]);
        let formation = id(&records.args(definition, "PRODUCT_DEFINITION")[2]);
        let product = id(&records.args(formation, "PRODUCT_DEFINITION_FORMATION")[2]);
        removed.extend([assembly_rep, sdr, shape, definition, formation, product]);
    }
    text.split_inclusive('\n')
        .filter(|line| {
            !line
                .strip_prefix('#')
                .and_then(|line| line.split_once(" = "))
                .and_then(|(id, _)| id.parse::<u64>().ok())
                .is_some_and(|id| removed.contains(&id))
        })
        .collect()
}

pub(super) fn map_points(step: &str, transform: impl Fn([f64; 3]) -> [f64; 3]) -> String {
    const OPEN: &str = "CARTESIAN_POINT(";
    let mut changed = 0;
    let result = step
        .lines()
        .map(|line| {
            let Some(args) = line.find(OPEN).map(|i| i + OPEN.len()) else {
                return line.to_owned();
            };
            let start = line[args..].find('(').unwrap() + args + 1;
            let end = line[start..].find(')').unwrap() + start;
            let coordinates = line[start..end]
                .split(',')
                .map(|s| s.trim().parse::<f64>().unwrap())
                .collect::<Vec<_>>();
            if coordinates.len() != 3 {
                return line.to_owned();
            }
            changed += 1;
            let [x, y, z] = transform(coordinates.try_into().unwrap());
            format!(
                "{}{x:.17E},{y:.17E},{z:.17E}{}",
                &line[..start],
                &line[end..]
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    assert!(changed > 0, "control must actually rewrite geometry");
    result
}

pub(super) fn edit_record(step: &str, entity: u64, from: &str, to: &str) -> String {
    let prefix = format!("#{entity} = ");
    let record = step.lines().find(|line| line.starts_with(&prefix)).unwrap();
    assert!(record.contains(from), "control must edit {record}");
    step.replacen(record, &record.replacen(from, to, 1), 1)
}

pub(super) fn replace_record(step: &str, entity: u64, contents: &str) -> String {
    let prefix = format!("#{entity} = ");
    let old = step
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap();
    assert_ne!(old, contents);
    edit_record(step, entity, old, contents)
}
