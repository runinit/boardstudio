use super::*;
use crate::hash::sha256_hex;

mod edges;

pub fn finish_export(request: FinishExportRequest) -> Result<ExportArtifact, ArtifactError> {
    finish(request, false, false)
}

/// In-process finish for a plan that [`planning::prepare_export`] just built
/// and validated: the plan moves by value through a shared render borrow, so
/// re-validating it would only re-hash the same bytes. Results are still
/// fully validated.
pub(super) fn finish_export_trusted(
    request: FinishExportRequest,
) -> Result<ExportArtifact, ArtifactError> {
    finish(request, false, true)
}

pub fn finish_preview(request: FinishExportRequest) -> Result<PcbPreview, ArtifactError> {
    finish_preview_inner(request, false)
}

/// In-process preview; see [`finish_export_trusted`] for why the plan check
/// is skipped. The rendered board is still fully validated and parsed.
pub(super) fn finish_preview_trusted(
    request: FinishExportRequest,
) -> Result<PcbPreview, ArtifactError> {
    finish_preview_inner(request, true)
}

fn finish_preview_inner(
    request: FinishExportRequest,
    plan_trusted: bool,
) -> Result<PcbPreview, ArtifactError> {
    let ExportTarget::Board { board_id } = &request.plan.target else {
        return Err(validation("Preview requires a board"));
    };
    let revision = request.plan.revision;
    let support_diagnostics =
        missing_module_support_diagnostics(&request.plan.captured_document, board_id);
    let artifact = finish(request, true, plan_trusted)?;
    let board = artifact
        .files
        .first()
        .ok_or_else(|| validation("Preview returned no board"))?;
    let mut preview = crate::artifact::preview::board(&board.content, revision)?;
    preview.diagnostics.extend(support_diagnostics);
    preview.diagnostics.extend(artifact.diagnostics);
    preview.diagnostics.sort();
    preview.diagnostics.dedup();
    Ok(preview)
}

fn missing_module_support_diagnostics(doc: &ProjectDoc, board_id: &str) -> Vec<String> {
    let resolved = crate::modules::resolve_modules(doc, board_id);
    doc.modules
        .iter()
        .filter(|instance| {
            instance.host_board_id == board_id
                && !instance.detached
                && instance.attachment == crate::model::ModuleAttachment::Board
        })
        .filter_map(|instance| {
            let definition = doc
                .module_definitions
                .iter()
                .find(|definition| definition.id == instance.definition_id)?;
            if definition.mounts.is_empty() {
                return None;
            }
            let module = resolved
                .modules
                .iter()
                .find(|module| module.id == instance.id)?;
            let missing = module.mounts.len().saturating_sub(module.mount_supports.len());
            (missing > 0).then(|| {
                format!(
                    "Preview omits {missing} unconfigured source mounting drill(s) for module {}; configure standoffs before fabrication.",
                    instance.id
                )
            })
        })
        .collect()
}

/// The courtyard warning for an authored footprint that reaches fabrication;
/// model-only (`visualOnly`) assembly members never do.
fn courtyard_warning(definition: &PartDefinition, part: Option<&Part>) -> Option<String> {
    if part.is_some_and(Part::is_visual_only) {
        return None;
    }
    boardstudio_model::courtyard::courtyard_warning(
        definition,
        definition
            .effective_courtyard(part.and_then(|part| part.keycap))
            .source,
    )
}

fn finish(
    request: FinishExportRequest,
    allow_incomplete_module_supports: bool,
    plan_trusted: bool,
) -> Result<ExportArtifact, ArtifactError> {
    let plan = request.plan;
    if !plan_trusted {
        validate_plan(&plan)?;
    }
    if !allow_incomplete_module_supports {
        planning::require_plan_qualification(&plan)?;
    }
    if request.results.len() != plan.jobs.len() {
        return Err(err(
            ArtifactErrorCode::MismatchedResults,
            "Missing or extra Ergogen results",
        ));
    }
    let mut completed: Vec<Vec<String>> = Vec::with_capacity(plan.jobs.len());
    let mut current_nets = plan.reserved_nets.clone();
    for (job, result) in plan.jobs.iter().zip(request.results.iter()) {
        if result.snapshot_token != plan.snapshot_token || result.revision != plan.revision {
            return Err(err(
                ArtifactErrorCode::StaleResult,
                "Ergogen result belongs to a stale export snapshot",
            ));
        }
        if result.job_id != job.job_id {
            return Err(err(
                ArtifactErrorCode::MismatchedResults,
                "Ergogen results are missing, duplicated, or reordered",
            ));
        }
        validate_net_transition(&current_nets, &result.nets)?;
        let forms = validate_generated_forms(&result.source, &result.nets)?;
        if result.nets.len() != current_nets.len() {
            current_nets = result.nets.clone();
        }
        completed.push(forms);
    }
    let mut diagnostics = BTreeSet::new();
    let (files, skipped_utilities) = match &plan.target {
        ExportTarget::Board { board_id } => (
            finish_board(
                &plan,
                board_id,
                &completed,
                &current_nets,
                allow_incomplete_module_supports,
                &mut diagnostics,
            )?,
            Vec::new(),
        ),
        ExportTarget::StandaloneFootprints { definition_ids } => {
            finish_standalone(&plan, definition_ids, &completed, &mut diagnostics)?
        }
    };
    Ok(ExportArtifact {
        snapshot_token: plan.snapshot_token,
        revision: plan.revision,
        files,
        skipped_utilities,
        diagnostics: diagnostics.into_iter().collect(),
    })
}

fn validate_net_transition(
    previous: &[ReservedNet],
    current: &[ReservedNet],
) -> Result<(), ArtifactError> {
    if current.len() < previous.len() {
        return Err(validation("Generated net table removed reserved nets"));
    }
    if current[..previous.len()] != *previous {
        return Err(validation(
            "Generated net table changed reserved net allocation",
        ));
    }
    if current.len() == previous.len() {
        return Ok(());
    }
    let previous_names = previous
        .iter()
        .map(|net| net.name.as_str())
        .collect::<HashSet<_>>();
    let mut names = HashSet::new();
    let mut indexes = HashSet::new();
    for (position, net) in current.iter().enumerate() {
        let repeated_reserved_name = position < previous.len();
        if net.index == 0
            || (!repeated_reserved_name
                && (!names.insert(net.name.as_str()) || previous_names.contains(net.name.as_str())))
            || !indexes.insert(net.index)
        {
            return Err(validation(
                "Generated net table contains duplicate names or indexes",
            ));
        }
    }
    for (offset, net) in current.iter().skip(previous.len()).enumerate() {
        let expected =
            previous.iter().map(|entry| entry.index).max().unwrap_or(0) + 1 + offset as u32;
        if net.index != expected {
            return Err(validation("Generated net allocator is not contiguous"));
        }
    }
    Ok(())
}

fn validate_generated_forms(
    source_text: &str,
    nets: &[ReservedNet],
) -> Result<Vec<String>, ArtifactError> {
    let parsed = kiutils_sexpr::parse_rootless(source_text)
        .map_err(|error| err(ArtifactErrorCode::ParseError, error.to_string()))?;
    let known = nets
        .iter()
        .map(|net| (net.index, net.name.as_str()))
        .collect::<HashMap<_, _>>();
    // Quoted-atom restoration only changes atoms containing backslash
    // escapes (kiutils strips the backslash; KiCad interprets the escape).
    // Without any backslash in the source it rebuilds the identical tree,
    // so the parsed node moves straight into canonicalization.
    let needs_restore = source_text.contains('\\');
    let mut forms = Vec::new();
    for node in &parsed.nodes {
        let safe_node = if needs_restore {
            restore_kicad_quoted_atoms(node, source_text)?
        } else {
            node.clone()
        };
        let canonical = CstDocument {
            // Canonical printing walks nodes only; `raw` is just a capacity
            // hint, so per-form source clones are pure waste.
            raw: String::new(),
            nodes: vec![safe_node],
        }
        .to_canonical_string();
        let form = escape_quoted_controls(canonical.trim_end())?;
        let kind = sexpr::head(node).unwrap_or("");
        if !matches!(
            kind,
            "footprint"
                | "module"
                | "segment"
                | "via"
                | "zone"
                | "gr_text"
                | "gr_line"
                | "gr_arc"
                | "gr_circle"
                | "gr_poly"
                | "gr_rect"
        ) {
            return Err(err(
                ArtifactErrorCode::Unsupported,
                format!("Unsupported Ergogen output form: {kind}"),
            ));
        }
        validate_net_refs(node, &known, source_text)?;
        forms.push(form);
    }
    Ok(forms)
}

/// Canonical output writes decoded control characters literally; KiCad expects
/// them escaped, and the board parser rejects a literal newline inside a string.
fn escape_quoted_controls(form: &str) -> Result<String, ArtifactError> {
    let mut out = String::with_capacity(form.len());
    let mut quoted = false;
    let mut escaped = false;
    for character in form.chars() {
        if !quoted {
            quoted = character == '"';
            out.push(character);
            continue;
        }
        if escaped {
            escaped = false;
            out.push(character);
            continue;
        }
        match character {
            '"' => {
                quoted = false;
                out.push(character);
            }
            '\\' => {
                escaped = true;
                out.push(character);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if control <= '\u{1f}' => {
                return Err(validation("KiCad text contains a control character"));
            }
            _ => out.push(character),
        }
    }
    Ok(out)
}

fn restore_kicad_quoted_atoms(node: &Node, source_text: &str) -> Result<Node, ArtifactError> {
    match node {
        Node::Atom {
            atom: Atom::Quoted(_),
            span,
        } => {
            let value = sexpr::kicad_quoted(source_text, *span)
                .ok_or_else(|| err(ArtifactErrorCode::ParseError, "Invalid quoted KiCad text"))?;
            Ok(Node::Atom {
                atom: Atom::Quoted(value),
                span: *span,
            })
        }
        Node::Atom { atom, span } => Ok(Node::Atom {
            atom: atom.clone(),
            span: *span,
        }),
        Node::List { items, span } => Ok(Node::List {
            items: items
                .iter()
                .map(|item| restore_kicad_quoted_atoms(item, source_text))
                .collect::<Result<_, _>>()?,
            span: *span,
        }),
    }
}

fn validate_net_refs(
    node: &Node,
    known: &HashMap<u32, &str>,
    source_text: &str,
) -> Result<(), ArtifactError> {
    match node {
        Node::Atom { .. } => Ok(()),
        Node::List { items, .. } => {
            if sexpr::head(node) == Some("net") {
                let index = items
                    .get(1)
                    .and_then(sexpr::atom)
                    .and_then(|text| text.parse::<u32>().ok())
                    .ok_or_else(|| validation("Malformed generated net reference"))?;
                if index != 0 {
                    let name = known.get(&index).ok_or_else(|| {
                        validation(format!(
                            "Generated form references undeclared net index {index}"
                        ))
                    })?;
                    if let Some(label_node) = items.get(2) {
                        let label = match label_node {
                            Node::Atom {
                                atom: Atom::Quoted(_),
                                span,
                            } => sexpr::kicad_quoted(source_text, *span),
                            _ => sexpr::atom(label_node).map(str::to_owned),
                        };
                        if let Some(label) = label
                            && label != *name
                        {
                            return Err(validation(format!(
                                "Generated net reference {index} has mismatched name"
                            )));
                        }
                    }
                }
            }
            for child in items {
                validate_net_refs(child, known, source_text)?;
            }
            Ok(())
        }
    }
}

fn normalize_generated_footprint(form: &str) -> String {
    if form.starts_with("(module ") {
        form.replacen("(module", "(footprint", 1)
    } else {
        form.to_owned()
    }
}

fn standalone_footprint_names(definitions: &[&PartDefinition]) -> Vec<String> {
    let bases = definitions
        .iter()
        .map(|definition| safe_name(&definition.name))
        .collect::<Vec<_>>();
    let mut counts = HashMap::<String, usize>::new();
    for name in &bases {
        *counts.entry(name.clone()).or_default() += 1;
    }
    // Reserve unambiguous names first so a disambiguated collision can never
    // steal a legacy filename that already belongs to another definition.
    let mut used = bases
        .iter()
        .filter(|name| counts.get(name.as_str()) == Some(&1))
        .cloned()
        .collect::<HashSet<_>>();
    definitions
        .iter()
        .zip(bases)
        .map(|(definition, base)| {
            if counts.get(&base) == Some(&1) {
                return base;
            }
            let digest = sha256_hex(definition.id.as_bytes());
            let mut length = 10;
            loop {
                let candidate = format!("{base}__{}", &digest[..length]);
                if used.insert(candidate.clone()) {
                    return candidate;
                }
                if length < digest.len() {
                    length = (length + 4).min(digest.len());
                } else {
                    // Document definition IDs are unique; this final suffix
                    // still makes malformed repeated IDs safe and deterministic.
                    let mut ordinal = 2;
                    loop {
                        let candidate = format!("{base}__{digest}_{ordinal}");
                        if used.insert(candidate.clone()) {
                            return candidate;
                        }
                        ordinal += 1;
                    }
                }
            }
        })
        .collect()
}

fn rename_standalone_footprint(form: &str, name: &str) -> Result<String, ArtifactError> {
    let document = kiutils_sexpr::parse_one(form)
        .map_err(|error| err(ArtifactErrorCode::ParseError, error.to_string()))?;
    let root = document
        .nodes
        .first()
        .ok_or_else(|| validation("Expected standalone footprint"))?;
    if !matches!(sexpr::head(root), Some("footprint" | "module")) {
        return Err(validation("Expected standalone footprint"));
    }
    let source_name = sexpr::items(root)
        .and_then(|items| items.get(1))
        .ok_or_else(|| validation("Standalone footprint has no name"))?;
    sexpr::replace_spans(form, vec![(sexpr::span(source_name), sexpr::quote(name))])
        .ok_or_else(|| validation("Could not rename standalone footprint"))
}

fn disambiguate_standalone_footprint(
    form: String,
    definition: &PartDefinition,
    output_name: &str,
) -> Result<String, ArtifactError> {
    if output_name == safe_name(&definition.name) {
        Ok(form)
    } else {
        rename_standalone_footprint(&form, output_name)
    }
}

fn finish_standalone(
    plan: &ExportPlan,
    definition_ids: &[String],
    results: &[Vec<String>],
    diagnostics: &mut BTreeSet<String>,
) -> Result<(Vec<ArtifactFile>, Vec<String>), ArtifactError> {
    let definitions = plan
        .captured_document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect::<HashMap<_, _>>();
    let selected_definitions = definition_ids
        .iter()
        .map(|id| {
            definitions.get(id.as_str()).copied().ok_or_else(|| {
                err(
                    ArtifactErrorCode::NotFound,
                    format!("Missing definition: {id}"),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let output_names = standalone_footprint_names(&selected_definitions);
    let mut files = Vec::new();
    let mut skipped_utilities = Vec::new();
    let mut result_index = 0;
    for (definition, output_name) in selected_definitions.iter().zip(output_names) {
        let content = if is_generated(definition) {
            let forms = results.get(result_index).ok_or_else(|| {
                err(
                    ArtifactErrorCode::MismatchedResults,
                    "Missing Ergogen result",
                )
            })?;
            result_index += 1;
            let footprints = forms
                .iter()
                .filter(|form| form.starts_with("(footprint ") || form.starts_with("(module "))
                .collect::<Vec<_>>();
            if footprints.is_empty()
                && matches!(definition.kind, PartKind::Utility)
                && definition_ids.len() > 1
            {
                skipped_utilities.push(definition.name.clone());
                continue;
            }
            if footprints.len() != 1 {
                return Err(err(
                    ArtifactErrorCode::Unsupported,
                    format!(
                        "{} emits board objects and must be exported on a board",
                        definition.name
                    ),
                ));
            }
            // A standalone library file contains the footprint artifact only;
            // generators can also emit board-level routing or helper graphics.
            format!(
                "{}\n",
                override_models(
                    disambiguate_standalone_footprint(
                        normalize_generated_footprint(footprints[0]),
                        definition,
                        &output_name,
                    )?,
                    definition,
                    &plan.model_paths
                )?
            )
        } else if is_imported(definition) {
            override_models(
                source::patch_footprint(
                    &definition
                        .kicad_source
                        .as_ref()
                        .ok_or_else(|| validation("Footprint is missing its checked KiCad source"))?
                        .source,
                    &FootprintPatch {
                        footprint_name: Some(output_name.clone()),
                        reference: Some("REF**".into()),
                        value: Some(definition.name.clone()),
                        placement: Some(Pose2 {
                            at: Vec2::default(),
                            rotation: 0.0,
                        }),
                        side: Side::Front,
                        pad_nets: BTreeMap::new(),
                        uuid_scope: format!("definition:{}", definition.id),
                        model_forms: managed_model_forms(definition, &plan.model_paths)?,
                    },
                )?,
                definition,
                &plan.model_paths,
            )?
        } else {
            let geometry =
                compile::authored_geometry(definition, Side::Front, None).map_err(validation)?;
            diagnostics.extend(courtyard_warning(definition, None));
            format!(
                "{}\n",
                disambiguate_standalone_footprint(
                    native_footprint(
                        definition,
                        &geometry,
                        &format!("definition:{}", definition.id),
                        None,
                        &BTreeMap::new(),
                        &plan.model_paths
                    )?,
                    definition,
                    &output_name
                )?
            )
        };
        files.push(ArtifactFile {
            filename: format!("{output_name}.kicad_mod"),
            content,
        });
    }
    Ok((files, skipped_utilities))
}

struct BoardNetLookup<'a> {
    pin_map: HashMap<String, String>,
    board_index: HashMap<&'a str, u32>,
}

pub(super) struct BoardPartOutputs {
    pub(super) footprints: Vec<String>,
    pub(super) generated_objects: Vec<String>,
    pub(super) traces: Vec<CopperTrace>,
    pub(super) vias: Vec<CopperVia>,
}

/// Shared per-part emission context: the captured document, the board under
/// export, and the model path table. Threaded through the part emitters so
/// socket hardware (Wave 3F) resolves mounts without five separate refs.
pub(super) struct PartEmitContext<'a> {
    pub(super) document: &'a ProjectDoc,
    pub(super) board: &'a Board,
    pub(super) definitions: &'a HashMap<&'a str, &'a PartDefinition>,
    pub(super) model_paths: &'a BTreeMap<String, String>,
}

fn finish_board(
    plan: &ExportPlan,
    board_id: &str,
    results: &[Vec<String>],
    generated_nets: &[ReservedNet],
    allow_incomplete_module_supports: bool,
    diagnostics: &mut BTreeSet<String>,
) -> Result<Vec<ArtifactFile>, ArtifactError> {
    let doc = &plan.captured_document;
    let (board, parts, definitions) = board_and_maps(doc, board_id)?;
    validate_contours(&plan.contours)?;
    let nets = build_board_net_lookup(doc, board)?;
    let mut emitted = emit_board_parts(
        plan,
        board,
        &parts,
        &definitions,
        results,
        &nets,
        diagnostics,
    )?;
    validate_board_copper_ids(board, &emitted.traces, &emitted.vias)?;
    append_module_mount_holes(
        doc,
        board_id,
        allow_incomplete_module_supports,
        &mut emitted.footprints,
    )?;
    let copper = render_board_copper(
        doc,
        board,
        &nets.board_index,
        &emitted.traces,
        &emitted.vias,
    )?;
    let edges = edges::edge_forms(&plan.contours, doc, board)?;
    let net_forms = render_board_nets(doc, board, &nets.board_index, generated_nets)?;
    let content = format!(
        "(kicad_pcb (version {FILE_VERSION}) (generator \"BoardStudio\")\n  (general (thickness {}))\n  (paper \"A4\")\n  (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (44 \"Edge.Cuts\" user) (46 \"B.CrtYd\" user) (47 \"F.CrtYd\" user) (48 \"B.Fab\" user) (49 \"F.Fab\" user))\n  (net 0 \"\")\n  {}\n  {}\n  {}\n  {}\n  {}\n)\n",
        num(board.thickness)?,
        net_forms.join("\n  "),
        emitted.footprints.join("\n  "),
        emitted.generated_objects.join("\n  "),
        copper.join("\n  "),
        edges.join("\n  ")
    );
    Ok(vec![ArtifactFile {
        filename: format!("{}.kicad_pcb", safe_name(&board.name)),
        content,
    }])
}

fn build_board_net_lookup<'a>(
    doc: &ProjectDoc,
    board: &'a Board,
) -> Result<BoardNetLookup<'a>, ArtifactError> {
    let (_, pin_map) = net_lookup(doc, board)?;
    let board_index = board
        .net_ids
        .iter()
        .enumerate()
        .map(|(index, id)| (id.as_str(), index as u32 + 1))
        .collect::<HashMap<_, _>>();
    Ok(BoardNetLookup {
        pin_map,
        board_index,
    })
}

fn emit_board_parts(
    plan: &ExportPlan,
    board: &Board,
    parts: &HashMap<&str, &Part>,
    definitions: &HashMap<&str, &PartDefinition>,
    results: &[Vec<String>],
    nets: &BoardNetLookup<'_>,
    diagnostics: &mut BTreeSet<String>,
) -> Result<BoardPartOutputs, ArtifactError> {
    let doc = &plan.captured_document;
    let mut generated_result_index = 0;
    let mut out = BoardPartOutputs {
        footprints: Vec::new(),
        generated_objects: Vec::new(),
        traces: Vec::new(),
        vias: Vec::new(),
    };
    let context = PartEmitContext {
        document: doc,
        board,
        definitions,
        model_paths: &plan.model_paths,
    };
    for part_id in &board.part_ids {
        let stored = parts
            .get(part_id.as_str())
            .ok_or_else(|| validation(format!("Missing part or definition: {part_id}")))?;
        // Ticket 12: exports place half-frame parts at their evaluated board
        // pose; storage stays within-half. The borrow extends the owned
        // shadow only while a half-frame offset applies.
        let part: &Part = &crate::matrix::layout::evaluated_part(doc, stored);
        let definition = definitions
            .get(part.definition_id.as_str())
            .ok_or_else(|| validation(format!("Missing part or definition: {part_id}")))?;
        if is_generated(definition) {
            let forms = &results[generated_result_index];
            generated_result_index += 1;
            emit_generated_part(forms, part, definition, &context, &mut out)?;
            continue;
        }
        let scope = format!("{}:part:{part_id}", board.id);
        if is_imported(definition) {
            out.footprints
                .push(emit_imported_part(part, definition, scope, nets, &context)?);
            continue;
        }
        emit_authored_part(
            part,
            definition,
            &scope,
            nets,
            diagnostics,
            &context,
            &mut out,
        )?;
    }
    Ok(out)
}

pub(super) fn emit_generated_part(
    forms: &[String],
    part: &Part,
    definition: &PartDefinition,
    context: &PartEmitContext<'_>,
    out: &mut BoardPartOutputs,
) -> Result<(), ArtifactError> {
    let sockets = socket_hardware::socket_model_emissions(
        context.document,
        context.board,
        part,
        definition,
        context.definitions,
    )?;
    let mut board_objects_here = Vec::new();
    let mut socketed = false;
    for form in forms {
        if form.starts_with("(footprint ") || form.starts_with("(module ") {
            let footprint = override_models(
                normalize_generated_footprint(form),
                definition,
                context.model_paths,
            )?;
            // Socket hardware belongs to the part's primary footprint; helper
            // footprints from the same job never duplicate it.
            if socketed {
                out.footprints.push(footprint);
            } else {
                socketed = true;
                out.footprints.push(socket_hardware::append_socket_models(
                    footprint,
                    &sockets,
                    context.model_paths,
                )?);
            }
        } else {
            board_objects_here.push(form.clone());
        }
    }
    if !board_objects_here.is_empty() && part.pose.at != Vec2::default() {
        // Ergogen owns its world-space transform through the trusted adapter.
    }
    out.generated_objects.extend(board_objects_here);
    Ok(())
}

fn emit_imported_part(
    part: &Part,
    definition: &PartDefinition,
    scope: String,
    nets: &BoardNetLookup<'_>,
    context: &PartEmitContext<'_>,
) -> Result<String, ArtifactError> {
    let doc = context.document;
    let kicad_source = &definition
        .kicad_source
        .as_ref()
        .ok_or_else(|| validation("Footprint is missing its checked KiCad source"))?
        .source;
    let imported = source::import_footprint(kicad_source, &definition.id)?;
    let mut pad_nets = BTreeMap::new();
    for pad in &imported.definition.pads {
        let net_id = nets.pin_map.get(&format!("{}\0{}", part.id, pad.id));
        if let Some(net_id) = net_id {
            let index = nets
                .board_index
                .get(net_id.as_str())
                .copied()
                .ok_or_else(|| {
                    validation(format!(
                        "Pad {}/{} references a net outside board",
                        part.id, pad.id
                    ))
                })?;
            let net = net_by_id(&doc.nets, net_id).ok_or_else(|| {
                validation(format!(
                    "Pad {}/{} references an unknown net",
                    part.id, pad.id
                ))
            })?;
            pad_nets.insert(pad.id.clone(), (index, net.name.clone()));
        }
    }
    validate_part_pin_pads(&part.id, &nets.pin_map, &imported.definition.pads)?;
    let footprint = override_models(
        source::patch_footprint(
            kicad_source,
            &FootprintPatch {
                footprint_name: Some(safe_name(&definition.name)),
                reference: Some(part.reference.clone()),
                value: Some(definition.name.clone()),
                placement: Some(part.pose),
                side: part.side.clone(),
                pad_nets,
                uuid_scope: scope,
                model_forms: managed_model_forms(definition, context.model_paths)?,
            },
        )?,
        definition,
        context.model_paths,
    )?;
    let sockets = socket_hardware::socket_model_emissions(
        context.document,
        context.board,
        part,
        definition,
        context.definitions,
    )?;
    socket_hardware::append_socket_models(footprint, &sockets, context.model_paths)
}

fn emit_authored_part(
    part: &Part,
    definition: &PartDefinition,
    scope: &str,
    nets: &BoardNetLookup<'_>,
    diagnostics: &mut BTreeSet<String>,
    context: &PartEmitContext<'_>,
    out: &mut BoardPartOutputs,
) -> Result<(), ArtifactError> {
    let doc = context.document;
    let geometry = compile::authored_geometry(definition, part.side.clone(), part.keycap)
        .map_err(validation)?;
    diagnostics.extend(courtyard_warning(definition, Some(part)));
    let pad_net_map = authored_pad_nets(doc, part, definition, &geometry.pads, nets)?;
    validate_part_pin_pads(&part.id, &nets.pin_map, &geometry.pads)?;
    let footprint = native_footprint(
        definition,
        &geometry,
        scope,
        Some(part),
        &pad_net_map,
        context.model_paths,
    )?;
    let sockets = socket_hardware::socket_model_emissions(
        context.document,
        context.board,
        part,
        definition,
        context.definitions,
    )?;
    out.footprints.push(socket_hardware::append_socket_models(
        footprint,
        &sockets,
        context.model_paths,
    )?);
    append_authored_copper(
        part,
        definition,
        &geometry,
        &nets.pin_map,
        &mut out.traces,
        &mut out.vias,
    );
    Ok(())
}

fn authored_pad_nets(
    doc: &ProjectDoc,
    part: &Part,
    definition: &PartDefinition,
    pads: &[Pad],
    nets: &BoardNetLookup<'_>,
) -> Result<BTreeMap<String, ReservedNet>, ArtifactError> {
    let mut pad_net_map = BTreeMap::new();
    for pad in pads {
        let pin_net = nets.pin_map.get(&format!("{}\0{}", part.id, pad.id));
        let authored = definition
            .pads
            .iter()
            .find(|item| item.id == pad.id)
            .and_then(|pad| pad.net_id.as_deref());
        if authored.is_some_and(|authored| pin_net.is_some_and(|net| authored != net.as_str())) {
            return Err(validation(format!(
                "Conflicting net for {}/{}",
                part.id, pad.id
            )));
        }
        let selected = pin_net.map(String::as_str).or(authored);
        if let Some(net_id) = selected {
            let index = nets.board_index.get(net_id).copied().ok_or_else(|| {
                validation(format!(
                    "Pad {}/{} references a net outside board",
                    part.id, pad.id
                ))
            })?;
            let name = net_by_id(&doc.nets, net_id)
                .ok_or_else(|| {
                    validation(format!(
                        "Pad {}/{} references a missing net",
                        part.id, pad.id
                    ))
                })?
                .name
                .clone();
            pad_net_map.insert(pad.id.clone(), ReservedNet { name, index });
        }
    }
    Ok(pad_net_map)
}

fn validate_part_pin_pads(
    part_id: &str,
    pin_map: &HashMap<String, String>,
    pads: &[Pad],
) -> Result<(), ArtifactError> {
    let prefix = format!("{part_id}\0");
    for key in pin_map.keys().filter(|key| key.starts_with(&prefix)) {
        let pad_id = key.split('\0').nth(1).unwrap_or_default();
        if !pads.iter().any(|pad| pad.id == pad_id) {
            return Err(validation(format!(
                "Net references missing pad on part {part_id}"
            )));
        }
    }
    Ok(())
}

fn append_authored_copper(
    part: &Part,
    definition: &PartDefinition,
    geometry: &FootprintGeometry,
    pin_map: &HashMap<String, String>,
    generated_traces: &mut Vec<CopperTrace>,
    generated_vias: &mut Vec<CopperVia>,
) {
    let angle = part.pose.rotation.to_radians();
    let transform = |point: Vec2| -> Vec2 {
        let x = if matches!(part.side, Side::Back) {
            -point.x
        } else {
            point.x
        };
        Vec2 {
            x: part.pose.at.x + x * angle.cos() - point.y * angle.sin(),
            y: part.pose.at.y + x * angle.sin() + point.y * angle.cos(),
        }
    };
    for trace in &geometry.traces {
        let layer = if matches!(part.side, Side::Back) {
            Side::Back
        } else {
            trace.layer.clone()
        };
        let net_id = resolve_copper_pad_net(&part.id, trace.pad_id.as_deref(), definition, pin_map);
        generated_traces.push(CopperTrace {
            id: format!("{}:{}", part.id, trace.id),
            start: transform(trace.start),
            end: transform(trace.end),
            width: trace.width,
            layer,
            net_id,
        });
    }
    for via in &geometry.vias {
        let net_id = resolve_copper_pad_net(&part.id, via.pad_id.as_deref(), definition, pin_map);
        generated_vias.push(CopperVia {
            id: format!("{}:{}", part.id, via.id),
            at: transform(via.at),
            size: via.size,
            drill: via.drill,
            net_id,
        });
    }
}

fn resolve_copper_pad_net(
    part_id: &str,
    pad_id: Option<&str>,
    definition: &PartDefinition,
    pin_map: &HashMap<String, String>,
) -> Option<String> {
    let pad = pad_id?;
    pin_map
        .get(&format!("{part_id}\0{pad}"))
        .cloned()
        .or_else(|| {
            definition
                .pads
                .iter()
                .find(|item| item.id == pad)
                .and_then(|item| item.net_id.clone())
        })
}

fn validate_board_copper_ids(
    board: &Board,
    generated_traces: &[CopperTrace],
    generated_vias: &[CopperVia],
) -> Result<(), ArtifactError> {
    unique_ids(
        board
            .traces
            .iter()
            .chain(generated_traces)
            .map(|item| item.id.as_str())
            .chain(
                board
                    .vias
                    .iter()
                    .chain(generated_vias)
                    .map(|item| item.id.as_str()),
            ),
        "copper",
    )
}

fn append_module_mount_holes(
    doc: &ProjectDoc,
    board_id: &str,
    allow_incomplete_module_supports: bool,
    footprints: &mut Vec<String>,
) -> Result<(), ArtifactError> {
    let module_resolution = crate::modules::resolve_modules(doc, board_id);
    for instance in doc.modules.iter().filter(|instance| {
        instance.host_board_id == board_id
            && !instance.detached
            && instance.attachment == crate::model::ModuleAttachment::Board
            && doc
                .module_definitions
                .iter()
                .find(|definition| definition.id == instance.definition_id)
                .is_some_and(|definition| !definition.mounts.is_empty())
    }) {
        let module = module_resolution
            .modules
            .iter()
            .find(|module| module.id == instance.id)
            .ok_or_else(|| {
                validation(format!(
                    "Cannot export host drills for unresolved module support {}",
                    instance.id
                ))
            })?;
        if module.mount_supports.len() != module.mounts.len() && !allow_incomplete_module_supports {
            return Err(validation(format!(
                "Every source mount on board-attached module {} needs a configured standoff and host drill",
                instance.id
            )));
        }
        for support in &module.mount_supports {
            footprints.push(module_mount_hole_footprint(board_id, module, support)?);
        }
    }
    Ok(())
}

fn render_board_copper(
    doc: &ProjectDoc,
    board: &Board,
    board_net_index: &HashMap<&str, u32>,
    generated_traces: &[CopperTrace],
    generated_vias: &[CopperVia],
) -> Result<Vec<String>, ArtifactError> {
    let net_number = |net_id: Option<&str>| -> Result<u32, ArtifactError> {
        let Some(net_id) = net_id else {
            return Ok(0);
        };
        board_net_index
            .get(net_id)
            .copied()
            .or_else(|| {
                doc.nets
                    .iter()
                    .find(|net| net.id == net_id)
                    .and_then(|net| board_net_index.get(net.id.as_str()).copied())
            })
            .ok_or_else(|| validation(format!("Copper references a net outside board: {net_id}")))
    };
    let mut copper = Vec::new();
    for trace in board.traces.iter().chain(generated_traces) {
        if trace.width <= 0.0 || !trace.width.is_finite() || trace.start == trace.end {
            return Err(validation(format!("Invalid trace geometry: {}", trace.id)));
        }
        let layer = if matches!(trace.layer, Side::Back) {
            "B.Cu"
        } else {
            "F.Cu"
        };
        copper.push(render(&format!(
            "(segment (start {}) (end {}) (width {}) (layer {}) (net {}) (uuid {}))",
            xy(trace.start)?,
            xy(trace.end)?,
            num(trace.width)?,
            q(layer)?,
            net_number(trace.net_id.as_deref())?,
            uuid_text(&board.id, "trace", &trace.id)?
        ))?);
    }
    for via in board.vias.iter().chain(generated_vias) {
        if via.size <= 0.0 || via.drill <= 0.0 || via.drill >= via.size {
            return Err(validation(format!("Invalid via geometry: {}", via.id)));
        }
        copper.push(render(&format!(
            "(via (at {}) (size {}) (drill {}) (layers \"F.Cu\" \"B.Cu\") (net {}) (uuid {}))",
            xy(via.at)?,
            num(via.size)?,
            num(via.drill)?,
            net_number(via.net_id.as_deref())?,
            uuid_text(&board.id, "via", &via.id)?
        ))?);
    }
    Ok(copper)
}

fn render_board_nets(
    doc: &ProjectDoc,
    board: &Board,
    board_net_index: &HashMap<&str, u32>,
    generated_nets: &[ReservedNet],
) -> Result<Vec<String>, ArtifactError> {
    let mut all_nets = BTreeMap::<u32, String>::new();
    for id in &board.net_ids {
        let net = net_by_id(&doc.nets, id)
            .ok_or_else(|| validation(format!("Board net {id} is missing")))?;
        all_nets.insert(board_net_index[id.as_str()], net.name.clone());
    }
    for net in generated_nets {
        all_nets.insert(net.index, net.name.clone());
    }
    all_nets
        .iter()
        .map(|(index, name)| render(&format!("(net {index} {})", q(name)?)))
        .collect()
}

fn module_mount_hole_footprint(
    board_id: &str,
    module: &crate::model::ResolvedModule,
    support: &crate::model::ModuleSupportGeometry,
) -> Result<String, ArtifactError> {
    if !support.hole_diameter.is_finite() || support.hole_diameter <= 0.0 {
        return Err(validation(
            "Module host PCB drill diameter must be positive and finite",
        ));
    }
    let id = format!("{}/{}", module.id, support.mount_id);
    let reference = q(&format!("MH_{}", safe_name(&id)))?;
    let diameter = num(support.hole_diameter)?;
    let at = xy(support.at)?;
    render(&format!(
        "(footprint \"BoardStudio_ModuleMountHole\" (layer \"F.Cu\") (at {at}) (attr exclude_from_pos_files exclude_from_bom) (fp_text reference {reference} (at 0 0) (layer \"F.SilkS\") (effects (font (size 1 1) (thickness 0.15)) hide) (uuid {})) (fp_text value \"Designer-selected module mount drill\" (at 0 0) (layer \"F.Fab\") (effects (font (size 1 1) (thickness 0.15)) hide) (uuid {})) (pad \"\" np_thru_hole circle (at 0 0) (size {diameter} {diameter}) (drill {diameter}) (layers \"*.Cu\" \"*.Mask\") (uuid {})) (uuid {}))",
        uuid_text(board_id, "module-support-reference", &id)?,
        uuid_text(board_id, "module-support-value", &id)?,
        uuid_text(board_id, "module-support-drill", &id)?,
        uuid_text(board_id, "module-support-footprint", &id)?,
    ))
}

#[cfg(test)]
mod tests;
