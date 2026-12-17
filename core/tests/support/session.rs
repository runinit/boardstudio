//! Typed Core sessions and reply assertions used by integration tests.

use super::fixture;
use boardstudio_core::mechanical::change::{
    MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalTarget,
};
use boardstudio_core::{CommittedScene, CoreEngine, EditOutcome, model::*};
use serde_json::Value;

#[path = "builders.rs"]
pub(crate) mod builders;

pub(crate) fn board_target() -> MechanicalTarget {
    MechanicalTarget::Board {
        board_id: "board".into(),
    }
}

pub(crate) fn instance_target(id: &str) -> MechanicalTarget {
    MechanicalTarget::Instance {
        instance_id: id.into(),
    }
}

pub(crate) fn dimension_change(field: MechanicalDimension, value: f64) -> MechanicalChange {
    MechanicalChange::SetDimension { field, value }
}

pub(crate) fn commit_to(
    engine: &mut CoreEngine,
    id: &str,
    revision: u64,
    target_ids: &[&str],
    operation: serde_json::Value,
) -> Result<serde_json::Value, String> {
    fixture::commit_json(engine, id, revision, target_ids, operation)
}

pub(crate) fn mechanical_edit(
    target: MechanicalTarget,
    change: MechanicalChange,
    with_template: bool,
) -> MechanicalEdit {
    MechanicalEdit {
        target,
        change,
        mounting_hole: with_template.then(|| Box::new(fixture::mounting_hole())),
    }
}

pub(crate) struct TestDir(std::path::PathBuf);

impl TestDir {
    pub(crate) fn join(&self, name: &str) -> std::path::PathBuf {
        self.0.join(name)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("Failed to clean {}: {error}", self.0.display());
        }
    }
}

pub(crate) fn temp_dir(label: &str) -> TestDir {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    loop {
        let directory = std::env::temp_dir().join(format!(
            "boardstudio-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        match std::fs::create_dir(&directory) {
            Ok(()) => return TestDir(directory),
            // Never claim an existing directory after PID reuse.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("Failed to create {}: {error}", directory.display()),
        }
    }
}

#[derive(Default)]
pub(crate) struct Session(CoreEngine);

impl Session {
    #[track_caller]
    pub fn opened(document: ProjectDoc) -> (Self, SceneDelta, ProjectDoc) {
        let mut session = Self::default();
        let (scene, document) = fixture::scene_and_document(session.open(document));
        (session, scene, document)
    }

    pub fn open(&mut self, document: ProjectDoc) -> Result<CommittedScene, String> {
        self.0.open(document)
    }

    pub fn commit(
        &mut self,
        revision: u64,
        operation: EditOperation,
    ) -> Result<CommittedScene, String> {
        self.0.commit_edit(EditCommand {
            base_revision: revision,
            transaction_id: "edit".into(),
            phase: EditPhase::Commit,
            target_ids: vec![],
            operation,
        })
    }

    pub fn preview(
        &mut self,
        revision: u64,
        operation: EditOperation,
    ) -> Result<EditOutcome, String> {
        self.edit(revision, EditPhase::Preview, operation)
    }

    /// Apply a fully-formed edit command, preserving its transaction identity.
    pub fn apply(&mut self, command: EditCommand) -> Result<EditOutcome, String> {
        self.0.apply_edit(command)
    }

    fn edit(
        &mut self,
        revision: u64,
        phase: EditPhase,
        operation: EditOperation,
    ) -> Result<EditOutcome, String> {
        self.0
            .apply_edit(fixture::edit("edit", "edit", revision, phase, operation))
    }

    pub fn undo(&mut self) -> Result<CommittedScene, String> {
        self.0.undo()
    }

    pub fn redo(&mut self) -> Result<CommittedScene, String> {
        self.0.redo()
    }

    #[track_caller]
    pub fn snapshot(&mut self) -> ProjectDoc {
        fixture::document(self.0.snapshot())
    }

    /// Open a document on a fresh session and return only its scene.
    /// Covers the one-shot `scene(Session::default().open(doc))` projections.
    #[track_caller]
    pub fn projected(document: ProjectDoc) -> SceneDelta {
        fixture::scene(Self::default().open(document))
    }

    /// Commit a mechanical change with the mounting-hole template at the
    /// session revision.
    pub fn commit_mechanical(
        &mut self,
        target: MechanicalTarget,
        change: MechanicalChange,
    ) -> Result<CommittedScene, String> {
        let base_revision = self.rev();
        self.commit(
            base_revision,
            EditOperation::ApplyMechanicalEdit {
                edit: Box::new(mechanical_edit(target, change, true)),
            },
        )
    }

    pub fn rev(&mut self) -> u64 {
        self.snapshot().revision
    }
}

/// Open a document on a fresh engine, returning the engine alongside the
/// projected scene and document. Used by tests that drive `CoreEngine`
/// directly instead of through [`Session`].
pub(crate) fn open_engine(document: ProjectDoc) -> (CoreEngine, SceneDelta, ProjectDoc) {
    let mut engine = CoreEngine::new();
    let (scene, document) = fixture::scene_and_document(engine.open(document));
    (engine, scene, document)
}

/// Commit an operation at the document revision, returning the new scene and
/// document. Used by tests that drive `CoreEngine` directly.
pub(crate) fn commit_edit(
    engine: &mut CoreEngine,
    doc: &ProjectDoc,
    operation: EditOperation,
) -> (SceneDelta, ProjectDoc) {
    fixture::scene_and_document(engine.commit_edit(fixture::commit(
        "edit",
        "edit",
        doc.revision,
        operation,
    )))
}

#[track_caller]
pub(crate) fn changed(result: &Result<CommittedScene, String>) -> &[String] {
    match result {
        Ok(committed) => &committed.scene.changed_ids,
        Err(message) => panic!("expected committed edit, got {message}"),
    }
}

#[track_caller]
pub(crate) fn error(result: &Result<CommittedScene, String>) -> &str {
    match result {
        Err(message) => message,
        Ok(_) => panic!("expected an error"),
    }
}

#[track_caller]
pub(crate) fn one_id(result: &Result<CommittedScene, String>, prefix: &str) -> String {
    let ids: Vec<_> = changed(result)
        .iter()
        .filter(|id| id.starts_with(prefix))
        .collect();
    assert_eq!(ids.len(), 1, "expected one {prefix} id in {ids:?}");
    ids[0].clone()
}

pub(crate) fn collect_ids<'a, T: 'a>(
    items: impl IntoIterator<Item = &'a T>,
    id: impl Fn(&T) -> &String,
) -> Vec<String> {
    items.into_iter().map(|item| id(item).clone()).collect()
}

/// A unibody document with one board and its mechanical configuration.
/// Covers the mechanical and identity documents previously built inline.
pub(crate) fn mechanical_doc(id: &str, name: &str) -> ProjectDoc {
    let mut document = ProjectDoc::empty(id, name);
    document.boards.push(fixture::board("board", "Board"));
    document.mechanical = Some(fixture::mechanical("board"));
    document
}

/// A mechanical configuration with an explicitly empty opening list so sparse
/// imported identities seed the high-water mark instead of initializing it.
pub(crate) fn sparse_configuration(board_id: &str) -> MechanicalConfiguration {
    let mut configuration = fixture::mechanical(board_id);
    configuration.openings = Some(vec![]);
    configuration
}

/// [`mechanical_doc`] with an explicitly empty opening list so sparse
/// imported identities seed the high-water mark instead of initializing it.
pub(crate) fn sparse_mechanical_doc(id: &str, name: &str) -> ProjectDoc {
    let mut document = mechanical_doc(id, name);
    document.mechanical.as_mut().unwrap().openings = Some(vec![]);
    document
}

/// One physical board instance with its own mechanical configuration.
/// Unifies the paired-owner constructors previously duplicated per suite.
pub(crate) fn paired_instance(
    id: &str,
    board_id: &str,
    role: &str,
    mechanical: Option<MechanicalConfiguration>,
    construction_ownership: MechanicalConstructionOwnership,
) -> PhysicalBoardInstance {
    PhysicalBoardInstance {
        id: id.into(),
        name: id.into(),
        board_id: board_id.into(),
        half: id.into(),
        role: role.into(),
        flipped: false,
        controller_part_id: None,
        mechanical,
        construction_ownership,
        mechanical_disabled: false,
        mechanical_identity_reservation: None,
    }
}

/// The stored identities of one mechanical namespace.
/// Covers the per-kind id-list helpers previously repeated per suite.
pub(crate) fn mechanical_ids(document: &ProjectDoc, kind: &str) -> Vec<String> {
    let configuration = document.mechanical.as_ref().unwrap();
    match kind {
        "opening" => collect_ids(configuration.openings.iter().flatten(), |item| &item.id),
        "vertex" => configuration
            .openings
            .iter()
            .flatten()
            .flat_map(|opening| opening.vertices.iter())
            .map(|vertex| vertex.id.clone())
            .collect(),
        "fit" => collect_ids(configuration.critical_fits.iter().flatten(), |item| {
            &item.id
        }),
        "hardware" => collect_ids(configuration.hardware.iter().flatten(), |item| &item.id),
        "mount" => collect_ids(&configuration.mounts, |item| &item.id),
        other => panic!("unknown mechanical identity kind {other}"),
    }
}

/// The effective inputs of both `left` and `right` halves.
/// Covers the repeated paired `instance_inputs` sequences.
pub(crate) fn both_instance_inputs(
    document: &ProjectDoc,
) -> (
    boardstudio_core::mechanical::MechanicalInputs,
    boardstudio_core::mechanical::MechanicalInputs,
) {
    use boardstudio_core::mechanical::effective_inputs;
    let inputs = |id: &str| {
        effective_inputs(document, &[], &instance_target(id))
            .unwrap_or_else(|error| panic!("effective mechanical inputs for {id}: {error:?}"))
    };
    (inputs("left"), inputs("right"))
}

/// Open the shared mounted-module host document on a fresh engine.
/// Covers the repeated open-the-host-document test setups.
#[track_caller]
pub(crate) fn module_engine() -> CoreEngine {
    let mut engine = CoreEngine::new();
    let document: ProjectDoc =
        serde_json::from_value(crate::support::query::module_host_document())
            .expect("host document model");
    engine.open(document).expect("host document opens");
    engine
}

/// The snapshot's document as JSON, without the reply envelope.
#[track_caller]
pub(crate) fn snapshot_doc(engine: &mut CoreEngine) -> Value {
    serde_json::to_value(fixture::document(engine.snapshot())).expect("snapshot document JSON")
}

/// Resolve a mechanical document against explicit contours through the typed
/// engine entry point, returning its assembly as JSON.
#[track_caller]
pub(crate) fn resolve_request(request: Value) -> Value {
    let document: ProjectDoc =
        serde_json::from_value(request["document"].clone()).expect("resolve document model");
    let contours: Vec<Contour> =
        serde_json::from_value(request["contours"].clone()).expect("resolve contours model");
    serde_json::to_value(CoreEngine::resolve_mechanical(&document, &contours))
        .expect("assembly JSON")
}

/// Resolve a mechanical document against explicit contours, returning its
/// assembly as JSON. Covers the repeated `resolve-mechanical`
/// sequences in the mounted-module suites.
#[track_caller]
pub(crate) fn resolve_case(document: &Value, contours: impl serde::Serialize) -> Value {
    let contours: Vec<Contour> =
        serde_json::from_value(serde_json::to_value(&contours).expect("contours JSON"))
            .expect("resolve contours model");
    let document: ProjectDoc =
        serde_json::from_value(document.clone()).expect("resolve document model");
    serde_json::to_value(CoreEngine::resolve_mechanical(&document, &contours))
        .expect("assembly JSON")
}

/// Resolve a mechanical document against a `width` x `height` contour.
/// Covers the repeated `resolve-mechanical` request sequences.
#[track_caller]
pub(crate) fn resolve_mechanical(document: Value, width: f64, height: f64) -> Value {
    resolve_request(
        serde_json::json!({"kind": "resolve-mechanical", "id": "resolve",
        "document": document, "contours": [{"hole": false, "points": [
            {"x": 0, "y": 0}, {"x": width, "y": 0},
            {"x": width, "y": height}, {"x": 0, "y": height}]}]}),
    )
}

/// Run a KiCad CLI command, asserting success.
/// Shares the `kicad-cli` invocation previously duplicated per suite.
#[track_caller]
pub(crate) fn run_kicad_cli(arguments: &[&str]) {
    let output = crate::support::kicad_command("kicad-cli")
        .args(arguments)
        .output()
        .expect("kicad-cli (KiCad 10) is required for the KiCad integration checks");
    assert!(
        output.status.success(),
        "kicad-cli {arguments:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Whether KiCad 10 parses generated boards.
pub(crate) fn kicad10_available() -> bool {
    crate::support::kicad_command("kicad-cli")
        .arg("version")
        .output()
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .trim()
                .starts_with("10.")
        })
        .unwrap_or(false)
}

/// Whether KiCad 10 parses an exported board, via `pcb export stats`.
#[track_caller]
pub(crate) fn kicad_board_parses(content: &str) -> bool {
    let directory = temp_dir("generator-kicad");
    let board = directory.join("main.kicad_pcb");
    std::fs::write(&board, content).unwrap();
    let report = directory.join("stats.json");
    let status = crate::support::kicad_command("kicad-cli")
        .args(["pcb", "export", "stats", "--format", "json", "--output"])
        .arg(&report)
        .arg(&board)
        .output()
        .unwrap();
    status.status.success()
}
