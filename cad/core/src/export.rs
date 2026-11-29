use crate::{ExactModel, profile::validate_pose};
use boardstudio_contracts::Pose3;
use std::fmt::{self, Display, Write};

mod generated;
mod geometry;
mod stl;

pub use stl::{export_stl, export_stl_with_report};

/// One prepared body's identity and exact geometry in its local frame.
pub struct StepBody<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub model: &'a ExactModel,
}

/// Writes every exact solid, in model order, to a millimetre STEP file.
pub fn export_step(model: &ExactModel) -> Result<Vec<u8>, String> {
    export_step_bodies(&[StepBody {
        id: "body",
        name: "Body",
        model,
    }])
}

/// Writes one STEP product per body and records body placements as assembly occurrences.
pub fn export_step_bodies(bodies: &[StepBody<'_>]) -> Result<Vec<u8>, String> {
    if bodies.is_empty() || bodies.iter().any(|body| body.model.is_empty()) {
        return Err("STEP export requires at least one exact solid per body".into());
    }

    // Region topology is shared by every shell of the region; count it once per region.
    let estimated_entities: usize = bodies
        .iter()
        .flat_map(|body| &body.model.regions)
        .map(|region| {
            region.topology.edges.len() * 6
                + region
                    .shells
                    .iter()
                    .map(|shell| shell.len() * 8)
                    .sum::<usize>()
        })
        .sum();
    let reservation = (PREAMBLE.len() + estimated_entities * 64 + 32).min(32 * 1024 * 1024);
    let mut text = String::with_capacity(reservation);
    text.push_str(PREAMBLE);
    let mut step = Writer { text, next: 10 };
    // Keep existing single-body STEP fixtures byte-for-byte stable.
    if let [body] = bodies
        && body.model.pose().is_identity()
    {
        step.body(body, None, Ref(2))?;
    } else {
        step.assembly(bodies)?;
    }
    step.text.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok(step.text.into_bytes())
}

// A fixed timestamp keeps identical geometry and product identities byte-for-byte reproducible.
const PREAMBLE: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('BoardStudio exact geometry'), '2;1');
FILE_NAME('', '1970-01-01T00:00:00', (''), (''), 'BoardStudio', 'BoardStudio', '');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
#1 = APPLICATION_CONTEXT('core data for automotive mechanical design processes');
#2 = (GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#6)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3, #4, #5)) REPRESENTATION_CONTEXT('', '3D'));
#3 = (LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#4 = (NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#5 = (NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());
#6 = UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6), #3, 'distance_accuracy_value', '');
#7 = APPLICATION_PROTOCOL_DEFINITION('international standard', 'automotive_design', 2000, #1);
#8 = PRODUCT_CONTEXT('', #1, 'mechanical');
#9 = PRODUCT_DEFINITION_CONTEXT('part definition', #1, 'design');
";

type StepResult<T> = Result<T, &'static str>;

struct Writer {
    text: String,
    next: usize,
}

impl Writer {
    fn entity(&mut self, record: fmt::Arguments<'_>) -> Ref {
        let id = self.next;
        self.next += 1;
        // String writes are infallible for these validated record formatters.
        let _ = writeln!(self.text, "#{id} = {record};");
        Ref(id)
    }

    fn product(&mut self, id: &str, name: &str) -> (Ref, Ref) {
        let id = step_string(id);
        let name = step_string(name);
        let product = self.entity(format_args!("PRODUCT('{id}', '{name}', '', (#8))"));
        let formation = self.entity(format_args!(
            "PRODUCT_DEFINITION_FORMATION('', '', {product})"
        ));
        let definition = self.entity(format_args!(
            "PRODUCT_DEFINITION('design', '', {formation}, #9)"
        ));
        let shape = self.entity(format_args!(
            "PRODUCT_DEFINITION_SHAPE('', '', {definition})"
        ));
        (definition, shape)
    }

    fn body(
        &mut self,
        body: &StepBody<'_>,
        local: Option<Ref>,
        context: Ref,
    ) -> Result<(Ref, Ref), String> {
        let (definition, shape) = self.product(body.id, body.name);
        let mut items: Vec<_> = local.into_iter().collect();
        for (index, (topology, shell)) in body.model.shells().enumerate() {
            let solid = self
                .generated_solid(topology, shell)
                .map_err(|error| format!("STEP body '{}', shell {index}: {error}", body.id))?;
            items.push(solid);
        }
        let representation = self.entity(format_args!(
            "ADVANCED_BREP_SHAPE_REPRESENTATION('', {}, {context})",
            List(&items)
        ));
        self.entity(format_args!(
            "SHAPE_DEFINITION_REPRESENTATION({shape}, {representation})"
        ));
        Ok((definition, representation))
    }

    fn assembly(&mut self, bodies: &[StepBody<'_>]) -> Result<(), String> {
        for body in bodies {
            validate_pose(body.model.pose())
                .map_err(|error| format!("STEP body '{}': {error}", body.id))?;
        }

        let (assembly, shape) = self.product("assembly", "BoardStudio Assembly");
        let mut frames = Vec::with_capacity(bodies.len() + 1);
        frames.push(self.pose_placement(Pose3::IDENTITY)?);
        for body in bodies {
            frames.push(self.pose_placement(body.model.pose())?);
        }
        let assembly_rep = self.entity(format_args!(
            "SHAPE_REPRESENTATION('', {}, #2)",
            List(&frames)
        ));
        self.entity(format_args!(
            "SHAPE_DEFINITION_REPRESENTATION({shape}, {assembly_rep})"
        ));

        for (body, placed) in bodies.iter().zip(frames.into_iter().skip(1)) {
            let local = self.pose_placement(Pose3::IDENTITY)?;
            // STEP requires distinct contexts for the two representations in a transformation.
            let context = self.entity(format_args!(
                "(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#6)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3, #4, #5)) REPRESENTATION_CONTEXT('', '3D'))"
            ));
            let (child, child_rep) = self.body(body, Some(local), context)?;
            // rep_1 owns the local frame and rep_2 owns the placed frame.
            // Import composes the placed frame with the inverse local frame.
            let transform = self.entity(format_args!(
                "ITEM_DEFINED_TRANSFORMATION('', '', {local}, {placed})"
            ));
            let id = step_string(body.id);
            let name = step_string(body.name);
            let usage = self.entity(format_args!(
                "NEXT_ASSEMBLY_USAGE_OCCURRENCE('{id}', '{name}', '', {assembly}, {child}, $)"
            ));
            let usage_shape =
                self.entity(format_args!("PRODUCT_DEFINITION_SHAPE('', '', {usage})"));
            let relation = self.entity(format_args!(
                "(REPRESENTATION_RELATIONSHIP('', '', {child_rep}, {assembly_rep}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION({transform}) SHAPE_REPRESENTATION_RELATIONSHIP())"
            ));
            self.entity(format_args!(
                "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION({relation}, {usage_shape})"
            ));
        }
        Ok(())
    }
}

fn logical(value: bool) -> &'static str {
    if value { ".T." } else { ".F." }
}

#[derive(Clone, Copy)]
struct Ref(usize);

impl Display for Ref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

struct List<'a, T>(&'a [T]);

impl<T: Display> Display for List<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(")?;
        for (index, item) in self.0.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            item.fmt(f)?;
        }
        f.write_str(")")
    }
}

// Part 21 string escaping preserves caller identity in the product records.
fn step_string(value: &str) -> String {
    let mut encoded = String::new();
    for c in value.chars() {
        match c {
            '\'' => encoded.push_str("''"),
            '\\' => encoded.push_str("\\\\"),
            ' '..='~' => encoded.push(c),
            _ if c.is_ascii() => encoded.push_str(&format!("\\X\\{:02X}", c as u32)),
            _ => encoded.push_str(&format!("\\X4\\{:08X}\\X0\\", c as u32)),
        }
    }
    encoded
}
