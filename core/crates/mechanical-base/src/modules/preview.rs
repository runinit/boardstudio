//! Presentation geometry uses the same resolved occupied solids as mechanical generation.
use super::*;
use crate::geometry2d::regular_polygon;

pub fn prepare_preview(
    doc: &ProjectDoc,
    board_id: &str,
    result: &mut ModuleResolution,
    top_z: f64,
) -> Result<(), String> {
    if !top_z.is_finite() {
        return Err("Module preview frame must be finite".into());
    }
    let host = doc
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .ok_or("Module preview host PCB is missing")?;
    let mut bodies = Vec::new();
    let mut source_unavailable = false;
    for module in &result.modules {
        source_unavailable |= module.gates.iter().any(|gate| {
            gate.output == HardwareOutput::Mechanical && gate.code == "board-source-profile"
        });
        for (index, solid) in module
            .board
            .iter()
            .chain(module.volumes.iter().map(|volume| &volume.geometry))
            .enumerate()
        {
            let is_board = index < module.board.len();
            if is_board && module.pcb_source.is_some() && index != 0 {
                continue;
            }
            let mut contours = if is_board && module.pcb_source.is_some() {
                module
                    .board
                    .iter()
                    .map(|board| Contour {
                        points: board.points.clone(),
                        hole: false,
                    })
                    .collect()
            } else {
                vec![Contour {
                    points: solid.points.clone(),
                    hole: false,
                }]
            };
            if is_board {
                // A module can contain multiple PCB islands. Clip its shared
                // drill set to the material represented by this preview body.
                for hole in &module.board_holes {
                    if contours
                        .iter()
                        .filter(|contour| !contour.hole)
                        .any(|contour| crate::geometry2d::overlaps(&contour.points, &hole.points))
                    {
                        contours = crate::geometry2d::subtract_polygon(&contours, &hole.points);
                    }
                }
            }
            let name = format!(
                "{} · {}",
                doc.module_definitions
                    .iter()
                    .find(|def| def.id == module.definition_id)
                    .map_or("Module", |def| def.name.as_str()),
                if is_board { "PCB" } else { "Assembly volume" }
            );
            let mut body_ir = crate::mechanical::profiles::plate_case_ir(
                doc.revision,
                format!("module-body/{}/{index}", module.id),
                name,
                board_id,
                Some(solid.z + top_z),
                solid.height,
                contours.clone(),
            );
            if is_board {
                if !module.round_drills.is_empty() {
                    body_ir.body.mounts = Some(module.round_drills.clone());
                }
                body_ir.body.pcb_source = module.pcb_source.clone();
            } else {
                // Assembly volumes are plain solids: carry them as `Extrude`
                // ops. PCB bodies stay legacy contour+mount bodies for the
                // exact-PCB path.
                push_preview_extrude(&mut body_ir);
            }
            if body_ir.body.pcb_source.is_none() {
                // Non-PCB bodies emit their extrusion as a BodyOp::Extrude.
                if let Err(message) =
                    crate::mechanical::shell_builder::ShellBuilder::rebuild_flat_extrudes(
                        &mut body_ir,
                        contours.clone(),
                    )
                {
                    return Err(message);
                }
            }
            bodies.push(body_ir);
        }
        let board_attached = doc
            .modules
            .iter()
            .find(|instance| instance.id == module.id)
            .is_some_and(|instance| instance.attachment == ModuleAttachment::Board);
        if board_attached {
            for support in &module.mount_supports {
                let outer_r = support.outer_diameter / 2.0;
                let hole_r = support.hole_diameter / 2.0;
                let mut standoff = crate::mechanical::profiles::plate_case_ir(
                    doc.revision,
                    format!("module-standoff/{}/{}", module.id, support.mount_id),
                    format!("{} · PCB standoff", module.id),
                    board_id,
                    Some(support.z + top_z),
                    support.height,
                    vec![
                        Contour {
                            points: regular_polygon(support.at, outer_r, outer_r, 48, true),
                            hole: false,
                        },
                        Contour {
                            points: regular_polygon(support.at, hole_r, hole_r, 48, false),
                            hole: true,
                        },
                    ],
                );
                push_preview_extrude(&mut standoff);
                bodies.push(standoff);
            }
        }
        for (index, model) in module.models.iter().enumerate() {
            result.model_placements.push(ModuleModelPlacement {
                id: format!("module-model/{}/{index}", module.id),
                asset_id: model.asset_id.clone(),
                matrix: model_matrix(module, model, host.thickness, top_z),
            });
        }
    }
    if source_unavailable {
        result.preview = None;
    } else if !bodies.is_empty() {
        let mut prepared = crate::case::prepare(&CaseAssemblyIR {
            revision: doc.revision,
            bodies,
        })?;
        // The current CAD reader needs polygon voids; exact PCB reads body source/mounts.
        // source_backed_preview_retains_legacy_voids_without_duplicate_mount_cuts pins both views.
        for body in &mut prepared.bodies {
            if body.body.pcb_source.is_some() {
                for region in &mut body.regions {
                    region.mounts.clear();
                }
            }
        }
        result.preview = Some(prepared)
    }
    Ok(())
}

/// Carry a non-PCB preview solid (assembly volume or standoff) as an `Extrude`
/// op over its settled contours so exact readers see stock ops.
fn push_preview_extrude(body_ir: &mut CaseIR) {
    let mut outer: Option<ExactRing> = None;
    let mut holes = Vec::new();
    for contour in &body_ir.contours {
        if contour.hole {
            holes.push(ExactRing::from_polygon(&contour.points));
        } else if outer.is_none() {
            outer = Some(ExactRing::from_polygon(&contour.points));
        }
    }
    let Some(outer) = outer else {
        return;
    };
    let z = body_ir.body.z.unwrap_or(0.0);
    let id = format!("preview-extrude:{}", body_ir.body.ops.len());
    body_ir.body.ops.push(BodyOp::Extrude {
        id,
        outer,
        holes,
        z_min: z,
        z_max: z + body_ir.body.thickness,
        semantic: None,
    });
}

fn model_matrix(
    module: &ResolvedModule,
    model: &PartModel,
    host_thickness: f64,
    top_z: f64,
) -> [f64; 16] {
    let point = |p: Vec3| {
        let mut p = Vec3 {
            x: p.x * model.scale.x,
            y: p.y * model.scale.y,
            z: p.z * model.scale.z,
        };
        let (s, c) = (-model.rotation.x).to_radians().sin_cos();
        p = Vec3 {
            x: p.x,
            y: p.y * c - p.z * s,
            z: p.y * s + p.z * c,
        };
        let (s, c) = (-model.rotation.y).to_radians().sin_cos();
        p = Vec3 {
            x: p.x * c + p.z * s,
            y: p.y,
            z: -p.x * s + p.z * c,
        };
        let (s, c) = (-model.rotation.z).to_radians().sin_cos();
        p = Vec3 {
            x: p.x * c - p.y * s,
            y: p.x * s + p.y * c,
            z: p.z,
        };
        p = Vec3 {
            x: p.x + model.offset.x,
            y: p.y + model.offset.y,
            z: p.z + model.offset.z,
        };
        if module.flipped {
            p.x = -p.x;
            p.z = -p.z
        }
        let (s, c) = module.rotation.to_radians().sin_cos();
        Vec3 {
            x: module.at.x + p.x * c - p.y * s,
            y: module.at.y + p.x * s + p.y * c,
            z: module.midplane_z - host_thickness / 2.0 + top_z + p.z,
        }
    };
    let origin = point(Vec3::default());
    let mut matrix = [0.0; 16];
    for (column, unit) in [
        Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
        Vec3 {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        },
        Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
    ]
    .into_iter()
    .enumerate()
    {
        let p = point(unit);
        matrix[column * 4] = p.x - origin.x;
        matrix[column * 4 + 1] = p.y - origin.y;
        matrix[column * 4 + 2] = p.z - origin.z;
    }
    matrix[12] = origin.x;
    matrix[13] = origin.y;
    matrix[14] = origin.z;
    matrix[15] = 1.0;
    matrix
}
