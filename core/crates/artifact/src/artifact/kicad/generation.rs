//! Renders the generator jobs of an export plan in process: net allocation,
//! model-path rewriting, arc upgrades and the split into footprints and board
//! objects, which the page used to delegate to a worker.
use boardstudio_footprints::Expr;
use boardstudio_footprints::bundled;
use boardstudio_footprints::export::export_forms;
use boardstudio_footprints::models::{model_bindings, preview_model_paths};
use boardstudio_footprints::nets::{NetAllocator, NetIndexer};
use boardstudio_footprints::sexpr::serialize;
use boardstudio_footprints::types::{GeneratorRef, PartRef};

use super::*;
use crate::generators::convert;

fn generator_error(error: boardstudio_footprints::GeneratorError) -> ArtifactError {
    validation(error.message())
}

fn conversion(error: String) -> ArtifactError {
    ArtifactError::new(ArtifactErrorCode::Internal, error)
}

/// One result per job, in plan order. Each result carries the net table as it
/// stood after that job, which `finish` checks against the previous one.
pub(super) fn render_jobs(plan: &ExportPlan) -> Result<Vec<RenderedJob>, ArtifactError> {
    let mut nets = NetAllocator::new(&plan.reserved_nets, plan.next_net_index);
    let mut results = Vec::with_capacity(plan.jobs.len());
    // `convert` is a pure serde round-trip, so jobs sharing a definition
    // (625 switches, 1 switch generator) share one converted `GeneratorRef`.
    // Rendered *forms* cannot be shared: every part bakes its unique
    // reference, part id and pose into the output.
    let mut generators: HashMap<&str, std::rc::Rc<GeneratorRef>> = HashMap::new();
    for job in &plan.jobs {
        let generator = match generators.get(job.definition.id.as_str()) {
            Some(cached) => std::rc::Rc::clone(cached),
            None => {
                let converted: GeneratorRef = convert(
                    job.definition
                        .generator
                        .as_ref()
                        .ok_or_else(|| validation("Generator job has no generator"))?,
                )
                .map_err(conversion)?;
                let shared = std::rc::Rc::new(converted);
                generators.insert(job.definition.id.as_str(), std::rc::Rc::clone(&shared));
                shared
            }
        };
        let part: PartRef = convert(&job.part).map_err(conversion)?;
        let mut forms = bundled()
            .render(
                &job.definition.id,
                &generator,
                Some(&part),
                &mut nets as &mut dyn NetIndexer,
            )
            .map_err(generator_error)?;
        if matches!(
            generator.source.as_str(),
            "ceoloide/mcu_nice_nano" | "ceoloide/mcu_supermini_nrf52840"
        ) && job.definition.models.is_none()
            && job
                .part
                .generator_parameter(&job.definition, "mcu_3dmodel_xyz_offset")
                .is_none_or(|v| v.is_null())
            && let ExportTarget::Board { board_id } = &plan.target
        {
            let doc = &plan.captured_document;
            let board = doc
                .boards
                .iter()
                .find(|b| &b.id == board_id)
                .ok_or_else(|| validation("Missing MCU board"))?;
            let definitions = doc.definitions.iter().map(|d| (d.id.as_str(), d)).collect();
            let mount = socket_hardware::resolve_mount(
                doc,
                board,
                &job.part,
                &job.definition,
                &definitions,
            )?;
            let back = job.part.side == Side::Back;
            let face_back = mount.mounting_face()
                == boardstudio_core_mechanical_base::mechanical::keepouts::Band::PcbBottom;
            let lift = if back == face_back {
                mount.board_offset_mm()
            } else {
                -mount.board_offset_mm()
            };
            lift_default_mcu_model(&mut forms, lift)?;
        }
        let bindings = model_bindings(&forms).map_err(generator_error)?;
        let paths = preview_model_paths(&bindings, &plan.model_paths).map_err(generator_error)?;
        results.push(RenderedJob {
            snapshot_token: plan.snapshot_token.clone(),
            revision: plan.revision,
            job_id: job.job_id.clone(),
            source: generated_source(forms, &paths)?,
            nets: nets.snapshot(),
        });
    }
    Ok(results)
}

fn generated_source(
    forms: Vec<Expr>,
    paths: &BTreeMap<String, String>,
) -> Result<String, ArtifactError> {
    let exported = export_forms(forms, paths).map_err(generator_error)?;
    let mut sources = Vec::new();
    for form in exported.footprints.into_iter().chain(exported.objects) {
        let text = serialize(&form);
        // Only arc-bearing forms need Core's source-span pass. Finish still
        // validates every generated form, including those skipped here.
        sources.push(if has_arc(&form) {
            source::upgrade_legacy_arcs(&text)?
        } else {
            text
        });
    }
    Ok(sources.join("\n"))
}

fn has_arc(form: &Expr) -> bool {
    let Expr::List(items) = form else {
        return false;
    };
    // Like Core's sexpr::head, accept both bare and quoted heads.
    matches!(
        items.first().map(Expr::value),
        Some(Ok("fp_arc" | "gr_arc"))
    ) || items.iter().any(has_arc)
}

// Both MCU generators emit one controller model. Keep its authored origin,
// rotations and layer flip, applying only the additional seating distance.
fn lift_default_mcu_model(forms: &mut [Expr], lift: f64) -> Result<(), ArtifactError> {
    if lift == 0.0 {
        return Ok(());
    }
    fn child_mut<'a>(items: &'a mut [Expr], name: &str) -> Option<&'a mut Vec<Expr>> {
        items.iter_mut().find_map(|item| match item {
            Expr::List(nodes) if matches!(nodes.first(), Some(Expr::Atom(head)) if head == name) => Some(nodes),
            _ => None,
        })
    }
    for form in forms {
        let Expr::List(nodes) = form else { continue };
        let Some(model) = child_mut(nodes, "model") else {
            continue;
        };
        let Some(Expr::Atom(z)) = child_mut(model, "offset")
            .and_then(|offset| child_mut(offset, "xyz"))
            .and_then(|xyz| xyz.get_mut(3))
        else {
            return Err(validation("Generated MCU model has no Z offset"));
        };
        *z = num(z
            .parse::<f64>()
            .map_err(|_| validation("Invalid MCU model Z offset"))?
            + lift)?;
    }
    Ok(())
}

/// Prepare, render and assemble a board preview in one step.
pub fn preview(request: PrepareExportRequest) -> Result<PcbPreview, ArtifactError> {
    let plan = planning::prepare_preview(request)?;
    let results = render_jobs(&plan)?;
    output::finish_preview_trusted(FinishExportRequest { plan, results })
}

/// Prepare, render and assemble KiCad files in one step.
pub fn export(request: PrepareExportRequest) -> Result<ExportArtifact, ArtifactError> {
    let plan = planning::prepare_export(request)?;
    let results = render_jobs(&plan)?;
    output::finish_export_trusted(FinishExportRequest { plan, results })
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_footprints::sexpr::parse_forms;

    #[test]
    fn bundled_controller_preview_seats_model_without_changing_copper() {
        use serde_json::json;
        let catalogue = crate::generators::catalogue().unwrap();
        for source in ["ceoloide/mcu_nice_nano", "ceoloide/mcu_supermini_nrf52840"] {
            let mut doc = ProjectDoc::empty("assembly", "Assembly");
            let definition = catalogue
                .iter()
                .find(|d| d.id == format!("generator:{source}"))
                .unwrap();
            doc.definitions.push(definition.clone());
            doc.parts.push(
                serde_json::from_value(json!({
                    "id":"mcu","definitionId":definition.id,"reference":"U1","side":"front",
                    "pose":{"at":{"x":30.0,"y":25.0},"rotation":0.0}
                }))
                .unwrap(),
            );
            doc.boards.push(
                serde_json::from_value(json!({
                    "id":"board","name":"Board","outlineIds":[],"partIds":["mcu"],
                    "netIds":[],"thickness":1.6,"traces":[],"vias":[]
                }))
                .unwrap(),
            );
            let render = |document: &ProjectDoc| {
                preview(PrepareExportRequest {
                    snapshot_token: "assembly".into(),
                    expected_revision: document.revision,
                    document: document.clone(),
                    target: ExportTarget::Board {
                        board_id: "board".into(),
                    },
                    contours: vec![Contour {
                        hole: false,
                        points: [(0., 0.), (60., 0.), (60., 50.), (0., 50.)]
                            .map(|(x, y)| Vec2 { x, y })
                            .to_vec(),
                    }],
                    // The runtime supplies these manifest paths to preview jobs.
                    model_paths: ["infused-kim/Nice_Nano_V2.step", "tsuki/nrf52840.step"]
                        .map(|path| {
                            (
                                format!("bundled-model:{path}"),
                                format!("models/boardstudio/{path}"),
                            )
                        })
                        .into(),
                })
                .unwrap()
            };
            doc.parts[0].set_socket_kind(Some(SocketKind::Direct));
            let direct = render(&doc);
            doc.parts[0].set_socket_kind(Some(SocketKind::Assembly {
                pcb: PcbSocketPreset::MillMax315,
                mcu_pin: McuPinPreset::MachinedRoundPin,
            }));
            let raised = render(&doc);
            assert_eq!(direct.models.len(), 1, "{source}");
            assert!(raised.models.len() >= 5, "{source}");
            let controller = raised
                .models
                .iter()
                .find(|m| m.path == direct.models[0].path)
                .unwrap();
            assert!(
                (controller.offset.z - direct.models[0].offset.z - 2.41).abs() < 1e-6,
                "{source}"
            );
            assert_eq!(direct.holes, raised.holes);
            assert_eq!(direct.surfaces, raised.surfaces);
            doc.parts[0].generator_parameters = Some(BTreeMap::from([(
                "mcu_3dmodel_xyz_offset".into(),
                json!([1, 2, 3]),
            )]));
            let custom = render(&doc);
            assert_eq!(
                custom
                    .models
                    .iter()
                    .find(|m| m.path == controller.path)
                    .unwrap()
                    .offset
                    .z,
                3.0
            );
        }
    }

    #[test]
    fn seating_preserves_generated_origin_and_layer_direction() {
        for (origin, lift, expected) in [(1.6, 2.41, 4.01), (-3.2, -4.5, -7.7), (0.0, 0.0, 0.0)] {
            let mut forms = parse_forms(&format!(
                "(footprint mcu (model test (offset (xyz 1 2 {origin})) (rotate (xyz 0 180 0))))"
            ))
            .unwrap();
            lift_default_mcu_model(&mut forms, lift).unwrap();
            let model = &model_bindings(&forms).unwrap()[0];
            assert_eq!(
                model.offset,
                Vec3 {
                    x: 1.0,
                    // Model bindings convert KiCad Y-down to board Y-up.
                    y: -2.0,
                    z: expected
                }
            );
            assert_eq!(model.rotation.y, 180.0);
        }
    }

    #[test]
    fn generated_arcs_follow_their_forms_through_export() {
        let render = |text| generated_source(parse_forms(text).unwrap(), &BTreeMap::new());
        let label = r#"(gr_text "a\"b(fp_arc (gr_arc")"#;
        let legacy = "(start 0 0) (end 1 0) (angle 180)";
        let upgraded = "(start 1 0) (mid 0 1) (end -1 0) ";
        let modern = "(footprint b (fp_arc (start 2 0) (mid 0 2) (end -2 0)))";
        assert!(has_arc(&parse_forms(modern).unwrap()[0]));
        let input = format!(
            r#"{label} (module a (group ( "fp\u005farc" {legacy}))) ( gr_arc {legacy}) {modern}"#
        );
        assert_eq!(
            render(&input).unwrap(),
            format!(
                "(footprint a (group (\"fp_arc\" {upgraded})))\n{modern}\n{label}\n(gr_arc {upgraded})"
            )
        );
        let error = render(r#"("gr_arc" (start 0 0) (end 1 0) (angle bad))"#).unwrap_err();
        assert_eq!(error.code, ArtifactErrorCode::ParseError);
    }

    #[test]
    fn skipped_forms_round_trip_through_upgrade_byte_identical() {
        for form in [
            "(footprint \"x\" (layer \"F.Cu\") (pad \"1\" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers \"*.Cu\" \"*.Mask\")))",
            "(footprint \"(fp_arc\" (layer \"F.Cu\"))",
            "(segment (start 0 0) (end 1 0) (width 0.2) (layer \"F.Cu\") (net 1))",
            "(gr_text \"(gr_arc\" (at 0 0) (layer \"F.SilkS\"))",
            r#"(footprint "a\"b(fp_arc" (fp_arcx) (FP_ARC) (gr_ar) ("pad" "1") (property "fp_arc"))"#,
        ] {
            let forms = parse_forms(form).unwrap();
            assert!(!has_arc(&forms[0]), "{form}");
            assert_eq!(source::upgrade_legacy_arcs(form).unwrap(), form);
            assert_eq!(generated_source(forms, &BTreeMap::new()).unwrap(), form);
        }
    }
}
