//! Typed transfers of the unique assertions from the retired native/WASM
//! boundary-parity transcript (`core/tests/boundary_parity.rs`,
//! `core/tests/support/boundary/*`, `core/tests/fixtures/boundary/`).
//!
//! The transcript's core-request assertions (matrix drafts, splay, placement,
//! companions, keymap/keycaps, mechanical closures, outline lifecycle,
//! conversions) duplicate the restored typed suites — see the mapping in the
//! commit message — so they are not repeated here. What was unique to the
//! transcript and survives the protocol retirement is:
//!
//! - the archive edge paths (foreign archives, wrong/truncated bytes,
//!   duplicate entries, KiCad layouts, large payloads),
//! - the mirrored-half creation refusals on a fixture without hardware,
//! - the derived-mirror preview/commit/undo/redo/archive-reopen geometry
//!   sequence with its exact values.
//!
//! All three run through the typed `CoreEngine` and `archive` entry points;
//! no JSON envelope or reply `kind` is asserted anywhere below.

use boardstudio_core::archive::{self, ArchiveEntry};
use boardstudio_core::model::{
    EditCommand, EditOperation, EditPhase, MirroredCompanionMode, MirroredHalfMode, Pose2,
    Position, ProjectDoc, SceneDelta, Vec2,
};
use boardstudio_core::{CoreEngine, EditOutcome};
use serde_json::json;
use sha2::{Digest, Sha256};

const STEP_ASSET: &[u8] = b"STEP fixture bytes\n";
const STEP_ASSET_SHA256: &str = "900b068e090cf03c8263fe9f2d1e3aa9c5a7d91ecf8530e60a8257c0aa03a048";
const PAYLOAD_SHA256: &str = "decef75c559cfb399caa8eef4120d22d8320bde71d2cb78820248367dbb6b7de";
const PAYLOAD_LEN: usize = 4 * 1024 * 1024;

fn payload() -> Vec<u8> {
    let mut seed: u32 = 12345;
    (0..PAYLOAD_LEN)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
}

fn project_json() -> String {
    let mut project = serde_json::to_value(ProjectDoc::empty("parity", "Parity")).unwrap();
    project["assets"] = json!([{
        "id": "asset-id", "name": "component.step",
        "mediaType": "model/step", "sha256": STEP_ASSET_SHA256,
    }]);
    project["futureField"] = json!({ "preserve": true });
    project.to_string()
}

fn entry(path: &str, buffer_index: u32) -> ArchiveEntry {
    ArchiveEntry {
        path: path.into(),
        buffer_index,
    }
}

/// The transcript's archive block, through the typed pack/unpack entry points:
/// assets and foreign fields round-trip byte-identical, while wrong bytes,
/// truncation and duplicate entries are refused.
#[test]
fn archive_edges_refuse_bad_inputs_and_round_trip_assets() {
    assert_eq!(hex(STEP_ASSET), STEP_ASSET_SHA256);
    assert_eq!(hex(&payload()), PAYLOAD_SHA256);

    let project = project_json();
    let asset_path = format!("assets/{STEP_ASSET_SHA256}");
    let packed = archive::pack_project(
        &project,
        Some(&json!({ "embedUsedModels": true }).to_string()),
        &[entry(&asset_path, 0)],
        &[STEP_ASSET.to_vec()],
    )
    .expect("pack project with STEP asset");
    let (unpacked_json, _, outputs) = archive::unpack_project(&packed).expect("unpack project");
    assert_eq!(unpacked_json, project);
    assert_eq!(outputs, vec![STEP_ASSET.to_vec()]);

    // Archives from another producer: an old project file without archive
    // metadata unpacks; wrong asset bytes and truncation are refused.
    let old = archive::pack_files(
        &[entry("project.json", 0), entry(&asset_path, 1)],
        &[project.clone().into_bytes(), STEP_ASSET.to_vec()],
    )
    .expect("pack foreign files");
    let (old_json, _, _) = archive::unpack_project(&old).expect("unpack foreign archive");
    assert_eq!(old_json, project);
    let wrong = archive::pack_files(
        &[entry("project.json", 0), entry(&asset_path, 1)],
        &[project.clone().into_bytes(), b"wrong".to_vec()],
    )
    .expect("pack foreign files with wrong bytes");
    archive::unpack_project(&wrong).expect_err("wrong asset bytes are refused");
    let truncated = old[..old.len() - 12].to_vec();
    archive::unpack_project(&truncated).expect_err("truncation is refused");

    // KiCad layouts pack to a single archive; one path twice is refused.
    let kicad = archive::pack_files(
        &[
            entry("BoardStudio.pretty/part.kicad_mod", 0),
            entry("models/component.step", 1),
        ],
        &[b"(footprint \"part\")".to_vec(), STEP_ASSET.to_vec()],
    )
    .expect("pack KiCad layout");
    assert!(!kicad.is_empty(), "the layout packs to archive bytes");
    archive::pack_files(
        &[entry("same", 0), entry("same", 1)],
        &[STEP_ASSET.to_vec(), STEP_ASSET.to_vec()],
    )
    .expect_err("duplicate archive paths are refused");

    // The 4 MiB incompressible payload packs and unpacks.
    let payload = payload();
    let mut document = serde_json::to_value(ProjectDoc::empty("large", "Large")).unwrap();
    document["assets"] = json!([{ "id": "memory-fixture", "sha256": PAYLOAD_SHA256 }]);
    let large = archive::pack_project(
        &document.to_string(),
        None,
        &[entry(&format!("assets/{PAYLOAD_SHA256}"), 0)],
        &[payload],
    )
    .expect("pack large payload");
    archive::unpack_project(&large).expect("unpack large payload");
}

/// The transcript's mirrored-half block: on a fixture with no physical
/// hardware, both creation modes are refused without touching the document.
#[test]
fn mirrored_half_creation_without_source_instance_is_refused_atomically() {
    let mut value = serde_json::to_value(ProjectDoc::empty("mirror-half", "Mirror half")).unwrap();
    value["definitions"] = json!([{ "id": "switch", "name": "Switch", "kind": "switch", "pads": [], "courtyard": [] }]);
    value["parts"] = json!([{ "id": "authored", "reference": "SW1", "definitionId": "switch",
        "side": "front", "pose": { "at": { "x": 2, "y": 3 }, "rotation": 0 } }]);
    value["boards"] = json!([
        { "id": "source", "name": "Source", "partIds": ["authored"],
          "outlineIds": [], "netIds": [], "thickness": 1.6 },
    ]);
    let document: ProjectDoc = serde_json::from_value(value).unwrap();
    let mut engine = CoreEngine::new();
    let opened = engine.open(document).expect("open mirror-half fixture");
    let revision = opened.document.revision;

    for (mode, half_mode) in [
        (
            "new-board",
            MirroredHalfMode::NewBoard {
                board_id: "mirror".into(),
                instance_id: "mirror".into(),
            },
        ),
        (
            "reuse-board",
            MirroredHalfMode::ReuseBoard {
                instance_id: "flipped".into(),
            },
        ),
    ] {
        let operation = EditOperation::CreateMirroredHalf {
            pair_id: "pair".into(),
            source_instance_id: "board".into(),
            mode: half_mode,
            labels: None,
            physical_setup: None,
            companion_mode: MirroredCompanionMode::default(),
            companion_tweak: None,
            mapping: Pose2 {
                at: Vec2::default(),
                rotation: 0.0,
            },
            mounting_hole: None,
        };
        let refusal = engine
            .commit_edit(EditCommand {
                base_revision: revision,
                transaction_id: mode.into(),
                phase: EditPhase::Commit,
                target_ids: vec![],
                operation,
            })
            .unwrap_err();
        assert!(
            refusal.contains("Unknown source physical instance"),
            "{mode}: {refusal}"
        );
        assert_eq!(
            engine.snapshot().expect("snapshot").document,
            opened.document,
            "{mode} refusal changes nothing"
        );
    }
}

fn mirror_document() -> ProjectDoc {
    let mut document =
        serde_json::to_value(ProjectDoc::empty("mirror-boundary", "Mirror")).unwrap();
    document["definitions"] = json!([{ "id": "switch", "name": "Switch", "kind": "switch", "pads": [], "courtyard": [] }]);
    document["parts"] = json!([{ "id": "authored", "reference": "SW1", "definitionId": "switch",
        "side": "front", "pose": { "at": { "x": 2, "y": 3 }, "rotation": 0 } }]);
    document["boards"] = json!([
        { "id": "source", "name": "Source", "partIds": ["authored"],
          "outlineIds": [], "netIds": [], "thickness": 1.6 },
        { "id": "target", "name": "Target", "partIds": [],
          "outlineIds": [], "netIds": [], "thickness": 1.6 },
    ]);
    document["mirroredPairs"] = json!([{ "id": "pair",
        "source": { "kind": "secondBoard", "id": "source" },
        "destination": { "kind": "secondBoard", "id": "target" },
        "mapping": { "at": { "x": 10, "y": 0 }, "rotation": 0 },
        "overrides": [] }]);
    serde_json::from_value(document).unwrap()
}

fn mirror_x(scene: &SceneDelta) -> f64 {
    scene
        .transforms
        .iter()
        .find(|part| part.id == "4/pair/part/authored")
        .unwrap_or_else(|| panic!("missing mirror transform in {:?}", scene.transforms))
        .pose
        .at
        .x
}

fn move_authored(revision: u64, phase: EditPhase, target: &str) -> EditCommand {
    EditCommand {
        base_revision: revision,
        transaction_id: "move".into(),
        phase,
        target_ids: vec![target.into()],
        operation: EditOperation::MoveParts {
            positions: vec![Position {
                id: target.into(),
                at: Vec2 { x: 4.0, y: 3.0 },
            }],
        },
    }
}

/// The transcript's derived-mirror scenario with its exact values, through
/// typed preview/commit/undo/redo plus an archive pack/unpack reopen.
#[test]
fn derived_mirror_preview_commit_undo_redo_and_archive_reopen_keep_exact_geometry() {
    const MIRROR: &str = "4/pair/part/authored";
    let mut engine = CoreEngine::new();
    let opened = engine.open(mirror_document()).expect("open mirror fixture");

    let refusal = engine
        .commit_edit(move_authored(
            opened.document.revision,
            EditPhase::Commit,
            MIRROR,
        ))
        .unwrap_err();
    assert!(
        refusal.contains("edit authored"),
        "mirror targets refuse: {refusal}"
    );

    let EditOutcome::Preview(previewed) = engine
        .apply_edit(move_authored(
            opened.document.revision,
            EditPhase::Preview,
            "authored",
        ))
        .expect("preview move")
    else {
        panic!("expected a preview scene");
    };
    assert_eq!(mirror_x(&previewed), 6.0);
    assert_eq!(
        engine.snapshot().expect("snapshot").document,
        opened.document,
        "preview changes nothing"
    );

    let committed = engine
        .commit_edit(move_authored(
            opened.document.revision,
            EditPhase::Commit,
            "authored",
        ))
        .expect("commit move");
    assert_eq!(committed.document.parts.len(), 1);

    let undone = engine.undo().expect("undo");
    let redone = engine.redo().expect("redo");
    assert_eq!(mirror_x(&undone.scene), 8.0);
    assert_eq!(mirror_x(&redone.scene), 6.0);

    let text = serde_json::to_string(&redone.document).unwrap();
    let packed = archive::pack_project(&text, None, &[] as &[ArchiveEntry], &[] as &[Vec<u8>])
        .expect("pack mirror document");
    let (unpacked_json, _, _) = archive::unpack_project(&packed).expect("unpack mirror document");
    assert_eq!(unpacked_json, text);
    let reopened = engine
        .open(serde_json::from_str(&text).unwrap())
        .expect("reopen mirror document");
    assert_eq!(reopened.document, redone.document);
    assert_eq!(mirror_x(&reopened.scene), 6.0);
    assert_eq!(
        reopened.document.format_version,
        redone.document.format_version
    );
}
