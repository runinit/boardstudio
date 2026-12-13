//! Two-piece shell builders: staged precision/lip bodies and the plain
//! bottom-tub-plus-bezel shells.

use super::super::mounts;
use super::super::shared::{
    CompileContext, PlateMount, ShellSpec, bottom_shell, flat_shell, lid_shell,
};
use super::profile::require_land;
use crate::model::*;
use boardstudio_core_mechanical_base::mechanical::shell_builder::ShellBuilder;

/// Shell dimensions shared by the staged (precision/lip) and simple
/// two-piece shell builders.
pub(super) struct ShellParams {
    pub mode: PlateMount,
    pub seam: f64,
    pub top_z: f64,
    pub wall: f64,
    /// Bottom wall band from the floor to the seam.
    pub wall_height: f64,
    /// Bottom cavity corner radius.
    pub radius: Option<f64>,
    pub top_thickness: f64,
    /// Lower skirt below the plate top, when the bezel rises above the plate.
    pub skirt_height: Option<f64>,
    pub top_radius: Option<f64>,
}

/// Extrude each outer ring of `contours` (with its holes) over `[z_min, z_max]`
/// as `{id}:{i}`; empty for an empty band.
pub(super) fn band_extrusions(
    contours: &[Contour],
    id: &str,
    z_min: f64,
    z_max: f64,
) -> Result<Vec<BodyOp>, String> {
    if z_max <= z_min {
        return Ok(Vec::new());
    }
    Ok(crate::case::group_outer_and_holes(contours, id)?
        .into_iter()
        .enumerate()
        .map(|(i, (outer, holes))| BodyOp::Extrude {
            id: format!("{id}:{i}"),
            outer: ExactRing::from_polygon(&outer),
            holes: holes
                .iter()
                .map(|hole| ExactRing::from_polygon(hole))
                .collect(),
            z_min,
            z_max,
            semantic: None,
        })
        .collect())
}

/// A housing body built by [`ShellBuilder`] around bespoke staged `ops`.
#[allow(clippy::too_many_arguments)]
pub(super) fn shell_body(
    ctx: &CompileContext<'_>,
    (id, name, role): (&str, &str, BodyRole),
    z: f64,
    thickness: f64,
    wall_height: Option<f64>,
    wall_thickness: f64,
    contours: Vec<Contour>,
    ops: Vec<BodyOp>,
) -> CaseIR {
    let mut body = ShellBuilder::multi_band_shell(
        ctx.document.revision,
        id,
        name,
        ctx.config.board_id.clone(),
        role,
        z,
        thickness,
        wall_height,
        Some(wall_thickness),
        contours,
    )
    .build();
    body.body.ops = ops;
    body
}

/// Bottom tub and top bezel for the plain two-piece shell (no precision
/// lands, no alignment lip): a walled tub plus a flat bezel, or a lid whose
/// lower skirt reaches up to the plate top.
pub(super) fn simple_shells(
    ctx: &CompileContext<'_>,
    p: &ShellParams,
    outer: &[Contour],
    top_profile: Vec<Contour>,
    diagnostics: &mut Vec<Finding>,
) -> Result<(CaseIR, CaseIR), String> {
    let d = ctx.datums;
    let mut bottom = bottom_shell(
        ctx,
        ShellSpec {
            id: "bottom",
            name: "Bottom case",
            role: BodyRole::BottomCase,
            z: d.bottom_z,
            thickness: d.bottom_thickness,
            wall_height: p.wall_height,
            wall_thickness: p.wall,
            radius: p.radius,
            contours: outer.to_vec(),
        },
        diagnostics,
    )?;
    bottom.body.wall_height = Some(p.wall_height);
    let mut top = match p.skirt_height {
        Some(skirt) => lid_shell(
            ctx,
            ShellSpec {
                id: "top-case",
                name: "Top case",
                role: BodyRole::TopCase,
                z: p.seam,
                thickness: p.top_thickness,
                wall_height: skirt,
                wall_thickness: p.wall,
                radius: p.top_radius,
                contours: top_profile,
            },
        )?,
        None => flat_shell(
            ctx,
            "top-case",
            "Top case",
            BodyRole::TopCase,
            p.seam,
            p.top_thickness,
            top_profile,
        )?,
    };
    top.body.wall_thickness = Some(p.wall);
    Ok((bottom, top))
}

pub(super) fn add_blind_closure_seats(
    ctx: &CompileContext<'_>,
    top: &mut CaseIR,
    closures: &[Mount],
    seam: f64,
    seat_depth: f64,
) -> Result<(), (&'static str, String)> {
    require_land(
        closures.is_empty() || mounts::can_receive_blind_screw(ctx.config, "top-case"),
        "blind-receiver",
        || "Select a solid upper-shell process for the blind closure receivers.",
    )?;
    for mount in closures {
        let (semantic, hardware) =
            mounts::receiver_hardware(ctx.config, "top-case", mount.hole_diameter, 0.0, seat_depth);
        if seat_depth < hardware.thread_diameter * 0.75 {
            return Err((
                "blind-receiver",
                "The bezel needs more stock above the seam for blind closure screws.".into(),
            ));
        }
        let ops = &mut top.body.ops;
        ops.push(BodyOp::SubtractCylinder {
            id: format!("seat:{}:{}", mount.id, ops.len()),
            at: mount.at,
            radius: hardware.pilot_diameter / 2.0,
            z_min: seam,
            z_max: seam + seat_depth,
            semantic: Some(semantic),
        });
    }
    Ok(())
}
