//! Renders the generator jobs of an export plan in process: net allocation,
//! model-path rewriting, arc upgrades and the split into footprints and board
//! objects, which the page used to delegate to a worker.
use boardstudio_footprints::Expr;
use boardstudio_footprints::bundled;
use boardstudio_footprints::export::export_forms;
use boardstudio_footprints::models::{model_bindings, preview_model_paths};
use boardstudio_footprints::nets::{NetAllocator, NetIndexer};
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
        let exported = export_forms(forms, &paths).map_err(generator_error)?;
        let mut sources = Vec::new();
        for form in exported.footprints.iter().chain(&exported.objects) {
            // Arc-free forms round-trip through the upgrade byte-identical;
            // only forms that can hold an arc node pay for the parse.
            // Malformed arc-free output still fails downstream in
            // `validate_generated_forms` with the same `ParseError` code.
            if needs_arc_upgrade(form) {
                sources.push(source::upgrade_legacy_arcs(form)?);
            } else {
                sources.push(form.clone());
            }
        }
        results.push(RenderedJob {
            snapshot_token: plan.snapshot_token.clone(),
            revision: plan.revision,
            job_id: job.job_id.clone(),
            source: sources.join("\n"),
            nets: nets.snapshot(),
        });
    }
    Ok(results)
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

/// Whether a generated form can contain a legacy arc that
/// [`source::upgrade_legacy_arcs`] would rewrite.
///
/// The upgrade parses the whole form and returns it byte-identical when no
/// `fp_arc`/`gr_arc` node exists, so arc-free forms (every bundled generator
/// output measured) skip the parse. The scan models the S-expression grammar:
/// quoted regions (with backslash escapes) never start a node, any run of
/// whitespace may follow `(`, and the head must end at a delimiter, so
/// `(fp_arcx` or `"(fp_arc"` never match while `( fp_arc)` always does.
fn needs_arc_upgrade(form: &str) -> bool {
    let bytes = form.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                // Skip the quoted atom, honouring backslash escapes.
                index += 1;
                while index < bytes.len() {
                    match bytes[index] {
                        b'\\' => index += 2,
                        b'"' => break,
                        _ => index += 1,
                    }
                }
            }
            b'(' => {
                let mut head = index + 1;
                while head < bytes.len() && matches!(bytes[head], b' ' | b'\t' | b'\n' | b'\r') {
                    head += 1;
                }
                if bytes.get(head) == Some(&b'"') {
                    // `sexpr::head` accepts quoted atoms (e.g. `("fp_arc" ...)`).
                    // Scan the quoted head; conservatively fall back to parsing
                    // on any escape sequence or exact `fp_arc`/`gr_arc` match.
                    let start = head + 1;
                    let mut end = start;
                    while end < bytes.len() {
                        match bytes[end] {
                            b'\\' => return true,
                            b'"' => break,
                            _ => end += 1,
                        }
                    }
                    let token = &bytes[start..end];
                    if token == b"fp_arc" || token == b"gr_arc" {
                        return true;
                    }
                } else {
                    for name in [b"fp_arc".as_slice(), b"gr_arc".as_slice()] {
                        if bytes.len() >= head + name.len()
                            && &bytes[head..head + name.len()] == name
                            && bytes.get(head + name.len()).is_some_and(|end| {
                                matches!(end, b' ' | b'\t' | b'\n' | b'\r' | b'(' | b')')
                            })
                        {
                            return true;
                        }
                    }
                }
            }
            _ => {}
        }
        index += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let mut forms = boardstudio_footprints::sexpr::parse_forms(&format!(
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
    fn arc_scan_matches_upgrade_triggers() {
        // Forms without arc nodes skip the upgrade parse.
        for form in [
            "",
            "(footprint \"x\" (layer \"F.Cu\") (pad \"1\" thru_hole circle))",
            "(footprint \"(fp_arc\" (layer \"F.Cu\"))",
            "(footprint \"a\\\"b(fp_arc\" (layer \"F.Cu\"))",
            "(fp_arcx (start 0 0))",
            "(FP_ARC (start 0 0))",
            "(gr_ar (start 0 0))",
            "(\"pad\" \"1\")",
        ] {
            assert!(!needs_arc_upgrade(form), "{form}");
        }
        for form in [
            "(\"fp_arc\" (start 1 0) (end 0 1) (angle 90))",
            "(\"gr_arc\" (start 1 0) (end 0 1) (angle 90))",
            "( \"fp\\u{5f}arc\" (start 1 0))",
        ] {
            assert!(needs_arc_upgrade(form), "{form}");
        }
        // Any arc node head — however spaced — keeps the upgrade call.
        for form in [
            "(fp_arc (start 0 0) (end 1 0) (angle 90) (layer \"F.SilkS\"))",
            "(gr_arc (start 0 0) (end 1 0) (angle 90))",
            "( fp_arc (start 0 0))",
            "(\tgr_arc (start 0 0))",
            "(\n(fp_arc))",
            "(footprint \"x\" \"a\\\"b\" (fp_arc))",
        ] {
            assert!(needs_arc_upgrade(form), "{form}");
        }
    }

    #[test]
    fn skipped_forms_round_trip_through_upgrade_byte_identical() {
        // Soundness anchor for the skip: every arc-free form the scanner
        // accepts must pass through the real upgrade unchanged.
        for form in [
            "(footprint \"x\" (layer \"F.Cu\") (pad \"1\" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers \"*.Cu\" \"*.Mask\")))",
            "(footprint \"(fp_arc\" (layer \"F.Cu\"))",
            "(segment (start 0 0) (end 1 0) (width 0.2) (layer \"F.Cu\") (net 1))",
            "(gr_text \"(gr_arc\" (at 0 0) (layer \"F.SilkS\"))",
        ] {
            assert!(!needs_arc_upgrade(form), "{form}");
            assert_eq!(source::upgrade_legacy_arcs(form).unwrap(), form);
        }
        // And arc-bearing forms still upgrade.
        let legacy = "(fp_arc (start 1 0) (end 0 1) (angle 90) (layer \"F.SilkS\"))";
        assert!(needs_arc_upgrade(legacy));
        let upgraded = source::upgrade_legacy_arcs(legacy).unwrap();
        assert!(upgraded.contains("(mid "), "{upgraded}");
        assert!(!upgraded.contains("(angle "), "{upgraded}");
    }
}
