use super::positive_finite;
use crate::compilers::shared::{CompileContext, CompiledEnclosure, push_issue};
use crate::mechanical::ports::{is_walled_enclosure_body, straddled_bodies};
use crate::mechanical::profiles::plate_case_ir;
use crate::model::{BodyRole, Severity};

pub(super) fn compile_port_inserts(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    if ctx.config.attachments.port_inserts.is_empty() {
        return;
    }
    let walled = out
        .bodies
        .iter()
        .filter(|body| is_walled_enclosure_body(body))
        .count();
    for spec in &ctx.config.attachments.port_inserts {
        if spec.id.trim().is_empty()
            || spec.port_id.trim().is_empty()
            || ![spec.width, spec.height, spec.depth]
                .iter()
                .all(|v| positive_finite(*v))
        {
            super::warn_invalid_spec(out, "port-insert-invalid", "Port insert", &spec.id);
            continue;
        }
        // An unsettled shell (empty contours, zero thickness) fails
        // `case::prepare`, so only allocate when Stage 3 can settle it: a
        // walled housing the referenced port crosses (single or seam-split;
        // both settle the plug through one unified path).
        if walled < 1 {
            push_issue(
                out,
                "port-insert-no-wall",
                Severity::Warning,
                &format!(
                    "Port insert {} reaches no walled enclosure body; it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        if ctx.config.architecture.is_gasket() {
            push_issue(
                out,
                "port-insert-gasket",
                Severity::Warning,
                &format!(
                    "Port insert {} requires a split seam-straddling port; gasket housings pre-distribute ports without splitting, so it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        let port = ctx
            .auto_openings
            .iter()
            .chain(out.extra_ports.iter())
            .find(|port| port.part_id == spec.port_id);
        let Some(port) = port else {
            push_issue(
                out,
                "port-insert-unknown-port",
                Severity::Warning,
                &format!(
                    "Port insert {} references unknown port {}; it was skipped.",
                    spec.id, spec.port_id
                ),
                vec![],
            );
            continue;
        };
        // Swept USB corridors (overmold + travel) straddle side panels too;
        // the Stage 3 settle cuts the through-aperture or marks a blank.
        // Single-body ports settle the same plug as seam splits.
        let straddles = !straddled_bodies(&out.bodies, port).is_empty();
        if !straddles {
            push_issue(
                out,
                "port-insert-no-wall-crossing",
                Severity::Warning,
                &format!(
                    "Port insert {} crosses no walled enclosure body; it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        // The id must match `ports::emit_port_insert`'s lookup exactly; Stage 3
        // settles the plug footprint, Z, and thickness from the straddled port.
        let mut shell = plate_case_ir(
            ctx.document.revision,
            spec.id.clone(),
            spec.id.clone(),
            ctx.config.board_id.clone(),
            None,
            0.0,
            Vec::new(),
        );
        shell.body.role = BodyRole::PortInsert;
        out.bodies.push(shell);
    }
}
