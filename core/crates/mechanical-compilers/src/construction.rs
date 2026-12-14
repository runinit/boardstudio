//! Stage 4 & 5 finalization: preparation, DFM, part descriptors, and PCB mount requirements.

use crate::mechanical::dfm;
use crate::model::*;

pub(super) fn uses_sheet_bottom(config: &MechanicalConfiguration) -> bool {
    crate::mechanical::rules::uses_sheet_bottom(config)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn finalize_assembly(
    resolver: &mut crate::mechanical::types::MechanicalResolver<'_>,
    contours: &[Contour],
    compiled_pcb_requirements: &[crate::mechanical::joints::CompiledPcbRequirement],
    component_volumes: &[(String, CaseOpening)],
    auto_ports: &[crate::mechanical::ports::AutoPort],
    extra_ports: &[crate::mechanical::ports::AutoPort],
    retain_prepared: bool,
    now_ms: &dyn Fn() -> f64,
    timings: &mut crate::resolve::MechanicalStageTimings,
) -> Option<PreparedCaseAssemblyIR> {
    let (document, config) = (resolver.document, resolver.config);
    let mut mark = now_ms();
    let mut lap = || {
        let now = now_ms();
        let elapsed = (now - mark).max(0.0);
        mark = now;
        elapsed
    };
    // Stage 4: Single preparation, DFM screening, module case findings, and mechanical checks.
    let prepared = crate::case::prepare(&resolver.result.case);
    timings.finalize_case_preparation_ms = lap();
    let prepared = match prepared {
        Ok(prepared) => {
            crate::compilers::select_compiler(resolver.config).post_prepare_validate(
                resolver,
                component_volumes,
                &prepared,
            );
            timings.finalize_gasket_motion_ms = lap();
            let result = &mut resolver.result;
            let (dfm_findings, quick_fixes) = dfm::check_with_fixes(config, result, &prepared);
            result.diagnostics.extend(dfm_findings);
            result.dfm_quick_fixes = quick_fixes;
            // Wave 4 B3: independent prepared-stock USB passage proof. The
            // ops-level `port-stock-blocked` check trusts `PortCutout` tags;
            // this re-proves zero remaining stock from finished solids alone,
            // across skirts, seams, tongues, bezels, and inserts, at both
            // travel extremes. Moving board ports sweep travel into the corridor
            // once (`Plate`/`Foam` ride along, so they are excluded); fixed
            // daughterboard bays verify exact against fixed shells but check
            // moving `Plate`/`Foam` against the relative sweep (no
            // double-counted board travel, no enlarged fixed apertures). USB
            // blocks; non-USB keeps its legacy skip warnings from Stage 2.
            // Ports already blocked at Stage 2 (recess, missing wall,
            // obstruction, insert, ops-level stock) keep their root cause
            // without a duplicate.
            for (port, is_fixed) in auto_ports
                .iter()
                .map(|port| (port, false))
                .chain(extra_ports.iter().map(|port| (port, true)))
            {
                if port.cable.is_none() {
                    continue;
                }
                let already_blocked = result.diagnostics.iter().any(|finding| {
                    finding.id == format!("mechanical:usb-recess-blocked:{}", port.part_id)
                        || finding.id == format!("mechanical:usb-wall-blocked:{}", port.part_id)
                        || finding.id == format!("mechanical:usb-obstructed:{}", port.part_id)
                        || finding.id == format!("mechanical:port-stock-blocked:{}", port.part_id)
                        || config.attachments.port_inserts.iter().any(|insert| {
                            insert.port_id == port.part_id
                                && finding.id
                                    == format!("mechanical:port-insert-blocked:{}", insert.id)
                        })
                });
                if already_blocked {
                    continue;
                }
                // Fitted corridor: extend to the deepest finished wall (skirt
                // shrouds sit beyond the Stage 1 frame wall) so the skirt share
                // verifies against the same stock its cut crossed.
                let corridor =
                    crate::mechanical::ports::fitted_corridor_opening(&result.case.bodies, port);
                let clear = if is_fixed {
                    crate::case::readers::verify_prepared_fixed_corridor_clear(
                        &prepared,
                        &corridor,
                        crate::mechanical::datums::effective_gasket_travel(config),
                    )
                } else {
                    crate::case::readers::verify_prepared_corridor_clear(&prepared, &corridor)
                };
                if let Err(block) = clear {
                    let mut targets = vec![port.part_id.clone()];
                    if !block.body_id.is_empty() {
                        targets.push(block.body_id.clone());
                    }
                    result.diagnostics.push(Finding {
                        id: format!("mechanical:usb-prepared-stock-blocked:{}", port.part_id),
                        severity: Severity::Error,
                        scope: Scope::Case,
                        message: format!(
                            "USB-C port '{}' leaves prepared stock inside its cable corridor after compilation: {block} Re-cut the missing skirt, seam, tongue, bezel, or insert share so the boot seats.",
                            port.part_id,
                        ),
                        target_ids: targets,
                    });
                }
            }
            timings.finalize_manufacturing_checks_ms = lap();
            let (findings, markers) = crate::modules::case_findings(
                document,
                &config.board_id,
                &result.modules,
                &prepared,
            );
            result.generation_blocked |= !findings.is_empty();
            result.diagnostics.extend(findings);
            result.finding_markers.extend(markers);
            timings.finalize_module_findings_ms = lap();
            retain_prepared.then_some(prepared)
        }
        Err(message) => {
            let result = &mut resolver.result;
            result.generation_blocked = true;
            result.diagnostics.push(Finding {
                id: "mechanical:case-preparation".into(),
                severity: Severity::Error,
                scope: Scope::Case,
                message,
                target_ids: vec![],
            });
            None
        }
    };
    let result = &mut resolver.result;
    result.diagnostics.extend(crate::mechanical_checks::check(
        config,
        &result.plate_contours,
    ));
    result
        .diagnostics
        .extend(crate::mechanical_checks::check_specifications(
            config,
            &result.case,
        ));
    result
        .finding_markers
        .extend(crate::mechanical_checks::mount_finding_markers(
            config,
            &result.diagnostics,
        ));
    result.generation_blocked |= result
        .diagnostics
        .iter()
        .any(|d| d.severity == Severity::Error);
    timings.finalize_mechanical_checks_ms = lap();

    // Stage 5: Part descriptors (purely from BodyRole + CaseBody) and PCB mount requirements.
    result.part_descriptors = result
        .case
        .bodies
        .iter()
        .map(|case_ir| part_descriptor_for_body(case_ir, config))
        .collect();
    result.pcb_mount_requirements = crate::mechanical::clearance::reconcile_pcb_requirements(
        document,
        contours,
        config,
        compiled_pcb_requirements,
    );
    timings.finalize_descriptors_and_requirements_ms = lap();
    prepared.filter(|_| !result.generation_blocked)
}

fn part_descriptor_for_body(case_ir: &CaseIR, config: &MechanicalConfiguration) -> PartDescriptor {
    use boardstudio_model::mechanical::change::MechanicalDimension as D;
    let body = &case_ir.body;
    let role = body.role;
    let label = if !body.name.is_empty() && body.name != body.id {
        body.name.clone()
    } else if role == BodyRole::Foam {
        match body.explosion_group {
            Some(ExplosionGroup::Plate) => "Plate foam".to_string(),
            Some(ExplosionGroup::BottomShell) => "Bottom foam".to_string(),
            _ => role.default_label().to_string(),
        }
    } else {
        role.default_label().to_string()
    };
    let (z_min, z_max) = crate::mechanical::datums::body_z_span_or_zero(case_ir);
    let process_configurable = crate::mechanical::rules::is_mechanical_process_target(&body.id);
    let preset_configurable = process_configurable && !role.is_soft_element();
    let thickness_configurable =
        crate::mechanical::rules::has_configurable_process_thickness(&body.id);
    let push_field = |fields: &mut Vec<PartFieldDescriptor>,
                      field: D,
                      field_label: &str,
                      value: f64,
                      min: f64| {
        fields.push(PartFieldDescriptor {
            field,
            label: field_label.to_string(),
            value,
            min,
            max: None,
            step: 0.1,
            unit: "mm".to_string(),
        });
    };
    let mut editable_fields = Vec::new();
    match role {
        BodyRole::Plate => {
            push_field(
                &mut editable_fields,
                D::PlateThickness,
                "Plate thickness",
                config.plate_thickness,
                0.001,
            );
        }
        BodyRole::Foam => match body.explosion_group {
            Some(ExplosionGroup::Plate) => push_field(
                &mut editable_fields,
                D::PlateFoamThickness,
                "Plate foam",
                config.plate_foam_thickness,
                0.0,
            ),
            Some(ExplosionGroup::BottomShell) => push_field(
                &mut editable_fields,
                D::BottomFoamThickness,
                "Bottom foam",
                config.bottom_foam_thickness,
                0.0,
            ),
            _ => {}
        },
        BodyRole::BottomCase => {
            push_field(
                &mut editable_fields,
                D::BottomThickness,
                "Bottom thickness",
                config.bottom_thickness,
                0.001,
            );
            push_field(
                &mut editable_fields,
                D::WallThickness,
                "Wall thickness",
                config.wall_thickness,
                0.001,
            );
            push_field(
                &mut editable_fields,
                D::Clearance,
                "Clearance",
                config.clearance,
                0.0,
            );
        }
        BodyRole::TopCase => {
            push_field(
                &mut editable_fields,
                D::WallThickness,
                "Wall thickness",
                config.wall_thickness,
                0.001,
            );
            push_field(
                &mut editable_fields,
                D::Clearance,
                "Clearance",
                config.clearance,
                0.0,
            );
        }
        _ => {}
    }
    PartDescriptor {
        id: body.id.clone(),
        label,
        role,
        z_min,
        z_max,
        thickness: body.thickness,
        pose: body.pose,
        process_configurable,
        preset_configurable,
        thickness_configurable,
        editable_fields,
    }
}
