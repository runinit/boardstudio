//! Small builders used by more than one integration test.

use boardstudio_core::CoreEngine;
use boardstudio_core::model::{
    ColumnLayout, Constraint, ConstraintEndpoint, ConstraintRelation, EditOperation, Matrix,
    MatrixAssembly, MatrixCell, MechanicalCriticalFit, MechanicalHardwareSpecification,
    MechanicalOpening, MechanicalOpeningVertex, Mount, MountKind, Operation, OutlineFeature,
    Position, ProjectDoc, RowLayout, SceneDelta, Vec2,
};
use boardstudio_core::outline_edit::{OutlineChange, OutlineEdit, OutlineEditTarget};

fn part_endpoint(id: &str) -> ConstraintEndpoint {
    ConstraintEndpoint::Part { part_id: id.into() }
}
use serde_json::{Value, json};

pub(crate) fn rect(id: &str, center: Vec2, size: Vec2, operation: Operation) -> OutlineFeature {
    serde_json::from_value(json!({
        "id": id, "kind": "rect", "center": center, "size": size,
        "radius": 0, "operation": operation
    }))
    .unwrap()
}

/// One enabled key cell carrying the diode/led companion pair.
pub(crate) fn companion_cell(row: u32, column: u32) -> MatrixCell {
    MatrixCell {
        row,
        column,
        assemblies: vec![
            MatrixAssembly {
                id: "diode".into(),
                definition_id: "diode".into(),
                offset: Vec2 { x: 2.0, y: 5.0 },
                rotation: None,
                side: None,
            },
            MatrixAssembly {
                id: "led".into(),
                definition_id: "led".into(),
                offset: Vec2 { x: -3.0, y: 6.0 },
                rotation: None,
                side: None,
            },
        ],
        ..crate::support::fixture::cell(row, column)
    }
}

/// Move one part to an absolute position.
pub(crate) fn move_key(id: &str, x: f64, y: f64) -> EditOperation {
    EditOperation::MoveParts {
        positions: vec![Position {
            id: id.into(),
            at: Vec2 { x, y },
        }],
    }
}

/// Move several parts to absolute positions.
pub(crate) fn move_parts(moves: &[(&str, f64, f64)]) -> EditOperation {
    EditOperation::MoveParts {
        positions: moves
            .iter()
            .map(|(id, x, y)| Position {
                id: id.to_string(),
                at: Vec2 { x: *x, y: *y },
            })
            .collect(),
    }
}

/// An offset constraint between two parts at rest.
pub(crate) fn offset_constraint(
    id: &str,
    source_part_id: &str,
    target_part_id: &str,
    x: f64,
    y: f64,
) -> Constraint {
    Constraint::Framed {
        id: id.into(),
        source: part_endpoint(source_part_id),
        target: part_endpoint(target_part_id),
        relation: ConstraintRelation::Offset {
            offset: Vec2 { x, y },
            rotation: 0.0,
        },
    }
}

/// Remove parts by id.
pub(crate) fn remove_parts(ids: &[&str]) -> EditOperation {
    EditOperation::RemoveParts {
        ids: ids.iter().map(|id| id.to_string()).collect(),
    }
}

/// Replace the whole document.
pub(crate) fn replace_document(document: ProjectDoc) -> EditOperation {
    EditOperation::ReplaceDocument {
        document: Box::new(document),
    }
}

/// A typed outline edit applying `change` to `target` at `seed`.
///
/// Pure construction shared by the outline suites: each call site keeps
/// its exact target, change and seed inline, and no assertion moves in here.
pub(crate) fn outline_op(
    target: OutlineEditTarget,
    change: OutlineChange,
    seed: u64,
) -> EditOperation {
    EditOperation::ApplyOutlineEdit {
        edit: Box::new(OutlineEdit {
            target,
            change,
            seed,
            reviewed: None,
        }),
    }
}

/// A typed polygonal outline feature anchored to a part or matrix key.
pub(crate) fn anchored_polygon(
    id: &str,
    anchor_part_id: &str,
    points: &[(f64, f64)],
    operation: Operation,
) -> OutlineFeature {
    OutlineFeature::Polygon {
        anchor_part_id: Some(anchor_part_id.into()),
        id: id.into(),
        points: points.iter().map(|(x, y)| Vec2 { x: *x, y: *y }).collect(),
        operation,
    }
}

/// Sparse identity seeds shared by the mechanical monotonicity checks: the
/// stored records carry only an id so allocation must assign fresh ones.
pub(crate) fn sparse_opening(id: &str) -> MechanicalOpening {
    MechanicalOpening {
        id: id.into(),
        vertices: vec![
            MechanicalOpeningVertex {
                id: "vertex-1".into(),
                point: Vec2 { x: 0.0, y: 0.0 },
            },
            MechanicalOpeningVertex {
                id: "vertex-3".into(),
                point: Vec2 { x: 5.0, y: 0.0 },
            },
            MechanicalOpeningVertex {
                id: "vertex-4".into(),
                point: Vec2 { x: 5.0, y: 5.0 },
            },
        ],
        z: 0.0,
        height: 1.0,
        next_vertex_identity: 0,
    }
}

pub(crate) fn sparse_fit(id: &str) -> MechanicalCriticalFit {
    MechanicalCriticalFit {
        id: id.into(),
        part_id: "p".into(),
        label: "fit".into(),
        from: Vec2 { x: 0.0, y: 0.0 },
        to: Vec2 { x: 1.0, y: 0.0 },
        tolerance: "±0.2 mm".into(),
    }
}

pub(crate) fn sparse_hardware(id: &str) -> MechanicalHardwareSpecification {
    MechanicalHardwareSpecification {
        id: id.into(),
        part_id: "p".into(),
        feature_id: "f".into(),
        designation: "screw".into(),
        thread: "M2".into(),
        length: 6.0,
        quantity: 1,
        notes: None,
        tolerance: None,
    }
}

pub(crate) fn sparse_mount(id: &str) -> Mount {
    Mount {
        id: id.into(),
        at: Vec2 { x: 0.0, y: 0.0 },
        kind: MountKind::Hole,
        hole_diameter: 2.5,
        boss_diameter: None,
        height: None,
    }
}

/// One scene cell of a typed matrix projection.
#[track_caller]
pub(crate) fn typed_scene_cell<'a>(
    scene: &'a boardstudio_core::model::SceneDelta,
    matrix: &str,
    row: u32,
    column: u32,
) -> &'a boardstudio_core::model::MatrixSceneCell {
    crate::support::fixture::matrix_scene(scene, matrix)
        .cells
        .iter()
        .find(|cell| cell.row == row && cell.column == column)
        .unwrap_or_else(|| panic!("missing cell ({row},{column}) in {matrix}"))
}

/// Assert a typed scene cell pose within 1e-9, pinning the carried geometry.
#[track_caller]
pub(crate) fn assert_typed_cell(
    scene: &boardstudio_core::model::SceneDelta,
    matrix: &str,
    row: u32,
    column: u32,
    x: f64,
    y: f64,
    rotation: f64,
) {
    let cell = typed_scene_cell(scene, matrix, row, column);
    let (ax, ay, ar) = (cell.pose.at.x, cell.pose.at.y, cell.pose.rotation);
    assert!(
        (ax - x).abs() < 1e-9 && (ay - y).abs() < 1e-9 && (ar - rotation).abs() < 1e-9,
        "cell {matrix}({row},{column}): expected ({x}, {y}, {rotation}), got ({ax}, {ay}, {ar})"
    );
}

/// The scene pose of one matrix key inside JSON scene projections.
pub(crate) fn scene_pose(scenes: &Value, matrix: &str, row: u64, column: u64) -> (f64, f64, f64) {
    let scene = scenes
        .as_array()
        .unwrap()
        .iter()
        .find(|scene| scene["matrixId"] == matrix)
        .unwrap_or_else(|| panic!("missing scene {matrix}"));
    let cell = scene["cells"]
        .as_array()
        .unwrap()
        .iter()
        .find(|cell| cell["row"] == row && cell["column"] == column)
        .unwrap_or_else(|| panic!("missing cell ({row},{column}) in {scene}"));
    (
        cell["pose"]["at"]["x"].as_f64().unwrap(),
        cell["pose"]["at"]["y"].as_f64().unwrap(),
        cell["pose"]["rotation"].as_f64().unwrap(),
    )
}

/// Open a JSON document on a fresh engine through the typed entry point.
/// Ok carries the engine with `{"scene", "document"}`; Err carries the refusal.
#[track_caller]
pub(crate) fn open_value_engine(document: Value) -> Result<(CoreEngine, Value), String> {
    let document: ProjectDoc = serde_json::from_value(document).expect("test document model");
    let mut engine = CoreEngine::new();
    engine.open(document).map(|committed| {
        (
            engine,
            serde_json::json!({
                "scene": serde_json::to_value(&committed.scene).expect("scene JSON"),
                "document": serde_json::to_value(&committed.document).expect("document JSON"),
            }),
        )
    })
}

/// Request the draft matrix projection for already-opened matrices.
/// Returns the projection revision with `{"revision", "matrixScenes"}`.
#[track_caller]
pub(crate) fn draft_projection(engine: &mut CoreEngine, matrices: &Value) -> Value {
    let matrices: Vec<Matrix> =
        serde_json::from_value(matrices.clone()).expect("test matrices model");
    let (revision, scenes) = engine
        .project_matrices(0, matrices)
        .expect("draft projection");
    serde_json::json!({"revision": revision, "matrixScenes": scenes})
}

/// Resolve a modules document against the shared host board, asserting success.
/// Returns the typed resolution as JSON (the retired reply's `result` payload).
#[track_caller]
pub(crate) fn resolve_modules(document: &Value) -> Value {
    let document: ProjectDoc =
        serde_json::from_value(document.clone()).expect("test document model");
    let resolution = CoreEngine::resolve_modules(&document, "host", None).expect("modules resolve");
    serde_json::to_value(&resolution).expect("modules JSON")
}

/// Run an `import-module-board` artifact import, asserting success.
/// Returns the imported definition as JSON (the retired reply's `result`).
#[track_caller]
pub(crate) fn import_module_board(
    definition_id: &str,
    name: &str,
    source: &str,
    provenance: &Value,
    family: &str,
    variant: &str,
    repair: Option<&str>,
) -> Value {
    use boardstudio_core::model::{HardwareSource, ModuleCircuitRepair};
    let provenance: HardwareSource =
        serde_json::from_value(provenance.clone()).expect("test provenance model");
    let repair: Option<ModuleCircuitRepair> =
        repair.map(|name| serde_json::from_value(json!(name)).expect("test repair model"));
    let definition = boardstudio_core::artifact::import_module_board(
        source,
        definition_id,
        name,
        provenance,
        family.into(),
        variant.into(),
        repair,
    )
    .expect("module board imports");
    serde_json::to_value(&definition).expect("module definition JSON")
}

/// A document layout record on the shared host board with no loose parts.
pub(crate) fn layout_record(matrix_ids: &[&str]) -> Value {
    json!({"id": "layout", "name": "Layout", "boardId": "board",
        "matrixIds": matrix_ids, "partIds": []})
}

/// A copy of a wire document with its constraint list cleared.
pub(crate) fn unconstrained(mut document: Value) -> Value {
    document["constraints"] = json!([]);
    document
}

/// Resize `matrix.column_layout` to hold `values`, reset every record's field, then assign `values`.
pub(crate) fn set_column_layout<T>(
    matrix: &mut Matrix,
    values: Vec<T>,
    reset: fn(&mut ColumnLayout),
    set: fn(&mut ColumnLayout, T),
) {
    matrix.column_layout.resize_with(
        values.len().max(matrix.column_layout.len()),
        Default::default,
    );
    for record in &mut matrix.column_layout {
        reset(record);
    }
    for (record, value) in matrix.column_layout.iter_mut().zip(values) {
        set(record, value);
    }
}

/// Resize `matrix.row_layout` to hold `values`, reset every record's field, then assign `values`.
pub(crate) fn set_row_layout<T>(
    matrix: &mut Matrix,
    values: Vec<T>,
    reset: fn(&mut RowLayout),
    set: fn(&mut RowLayout, T),
) {
    matrix
        .row_layout
        .resize_with(values.len().max(matrix.row_layout.len()), Default::default);
    for record in &mut matrix.row_layout {
        reset(record);
    }
    for (record, value) in matrix.row_layout.iter_mut().zip(values) {
        set(record, value);
    }
}

pub(crate) fn set_column_splay(matrix: &mut Matrix, values: Vec<f64>) {
    set_column_layout(matrix, values, |r| r.splay = 0.0, |r, v| r.splay = v);
}

pub(crate) fn set_column_stagger(matrix: &mut Matrix, values: Vec<f64>) {
    set_column_layout(matrix, values, |r| r.stagger = 0.0, |r, v| r.stagger = v);
}

pub(crate) fn set_column_offsets(matrix: &mut Matrix, values: Vec<Vec2>) {
    set_column_layout(
        matrix,
        values,
        |r| r.offset = Vec2::default(),
        |r, v| r.offset = v,
    );
}

pub(crate) fn set_column_splay_origins(matrix: &mut Matrix, values: Vec<Option<Vec2>>) {
    let resolved: Vec<Vec2> = values.into_iter().map(|v| v.unwrap_or_default()).collect();
    set_column_layout(
        matrix,
        resolved,
        |r| r.splay_origin = Vec2::default(),
        |r, v| r.splay_origin = v,
    );
}

pub(crate) fn set_row_offsets(matrix: &mut Matrix, values: Vec<Vec2>) {
    set_row_layout(
        matrix,
        values,
        |r| r.offset = Vec2::default(),
        |r, v| r.offset = v,
    );
}

/// Shared 1x1 matrix fixture with diode (follows), led (authored), and sensor (constrained) companions.
pub(crate) fn companion_fixture() -> (CoreEngine, SceneDelta, ProjectDoc) {
    use super::{commit_edit, open_engine};
    use crate::support::fixture;

    let mut doc = ProjectDoc::empty("companions", "Companions");
    doc.definitions = fixture::companion_definitions();
    doc.parts.push(fixture::part("anchor", "switch", "ANCHOR"));
    let (mut engine, _, doc) = open_engine(doc);
    let mut matrix = fixture::matrix("main", 1, 1);
    matrix.cells = vec![MatrixCell {
        assemblies: vec![
            MatrixAssembly {
                id: "diode".into(),
                definition_id: "diode".into(),
                offset: Vec2 { x: 2.0, y: 5.0 },
                rotation: None,
                side: None,
            },
            MatrixAssembly {
                id: "led".into(),
                definition_id: "led".into(),
                offset: Vec2 { x: -3.0, y: 6.0 },
                rotation: None,
                side: None,
            },
            MatrixAssembly {
                id: "sensor".into(),
                definition_id: "sensor".into(),
                offset: Vec2 { x: 1.0, y: -4.0 },
                rotation: None,
                side: None,
            },
        ],
        ..fixture::cell(0, 0)
    }];
    let (_, mut doc) = commit_edit(&mut engine, &doc, fixture::set_matrix(matrix));
    doc.constraints.push(Constraint::Framed {
        id: "sensor-anchor".into(),
        source: part_endpoint("anchor"),
        target: part_endpoint("matrix/main/r0c0/sensor"),
        relation: ConstraintRelation::Offset {
            offset: Vec2 { x: 1.0, y: -4.0 },
            rotation: 0.0,
        },
    });
    let (mut engine, _, doc) = open_engine(doc);
    let (scene, doc) = commit_edit(
        &mut engine,
        &doc,
        move_key("matrix/main/r0c0/led", -10.0, 8.0),
    );
    (engine, scene, doc)
}
