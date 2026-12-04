use super::writer::{List, PREAMBLE, Ref, Writer, step_string};
use crate::model::{ExactModel, validate_pose};
use boardstudio_contracts::Pose3;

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
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::StepWriter);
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

impl Writer {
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
