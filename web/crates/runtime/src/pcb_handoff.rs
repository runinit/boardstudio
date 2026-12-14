//! Private full/draft KiCad board handoff built from the accepted Core export plan.
//!
//! Wiring mutations remain in Session (through export-owned commits); this
//! module owns only the single Core `ExportPcb` request
//! and the two archive layers used by the reference handoff.

use crate::portable_archive::pack_files;
use boardstudio_application::{AcceptedSnapshot, OperationId, Scope};
use boardstudio_core_electronics::electrical::ElectricalPlan;
use boardstudio_core_kernel::hash::sha256_hex;
use boardstudio_model::model::{ExportTarget, PrepareExportRequest};
use serde_json::json;
use std::collections::BTreeMap;

pub struct HandoffSource<'a> {
    pub operation_id: OperationId,
    pub snapshot: &'a AcceptedSnapshot,
    pub scope: &'a Scope,
    pub electrical_plan: ElectricalPlan,
    pub populations: Vec<(String, ElectricalPlan)>,
    pub draft: bool,
}

pub struct HandoffPorts<'a> {
    pub store: &'a crate::platform::DocumentStore,
}

pub async fn build_handoff(
    source: HandoffSource<'_>,
    ports: HandoffPorts<'_>,
    is_current: impl Fn() -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    let HandoffSource {
        operation_id: _,
        snapshot,
        scope,
        electrical_plan,
        populations,
        draft,
    } = source;
    let HandoffPorts { store } = ports;
    let document = snapshot.document.as_ref();
    let board = document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)
        .ok_or_else(|| "Select a board before export".to_owned())?;
    let used_ids = board
        .part_ids
        .iter()
        .filter_map(|id| document.parts.iter().find(|part| part.id == *id))
        .map(|part| part.definition_id.as_str())
        .collect::<std::collections::HashSet<_>>();
    let mut model_document = (*document).clone();
    model_document
        .definitions
        .retain(|definition| used_ids.contains(definition.id.as_str()));
    model_document
        .parts
        .retain(|part| board.part_ids.contains(&part.id));
    let model_ids = crate::bundled_models::footprint_export_model_ids(&model_document).await;
    is_current()?;
    let model_ids = model_ids?;
    let (mut model_paths, mut model_files) =
        load_model_files(document, store, &model_ids, &is_current).await?;
    // Parametric socket STLs generate from their specs (no stored bytes).
    let socket_models =
        boardstudio_core_artifact::artifact::kicad::parametric_socket_models_for_board(
            document,
            &scope.board_id,
        )
        .map_err(|error| {
            format!(
                "Core rejected socket hardware export: {}",
                error.format_with_diagnostics()
            )
        })?;
    for emission in &socket_models {
        is_current()?;
        let bytes = crate::parametric_sockets::stl_bytes_for_path(&emission.path)
            .ok_or_else(|| {
                format!(
                    "Parametric socket model has no generated mesh: {}",
                    emission.asset_id
                )
            })?
            .map_err(|reason| format!("Parametric socket model failed: {reason}"))?;
        insert_socket_stl(
            &mut model_paths,
            &mut model_files,
            &emission.asset_id,
            bytes,
        )?;
    }

    let contours = snapshot
        .scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == scope.board_id)
        .map(|entry| entry.contours.clone())
        .unwrap_or_default();
    let target = ExportTarget::Board {
        board_id: scope.board_id.clone(),
    };
    is_current()?;
    let exported = boardstudio_core_artifact::artifact::export_pcb(PrepareExportRequest {
        snapshot_token: snapshot.token.0.to_string(),
        expected_revision: snapshot.document.revision,
        document: document.clone(),
        target,
        contours,
        model_paths,
    })
    .map_err(|error| {
        format!(
            "Core rejected KiCad export: {}",
            error.format_with_diagnostics()
        )
    })?;
    is_current()?;
    if exported.snapshot_token != snapshot.token.0.to_string()
        || exported.revision != snapshot.document.revision
    {
        return Err("Core returned KiCad output for another accepted revision.".into());
    }
    let board_file = exported
        .files
        .first()
        .ok_or_else(|| "Core returned no KiCad board file.".to_owned())?;
    push_file(
        &mut model_files,
        board_file.filename.clone(),
        board_file.content.as_bytes().to_vec(),
    )?;
    is_current()?;
    let board_archive = pack_files(model_files)?;

    let mut handoff = vec![(format!("{}-kicad.zip", board.name), board_archive)];
    let report = serde_json::to_vec_pretty(&wiring_report(
        draft,
        &electrical_plan,
        &populations,
        &exported.diagnostics,
    ))
    .map_err(|error| format!("Could not encode the wiring report: {error}"))?;
    push_file(&mut handoff, "wiring-report.json".into(), report)?;
    // Typed electronic mounting BOM, separate from fabricated case bodies.
    let socket_bom = boardstudio_core_artifact::artifact::kicad::mounting_bom_for_board(
        document,
        &scope.board_id,
    )
    .map_err(|error| {
        format!(
            "Core rejected socket hardware export: {}",
            error.format_with_diagnostics()
        )
    })?;
    is_current()?;
    if !socket_bom.is_empty() {
        let bom = serde_json::to_vec_pretty(&socket_bom)
            .map_err(|error| format!("Could not encode the socket hardware BOM: {error}"))?;
        push_file(&mut handoff, "socket-hardware.json".into(), bom)?;
    }
    let assemblies = if populations.is_empty() {
        vec![("PCB assembly", &electrical_plan)]
    } else {
        populations
            .iter()
            .map(|(name, plan)| (name.as_str(), plan))
            .collect()
    };
    let instructions = assemblies
        .iter()
        .map(|(name, plan)| assembly_instructions(name, plan, draft))
        .collect::<Vec<_>>()
        .join("\n\n---\n\n");
    push_file(
        &mut handoff,
        "ASSEMBLY.md".into(),
        instructions.into_bytes(),
    )?;
    for (population_index, (_, population)) in assemblies.iter().enumerate() {
        for (recipe_index, recipe) in population.jumpers.iter().enumerate() {
            push_file(
                &mut handoff,
                format!(
                    "jumpers/assembly-{}/part-{}.svg",
                    population_index + 1,
                    recipe_index + 1
                ),
                jumper_diagram(recipe).into_bytes(),
            )?;
        }
    }
    is_current()?;
    pack_files(handoff)
}

async fn load_model_files(
    document: &boardstudio_model::model::ProjectDoc,
    store: &crate::platform::DocumentStore,
    ids: &[String],
    is_current: &impl Fn() -> Result<(), String>,
) -> Result<(BTreeMap<String, String>, Vec<(String, Vec<u8>)>), String> {
    let mut paths = BTreeMap::new();
    let mut files = Vec::new();
    for id in ids {
        is_current()?;
        let asset = document.assets.iter().find(|asset| asset.id == *id);
        let bundled = asset
            .is_none()
            .then(|| crate::bundled_models::bundled_model(id))
            .flatten();
        let filename = asset
            .map(|asset| asset.name.as_str())
            .or_else(|| bundled.map(|model| model.filename))
            .ok_or_else(|| format!("Model asset {id} needs a STEP, STP, STL, or WRL filename"))?;
        let extension = filename
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase())
            .filter(|extension| matches!(extension.as_str(), "step" | "stp" | "stl" | "wrl"))
            .ok_or_else(|| {
                format!("Model asset {filename} needs a STEP, STP, STL, or WRL filename")
            })?;
        let (expected_hash, bytes) = if let Some(asset) = asset {
            let bytes = store
                .load_asset(asset.sha256.clone())
                .await
                .map_err(|error| format!("Could not load model asset {}: {error}", asset.name))?
                .ok_or_else(|| format!("Model asset {} is missing", asset.name))?
                .to_vec();
            is_current()?;
            (asset.sha256.to_ascii_lowercase(), bytes)
        } else {
            let model =
                bundled.ok_or_else(|| format!("Bundled model asset {id} is unavailable"))?;
            let bytes = crate::bundled_models::bundled_model_bytes(id).await?;
            is_current()?;
            (model.sha256.to_ascii_lowercase(), bytes)
        };
        let actual_hash = sha256_hex(&bytes);
        if actual_hash != expected_hash {
            return Err(format!(
                "Model asset {filename} failed its content hash check"
            ));
        }
        let path = format!("models/{actual_hash}.{extension}");
        paths.insert(id.clone(), path.clone());
        push_file(&mut files, path, bytes)?;
    }
    Ok((paths, files))
}

fn push_file(
    files: &mut Vec<(String, Vec<u8>)>,
    path: String,
    bytes: Vec<u8>,
) -> Result<(), String> {
    if files.iter().any(|(existing, _)| existing == &path) {
        return Err(format!("KiCad handoff path repeats: {path}"));
    }
    files.push((path, bytes));
    Ok(())
}

/// Archive one generated socket STL by content hash, deduplicated across
/// spec IDs: different asset IDs with identical bytes share one file.
///
/// Preview paths carry the full contact field. A large row can exceed the
/// filesystem filename limit, so archive by content like STEP assets.
fn insert_socket_stl(
    model_paths: &mut BTreeMap<String, String>,
    model_files: &mut Vec<(String, Vec<u8>)>,
    asset_id: &str,
    bytes: Vec<u8>,
) -> Result<(), String> {
    let path = format!("models/{}.stl", sha256_hex(&bytes));
    model_paths.insert(asset_id.to_owned(), path.clone());
    match model_files.iter().find(|(existing, _)| existing == &path) {
        None => {
            model_files.push((path, bytes));
            Ok(())
        }
        Some((_, existing)) if *existing == bytes => Ok(()),
        Some(_) => Err(format!("KiCad handoff path repeats: {path}")),
    }
}

/// The wiring report, including Core's non-blocking export notices so they
/// travel with the download instead of being discarded.
fn wiring_report(
    draft: bool,
    plan: &ElectricalPlan,
    populations: &[(String, ElectricalPlan)],
    diagnostics: &[String],
) -> serde_json::Value {
    json!({
        "draft": draft,
        "plan": plan,
        "populations": populations.iter().map(|(name, plan)| json!({ "name": name, "plan": plan })).collect::<Vec<_>>(),
        "diagnostics": diagnostics,
    })
}

fn assembly_instructions(name: &str, plan: &ElectricalPlan, draft: bool) -> String {
    let mut lines = vec![
        format!("# {name}"),
        String::new(),
        "# PCB wiring and assembly".into(),
        String::new(),
        if draft {
            "DRAFT: review the unresolved findings below before fabrication.".into()
        } else {
            "Ready for routing. This package does not certify routed-board DRC or fabrication readiness.".into()
        },
        String::new(),
        format!("PCB: {}", plan.board_id.as_deref().unwrap_or("Unresolved")),
        format!("Wiring revision: {}", plan.revision),
        format!("Controller: {}", plan.controller_part_id.as_deref().unwrap_or("Unresolved")),
        String::new(),
        "The PCB file retains separate local nets on the two sides of every open solder gap. Close only the bridges listed below for this population. Leave the opposite-face bridges open.".into(),
        String::new(),
    ];
    for recipe in &plan.jumpers {
        lines.extend([
            format!("## {}", recipe.part_id),
            String::new(),
            format!("Footprint: {}", recipe.source),
            String::new(),
            "| Face | Local socket net | Signal | Action |".into(),
            "| --- | --- | --- | --- |".into(),
        ]);
        for site in &recipe.sites {
            lines.push(format!(
                "| {} | {} | {} | {}{} |",
                site.face,
                site.local_net_id,
                site.signal_terminal,
                if site.close { "Bridge" } else { "Leave open" },
                if site.routing_required {
                    "; route local connection first"
                } else {
                    ""
                }
            ));
        }
        lines.push(String::new());
    }
    if !plan.diagnostics.is_empty() {
        lines.extend(["## Findings".into(), String::new()]);
        lines.extend(
            plan.diagnostics
                .iter()
                .map(|finding| format!("- {}: {}", finding.severity, finding.message)),
        );
    }
    lines.extend([
        String::new(),
        "For a wired split, use local power on each half and a straight TRRS cable: tip carries central TX / peripheral RX; ring 2 carries peripheral TX / central RX; sleeve is ground; ring 1 is unused. Disconnect power before plugging or unplugging.".into(),
    ]);
    lines.join("\n")
}

fn jumper_diagram(recipe: &boardstudio_model::electrical_jumpers::JumperRecipe) -> String {
    let min_y = recipe.sites.iter().map(|site| site.y).fold(0.0, f64::min);
    let max_y = recipe.sites.iter().map(|site| site.y).fold(1.0, f64::max);
    let height = ((max_y - min_y) * 18.0 + 110.0).max(200.0);
    let sites = recipe
        .sites
        .iter()
        .map(|site| {
            let back = site.face == "back";
            let x = (if back { 460.0 } else { 160.0 })
                + (if back { -site.x } else { site.x }) * 12.0;
            let y = (site.y - min_y) * 18.0 + 70.0;
            let color = if site.close { "#126b4b" } else { "#64748b" };
            let fill = if site.close { color } else { "white" };
            format!(
                "<g><circle cx=\"{x}\" cy=\"{y}\" r=\"5\" fill=\"{fill}\" stroke=\"{color}\"/><text x=\"{x}\" y=\"{}\" text-anchor=\"middle\" font-size=\"10\">{}</text></g>",
                y - 10.0,
                escape_xml(&site.signal_terminal)
            )
        })
        .collect::<String>();
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"620\" height=\"{height}\" viewBox=\"0 0 620 {height}\"><rect width=\"620\" height=\"{height}\" fill=\"white\"/><g font-family=\"sans-serif\" fill=\"#172033\"><text x=\"160\" y=\"25\" text-anchor=\"middle\">Front · viewed from front</text><text x=\"460\" y=\"25\" text-anchor=\"middle\">Back · viewed from back</text>{sites}<text x=\"20\" y=\"{}\" font-size=\"12\">Filled: bridge · Hollow: leave open · Route flagged local connections first</text></g></svg>",
        height - 20.0
    )
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::electrical::ElectricalMode;
    use std::collections::BTreeMap;

    fn test_plan() -> ElectricalPlan {
        ElectricalPlan {
            instance_id: None,
            jumpers: Vec::new(),
            module_aliases: BTreeMap::new(),
            mode: ElectricalMode::Matrix,
            assignments: Vec::new(),
            row_pins: Vec::new(),
            column_pins: Vec::new(),
            diagnostics: Vec::new(),
            fingerprint: String::new(),
            board_id: None,
            controller_part_id: None,
            revision: 0,
            controller_profile: None,
            free_pins: Vec::new(),
            nets: Vec::new(),
            diode_direction: String::new(),
            peripherals: Vec::new(),
            peripheral_pins: BTreeMap::new(),
            peripheral_terminals: BTreeMap::new(),
        }
    }

    #[test]
    fn identical_socket_stls_deduplicate_across_asset_ids() {
        let mut paths = BTreeMap::new();
        let mut files = Vec::new();
        insert_socket_stl(
            &mut paths,
            &mut files,
            "parametric-socket:aaa",
            b"stl-a".to_vec(),
        )
        .unwrap();
        // A different spec ID with identical bytes reuses the same archive
        // file instead of failing the handoff on a repeated path.
        insert_socket_stl(
            &mut paths,
            &mut files,
            "parametric-socket:bbb",
            b"stl-a".to_vec(),
        )
        .unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(
            paths["parametric-socket:aaa"],
            paths["parametric-socket:bbb"]
        );
        assert!(paths["parametric-socket:aaa"].starts_with("models/"));
        assert!(paths["parametric-socket:aaa"].ends_with(".stl"));
        insert_socket_stl(
            &mut paths,
            &mut files,
            "parametric-socket:ccc",
            b"stl-b".to_vec(),
        )
        .unwrap();
        assert_eq!(files.len(), 2);
        assert_ne!(
            paths["parametric-socket:aaa"],
            paths["parametric-socket:ccc"]
        );
    }

    #[test]
    fn wiring_report_carries_core_diagnostics() {
        let plan = test_plan();
        let report = wiring_report(false, &plan, &[], &["first notice".to_owned()]);
        assert_eq!(report["diagnostics"], json!(["first notice"]));
        assert_eq!(report["draft"], json!(false));
        assert_eq!(report["populations"], json!([]));
        let quiet = wiring_report(true, &plan, &[("pop".to_owned(), plan.clone())], &[]);
        assert_eq!(quiet["diagnostics"], json!([]));
        assert_eq!(quiet["draft"], json!(true));
        assert_eq!(quiet["populations"][0]["name"], json!("pop"));
    }
}
