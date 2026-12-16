//! Matrix projection: generated keys and their companions (diodes, LEDs).
//!
//! Where things live (search the names; line numbers drift):
//! - Edits: the `SetMatrix`, `SetMatrixSplay`, `SetMatrixPlacement` and `MoveParts` arms of
//!   `apply` in lib.rs.
//! - Key geometry: `location`, `column_rotation`, `column_basis` here; `splay::update` and
//!   `placement::update` compute the changed matrix.
//! - Companion modes, in the order the solver applies them (`layout::companion_mode`
//!   classifies, `layout::assembly_placements` feeds the solver):
//!   1. constrained: an explicit `Constraint` targets the companion (`constraint_pose` in
//!      constraints.rs);
//!   2. authored: `layoutOverride == 1` (`OVERRIDE`, `mark_override`) keeps the pose;
//!      `placement::carrying_authored_companions` carries it with its key on splay and
//!      placement edits (`SetMatrix` edits: ticket 144);
//!   3. following: generated from the key by `project_matrix` here; the solver places it with
//!      `follow_pose` in constraints.rs.
//! - Key moves: `layout::move_keys`. Linked halves project from document pairs.
//! - Tests: `core/tests/matrix_companions.rs`, `matrix_placement.rs`, `splay_companions.rs`.

pub mod anchors;
pub mod deletion;
pub mod evaluation;
pub mod kernel;
use crate::model::{
    Matrix, MatrixCell, MatrixColumnBasis, MatrixScene, MatrixSceneCell, OutlineFeature, Part, Pin,
    Pose2, ProjectDoc, Side, Vec2,
};
use serde_json::json;
pub mod layout;
pub mod part_anchors;
pub mod placement;
pub mod splay;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_MATRIX_PARTS: u32 = 4096;
pub const OVERRIDE: &str = "layoutOverride";
const DEFAULT_EDGE_GAP_MM: f64 = 1.0;
const SWITCH_ROW_PAD: &str = "one";
const SWITCH_COLUMN_PAD: &str = "two";

fn matrix_terminal_pad_ids(definition: &crate::model::PartDefinition, row: bool) -> Vec<String> {
    if let Some(press) = definition
        .input_profile
        .as_ref()
        .and_then(|p| p.press.as_ref())
    {
        let role = if row { &press.row } else { &press.column };
        return definition.terminals.get(role).cloned().unwrap_or_else(|| {
            definition
                .pads
                .iter()
                .filter(|p| &p.id == role || &p.number == role)
                .map(|p| p.id.clone())
                .collect()
        });
    }
    let ids = if let Some(terminals) = &definition.matrix_terminals {
        let name = if row {
            &terminals.row
        } else {
            &terminals.column
        };
        definition.terminals.get(name).cloned().unwrap_or_default()
    } else {
        let default_pad = if row {
            SWITCH_ROW_PAD
        } else {
            SWITCH_COLUMN_PAD
        };
        if definition.pads.iter().any(|pad| pad.id == default_pad) {
            vec![default_pad.into()]
        } else {
            vec![]
        }
    };
    ids.into_iter()
        .filter(|id| definition.pads.iter().any(|pad| &pad.id == id))
        .collect()
}

pub use boardstudio_model::matrix::{companion_id, member_id};

fn companion_pose(key: Pose2, assembly: &crate::model::MatrixAssembly) -> Pose2 {
    let (sin, cos) = key.rotation.to_radians().sin_cos();
    // Preserve materialization's arithmetic order: regrouping changes persisted pose bits.
    Pose2 {
        at: Vec2 {
            x: key.at.x + assembly.offset.x * cos - assembly.offset.y * sin,
            y: key.at.y + assembly.offset.x * sin + assembly.offset.y * cos,
        },
        rotation: key.rotation + assembly.rotation.unwrap_or(0.0),
    }
}

fn cell_members(matrix: &Matrix) -> BTreeMap<(u32, u32), String> {
    let cells: BTreeMap<_, _> = matrix
        .cells
        .iter()
        .map(|cell| ((cell.row, cell.column), cell))
        .collect();
    let mut members = BTreeMap::new();
    for row in 0..matrix.rows {
        for column in 0..matrix.columns {
            if cells
                .get(&(row, column))
                .is_some_and(|cell| !cell.enabled || cell.deleted)
            {
                continue;
            }
            let id = member_id(&matrix.id, row, column);
            members.insert((row, column), id);
        }
    }
    members
}

pub fn default_cell(row: u32, column: u32) -> MatrixCell {
    MatrixCell {
        shift: None,
        bend: None,
        deleted: false,
        row,
        column,
        enabled: true,
        definition_id: None,
        variant: None,
        offset: None,
        rotation: None,
        assemblies: vec![],
        assemblies_local: None,
    }
}

pub fn cell_mut(matrix: &mut Matrix, row: u32, column: u32) -> &mut MatrixCell {
    if let Some(index) = matrix
        .cells
        .iter()
        .position(|cell| cell.row == row && cell.column == column)
    {
        &mut matrix.cells[index]
    } else {
        matrix.cells.push(default_cell(row, column));
        let last = matrix.cells.len() - 1;
        &mut matrix.cells[last]
    }
}

// Record deletions in the parametric source before cleaning up generated parts.
pub fn removed_members(doc: &mut ProjectDoc, requested: &[String]) -> Vec<String> {
    let mut removed: BTreeSet<String> = requested.iter().cloned().collect();
    for matrix in &mut doc.matrices {
        let members = cell_members(matrix);
        for row in 0..matrix.rows {
            for column in 0..matrix.columns {
                let id = members
                    .get(&(row, column))
                    .cloned()
                    .unwrap_or_else(|| member_id(&matrix.id, row, column));
                let prefix = format!("{id}/");
                if !requested
                    .iter()
                    .any(|part| part == &id || part.starts_with(&prefix))
                {
                    continue;
                }
                let cell = cell_mut(matrix, row, column);
                if requested.contains(&id) {
                    cell.enabled = false;
                    cell.deleted = true;
                    removed.extend(
                        matrix
                            .part_ids
                            .iter()
                            .filter(|part| part.starts_with(&prefix))
                            .cloned(),
                    );
                } else {
                    cell.assemblies
                        .retain(|assembly| !requested.contains(&companion_id(&id, &assembly.id)));
                }
            }
        }
    }
    removed.into_iter().collect()
}

fn validate_matrix_projection(
    matrix: &Matrix,
    doc: &ProjectDoc,
) -> Result<kernel::MatrixLayout, String> {
    if matrix.id.is_empty()
        || !matrix
            .id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err("Matrix ID must use letters, digits, _ or -".into());
    }
    valid_dimensions(matrix)?;
    if !matrix.pitch.x.is_finite()
        || !matrix.pitch.y.is_finite()
        || matrix.pitch.x <= 0.0
        || matrix.pitch.y <= 0.0
        || !matrix.origin.x.is_finite()
        || !matrix.origin.y.is_finite()
        || matrix.rotation.is_some_and(|angle| !angle.is_finite())
    {
        return Err("Matrix pitch, origin or rotation is invalid".into());
    }
    if !doc
        .definitions
        .iter()
        .any(|def| def.id == matrix.definition_id)
    {
        return Err(format!("Unknown definition {}", matrix.definition_id));
    }
    // Keep legacy definitions compatible; explicitly described inputs must be suitable keys.
    for id in std::iter::once(&matrix.definition_id).chain(
        matrix
            .cells
            .iter()
            .filter(|cell| cell.enabled && !cell.deleted)
            .filter_map(|cell| cell.definition_id.as_ref()),
    ) {
        if let Some(def) = doc.definitions.iter().find(|def| &def.id == id)
            && (def.input_profile.is_some() || crate::inputs::profile(def).rotary.is_some())
        {
            crate::inputs::validate_matrix_input(def)
                .map_err(|error| format!("{}: {error}", def.name))?;
        }
    }
    if matrix.cells.len() > (matrix.rows * matrix.columns) as usize {
        return Err("Matrix cells exceed dimensions".into());
    }
    let projection = validated_world_projection(matrix)?;
    let gap = matrix.edge_gap.unwrap_or(Vec2 {
        x: DEFAULT_EDGE_GAP_MM,
        y: DEFAULT_EDGE_GAP_MM,
    });
    if !gap.x.is_finite()
        || !gap.y.is_finite()
        || gap.x < 0.0
        || gap.y < 0.0
        || gap.x >= matrix.pitch.x
        || gap.y >= matrix.pitch.y
    {
        return Err("Matrix edge gap must be nonnegative and smaller than pitch".into());
    }
    let finite = |point: &Vec2| point.x.is_finite() && point.y.is_finite();
    let mut cells = BTreeSet::new();
    for cell in &matrix.cells {
        if cell.row >= matrix.rows
            || cell.column >= matrix.columns
            || !cells.insert((cell.row, cell.column))
        {
            return Err("Matrix cell coordinate is invalid or duplicated".into());
        }
        if cell.offset.as_ref().is_some_and(|point| !finite(point))
            || cell.rotation.is_some_and(|rotation| !rotation.is_finite())
        {
            return Err("Matrix cell transform is invalid".into());
        }
        if cell
            .definition_id
            .as_ref()
            .is_some_and(|id| !doc.definitions.iter().any(|def| &def.id == id))
        {
            return Err("Matrix cell definition is missing".into());
        }
        let mut assemblies = BTreeSet::new();
        for assembly in &cell.assemblies {
            if !assembly
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                || assembly.id.is_empty()
                || !assemblies.insert(&assembly.id)
                || !finite(&assembly.offset)
                || assembly
                    .rotation
                    .is_some_and(|rotation| !rotation.is_finite())
                || !doc
                    .definitions
                    .iter()
                    .any(|def| def.id == assembly.definition_id)
            {
                return Err("Matrix assembly is invalid".into());
            }
        }
    }
    Ok(projection)
}

fn with_document_frame(
    matrix: &Matrix,
    doc: &ProjectDoc,
    world: kernel::MatrixLayout,
) -> Result<kernel::MatrixLayout, String> {
    if matrix.anchor.is_some() || layout::half_offset(doc, &matrix.id).is_some() {
        evaluated(matrix, doc)
    } else {
        Ok(world)
    }
}

pub fn evaluated(matrix: &Matrix, doc: &ProjectDoc) -> Result<kernel::MatrixLayout, String> {
    evaluation::evaluate(matrix, doc)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectionMode {
    Actual,
    Draft,
}

/// Must run before any work proportional to rows or columns.
pub fn valid_dimensions(matrix: &Matrix) -> Result<(), String> {
    if matrix.rows == 0
        || matrix.columns == 0
        || matrix
            .rows
            .checked_mul(matrix.columns)
            .is_none_or(|count| count > MAX_MATRIX_PARTS)
    {
        return Err("Matrix dimensions are invalid or exceed the part limit".into());
    }
    Ok(())
}

pub fn valid_projection_matrix(matrix: &Matrix) -> Result<(), String> {
    validated_world_projection(matrix).map(|_| ())
}

fn validated_world_projection(matrix: &Matrix) -> Result<kernel::MatrixLayout, String> {
    valid_dimensions(matrix)?;
    let gap = matrix.edge_gap.unwrap_or(Vec2 {
        x: DEFAULT_EDGE_GAP_MM,
        y: DEFAULT_EDGE_GAP_MM,
    });
    if !gap.x.is_finite()
        || !gap.y.is_finite()
        || gap.x < 0.0
        || gap.y < 0.0
        || gap.x >= matrix.pitch.x
        || gap.y >= matrix.pitch.y
    {
        return Err("Matrix edge gap must be nonnegative and smaller than pitch".into());
    }
    kernel::evaluate(&evaluation::input(matrix), kernel::RawAnchorContext::World)
        .map_err(str::to_owned)
}

pub fn project_matrix(
    matrix: &Matrix,
    doc: &ProjectDoc,
    mode: ProjectionMode,
) -> Result<MatrixScene, String> {
    project_evaluated(matrix, doc, mode, evaluated(matrix, doc)?)
}

/// Structural validation produces a world layout. Applying a document frame
/// and projecting member poses can still fail independently.
pub struct ValidatedMatrix<'a> {
    matrix: &'a Matrix,
    doc: &'a ProjectDoc,
    world: kernel::MatrixLayout,
}

pub fn validated_matrix<'a>(
    matrix: &'a Matrix,
    doc: &'a ProjectDoc,
) -> Result<ValidatedMatrix<'a>, String> {
    Ok(ValidatedMatrix {
        matrix,
        doc,
        world: validate_matrix_projection(matrix, doc)?,
    })
}

impl ValidatedMatrix<'_> {
    pub fn project(self) -> Result<MatrixScene, String> {
        project_evaluated(
            self.matrix,
            self.doc,
            ProjectionMode::Actual,
            with_document_frame(self.matrix, self.doc, self.world)?,
        )
    }
}

fn project_evaluated(
    matrix: &Matrix,
    doc: &ProjectDoc,
    mode: ProjectionMode,
    evaluated: kernel::MatrixLayout,
) -> Result<MatrixScene, String> {
    let by_id: BTreeMap<_, _> = if mode == ProjectionMode::Actual {
        doc.parts
            .iter()
            .map(|part| (part.id.as_str(), part))
            .collect()
    } else {
        BTreeMap::new()
    };
    let cells: BTreeMap<_, _> = matrix
        .cells
        .iter()
        .map(|cell| ((cell.row, cell.column), cell))
        .collect();
    let mut projected = Vec::with_capacity((matrix.rows * matrix.columns) as usize);
    for row in 0..matrix.rows {
        for column in 0..matrix.columns {
            let cell = cells.get(&(row, column)).copied();
            if cell.is_some_and(|item| item.deleted) {
                continue;
            }
            let enabled = cell.is_none_or(|item| item.enabled);
            let geometry = evaluated
                .cell(row as usize, column as usize)
                .ok_or("Matrix cell is out of bounds")?;
            let member = (enabled && mode == ProjectionMode::Actual)
                .then(|| member_id(&matrix.id, row, column))
                .and_then(|id| by_id.get(id.as_str()).map(|part| (id, part.pose)));
            let (member_id, pose) = match member {
                Some((id, pose)) => (Some(id), pose),
                None => (None, geometry.pose),
            };
            if !pose.at.x.is_finite() || !pose.at.y.is_finite() || !pose.rotation.is_finite() {
                return Err("Matrix projection exceeds finite geometry".into());
            }
            projected.push(MatrixSceneCell {
                row,
                column,
                enabled,
                member_id,
                pose,
                shift_frame: geometry.shift_frame,
                offset_frame: geometry.offset_frame,
                row_shift: geometry.contributions.row_shift,
                key_shift: geometry.contributions.key_shift,
                row_bend: geometry.contributions.row_bend,
                key_bend: geometry.contributions.key_bend,
                cumulative_shift: geometry.contributions.cumulative_shift,
                cumulative_bend: geometry.contributions.cumulative_bend,
            });
        }
    }
    Ok(MatrixScene {
        matrix_id: matrix.id.clone(),
        cells: projected,
        columns: evaluated
            .columns
            .iter()
            .enumerate()
            .map(|(column, frame)| MatrixColumnBasis {
                column: column as u32,
                base: frame.base,
                rotation: frame.rotation,
                relative_origin: frame.relative_origin,
                spread_axis: frame.spread_axis,
                splay_origin: frame.splay_origin,
                splay_angle: frame.splay,
                custom_origin: frame.custom_origin,
                axis_x: frame.frame.axis_x,
                axis_y: frame.frame.axis_y,
                stagger_axis: frame.stagger_axis,
            })
            .collect(),
        companions: vec![],
    })
}

/// The companions this matrix generates, with the placement mode Core uses for
/// each. Only enabled, non-deleted cells whose companion part exists are listed.
pub fn scene_companions(
    matrix: &Matrix,
    doc: &ProjectDoc,
) -> Vec<crate::model::MatrixCompanionPlacement> {
    let mut companions = Vec::new();
    for cell in &matrix.cells {
        if !cell.enabled || cell.deleted {
            continue;
        }
        let key_id = member_id(&matrix.id, cell.row, cell.column);
        for assembly in &cell.assemblies {
            let part_id = companion_id(&key_id, &assembly.id);
            if !doc.parts.iter().any(|part| part.id == part_id) {
                continue;
            }
            companions.push(crate::model::MatrixCompanionPlacement {
                part_id: part_id.clone(),
                key_id: key_id.clone(),
                mode: layout::companion_mode(doc, &part_id),
            });
        }
    }
    companions
}

pub fn mark_override(part: &mut Part) {
    part.properties
        .get_or_insert_with(BTreeMap::new)
        .insert(OVERRIDE.into(), json!(1));
}

fn overridden(part: &Part) -> bool {
    part.properties
        .as_ref()
        .is_some_and(|props| props.get(OVERRIDE) == Some(&json!(1)))
}

// A matrix definition replacement keeps electrical identities by logical terminal,
// rather than carrying old physical pad IDs into the new footprint.
fn remap_member_pins(
    doc: &mut ProjectDoc,
    index: usize,
    definition_id: &str,
) -> Result<Vec<String>, String> {
    let part = &doc.parts[index];
    if part.definition_id == definition_id
        || !doc
            .nets
            .iter()
            .any(|net| net.pins.iter().any(|pin| pin.part_id == part.id))
    {
        return Ok(vec![]);
    }
    let before = doc
        .definitions
        .iter()
        .find(|d| d.id == part.definition_id)
        .ok_or("Previous matrix definition is missing")?;
    let after = doc
        .definitions
        .iter()
        .find(|d| d.id == definition_id)
        .ok_or("Replacement matrix definition is missing")?;
    let old_row = matrix_terminal_pad_ids(before, true);
    let old_column = matrix_terminal_pad_ids(before, false);
    let mut mapping = BTreeMap::new();
    for pad in &before.pads {
        let mut targets = if old_row.contains(&pad.id) {
            matrix_terminal_pad_ids(after, true)
        } else if old_column.contains(&pad.id) {
            matrix_terminal_pad_ids(after, false)
        } else {
            vec![]
        };
        if targets.is_empty() {
            for (name, pads) in &before.terminals {
                if pads.contains(&pad.id) {
                    targets.extend(after.terminals.get(name).into_iter().flatten().cloned());
                }
            }
        }
        if targets.is_empty() && !pad.number.is_empty() {
            targets.extend(
                after
                    .pads
                    .iter()
                    .filter(|new| new.number == pad.number)
                    .map(|new| new.id.clone()),
            );
        }
        if targets.is_empty() && after.pads.iter().any(|new| new.id == pad.id) {
            targets.push(pad.id.clone());
        }
        targets.sort();
        targets.dedup();
        mapping.insert(pad.id.clone(), targets);
    }
    let part_id = part.id.clone();
    let mut assigned = BTreeMap::new();
    let mut changed = vec![];
    for net in &mut doc.nets {
        if !net.pins.iter().any(|pin| pin.part_id == part_id) {
            continue;
        }
        let mut pins = vec![];
        for pin in &net.pins {
            if pin.part_id != part_id {
                pins.push(pin.clone());
                continue;
            }
            let targets = mapping
                .get(&pin.pad_id)
                .filter(|targets| !targets.is_empty())
                .ok_or_else(|| {
                    format!(
                        "Cannot map connected pad {}/{} to the replacement footprint",
                        part_id, pin.pad_id
                    )
                })?;
            for target in targets {
                if assigned
                    .insert(target.clone(), net.id.clone())
                    .is_some_and(|previous| previous != net.id)
                {
                    return Err(format!(
                        "Replacement would merge different nets on pad {part_id}/{target}"
                    ));
                }
                let mapped = Pin {
                    part_id: part_id.clone(),
                    pad_id: target.clone(),
                };
                if !pins.contains(&mapped) {
                    pins.push(mapped);
                }
            }
        }
        if pins != net.pins {
            net.pins = pins;
            changed.push(net.id.clone());
        }
    }
    Ok(changed)
}

pub fn set_matrix(doc: &mut ProjectDoc, incoming: &Matrix) -> Result<Vec<String>, String> {
    let previous = doc.matrices.iter().find(|item| item.id == incoming.id);
    let mut next = incoming.clone();
    if let Some(before) = previous {
        trim_resized_cells(&mut next, before);
    }
    let world = validate_matrix_projection(&next, doc)?;
    let old_ids = previous
        .map(|item| item.part_ids.iter().cloned().collect())
        .unwrap_or_default();
    let target_id = next
        .board_id
        .as_deref()
        .or_else(|| previous.and_then(|matrix| matrix.board_id.as_deref()));
    let board_index = matrix_board_index(&doc.boards, target_id, &old_ids)?;
    let evaluated = with_document_frame(&next, doc, world)?;

    next.edge_gap = Some(next.edge_gap.unwrap_or(Vec2 {
        x: DEFAULT_EDGE_GAP_MM,
        y: DEFAULT_EDGE_GAP_MM,
    }));
    next.board_id = doc.boards.get(board_index).map(|board| board.id.clone());
    let mut changed = materialize_members(doc, &mut next, &old_ids, &evaluated)?;
    let removed = reconcile_membership(doc, &next, &old_ids, board_index);
    if let Some(current) = doc.matrices.iter_mut().find(|item| item.id == incoming.id) {
        *current = next;
    } else {
        doc.matrices.push(next);
    }
    changed.extend(removed);
    Ok(changed)
}

fn trim_resized_cells(matrix: &mut Matrix, before: &Matrix) {
    // Only a shrinking axis removes edits outside its former bounds.
    if matrix.rows < before.rows {
        if matrix.row_layout.len() <= before.rows as usize {
            matrix.row_layout.truncate(matrix.rows as usize);
        }
        matrix
            .cells
            .retain(|cell| cell.row < matrix.rows || cell.row >= before.rows);
    }
    if matrix.columns < before.columns {
        if matrix.column_layout.len() <= before.columns as usize {
            matrix.column_layout.truncate(matrix.columns as usize);
        }
        matrix
            .cells
            .retain(|cell| cell.column < matrix.columns || cell.column >= before.columns);
    }
}

fn matrix_board_index(
    boards: &[crate::model::Board],
    target_id: Option<&str>,
    old_ids: &BTreeSet<String>,
) -> Result<usize, String> {
    if let Some(id) = target_id {
        return boards
            .iter()
            .position(|board| board.id == id)
            .ok_or_else(|| format!("Unknown board {id}"));
    }
    Ok(boards
        .iter()
        .position(|board| board.part_ids.iter().any(|id| old_ids.contains(id)))
        .unwrap_or(0))
}

fn companion_reference_prefix(
    assembly: &crate::model::MatrixAssembly,
    kinds: &BTreeMap<String, crate::model::PartKind>,
) -> &'static str {
    if assembly.id.eq_ignore_ascii_case("diode") || assembly.definition_id.contains("diode") {
        return "D";
    }
    if assembly.id.eq_ignore_ascii_case("led") || assembly.definition_id.contains("led") {
        return "LED";
    }
    match kinds.get(&assembly.definition_id) {
        Some(crate::model::PartKind::Controller) => "U",
        Some(crate::model::PartKind::Passive) => "D",
        _ => "SW",
    }
}

fn materialize_members(
    doc: &mut ProjectDoc,
    matrix: &mut Matrix,
    old_ids: &BTreeSet<String>,
    evaluated: &kernel::MatrixLayout,
) -> Result<Vec<String>, String> {
    matrix.part_ids.clear();
    let mut changed = vec![matrix.id.clone()];
    let cells: BTreeMap<_, _> = matrix
        .cells
        .iter()
        .map(|cell| ((cell.row, cell.column), cell))
        .collect();
    let definition_kinds: BTreeMap<String, crate::model::PartKind> = doc
        .definitions
        .iter()
        .map(|def| (def.id.clone(), def.kind))
        .collect();
    let mut part_index: BTreeMap<String, usize> = doc
        .parts
        .iter()
        .enumerate()
        .map(|(index, part)| (part.id.clone(), index))
        .collect();
    let mut references: BTreeSet<String> = doc
        .parts
        .iter()
        .map(|part| part.reference.clone())
        .collect();
    let mut next_references = BTreeMap::<&'static str, usize>::new();
    for row in 0..matrix.rows {
        for column in 0..matrix.columns {
            let cell = cells.get(&(row, column)).copied();
            if cell.is_some_and(|cell| !cell.enabled || cell.deleted) {
                continue;
            }
            let id = member_id(&matrix.id, row, column);
            if layout::omitted(doc, &matrix.id, &id) {
                continue;
            }
            let pose = evaluation::cell_pose(evaluated, row, column)?;
            let definition_id = cell
                .and_then(|cell| cell.definition_id.as_ref())
                .unwrap_or(&matrix.definition_id);
            let mut members = vec![(
                id,
                definition_id.clone(),
                pose,
                Side::Front,
                cell.and_then(|cell| cell.variant.as_ref()),
                "SW",
            )];
            if let Some(cell) = cell {
                for assembly in &cell.assemblies {
                    let id = companion_id(&members[0].0, &assembly.id);
                    members.push((
                        id,
                        assembly.definition_id.clone(),
                        companion_pose(pose, assembly),
                        assembly.side.clone().unwrap_or(Side::Front),
                        None,
                        companion_reference_prefix(assembly, &definition_kinds),
                    ));
                }
            }
            for (id, definition_id, pose, side, variant, reference_prefix) in members {
                if let Some(&index) = part_index.get(&id) {
                    if !old_ids.contains(&id) {
                        return Err(format!("Matrix member ID {id} is already owned"));
                    }
                    changed.extend(replace_member_definition(doc, index, definition_id)?);
                    let part = &mut doc.parts[index];
                    if !overridden(part) {
                        part.pose = pose;
                    }
                    part.side = side;
                    if let Some(variant) = variant {
                        part.properties
                            .get_or_insert_with(BTreeMap::new)
                            .insert("variant".into(), json!(variant));
                    } else if let Some(properties) = &mut part.properties {
                        properties.remove("variant");
                    }
                } else {
                    let next = next_references.entry(reference_prefix).or_insert(1);
                    let reference = loop {
                        let candidate = format!("{reference_prefix}{next}");
                        *next += 1;
                        if references.insert(candidate.clone()) {
                            break candidate;
                        }
                    };
                    let properties =
                        variant.map(|variant| BTreeMap::from([("variant".into(), json!(variant))]));
                    part_index.insert(id.clone(), doc.parts.len());
                    doc.parts.push(Part {
                        id: id.clone(),
                        definition_id,
                        reference,
                        pose,
                        side,
                        anchor: None,
                        locked: None,
                        keycap: None,
                        outline: None,
                        properties,
                        generator_parameters: None,
                    });
                }
                matrix.part_ids.push(id.clone());
                changed.push(id);
            }
        }
    }
    Ok(changed)
}

fn replace_member_definition(
    doc: &mut ProjectDoc,
    index: usize,
    definition_id: String,
) -> Result<Vec<String>, String> {
    let changed = remap_member_pins(doc, index, &definition_id)?;
    let part = &mut doc.parts[index];
    if part.definition_id == definition_id {
        return Ok(changed);
    }
    if part.keycap.is_none() {
        part.keycap = doc
            .definitions
            .iter()
            .find(|definition| definition.id == part.definition_id)
            .filter(|definition| {
                definition.envelope_source.as_ref().is_some_and(|source| {
                    source.keycap == Some(crate::model::EnvelopeOrigin::Authored)
                })
            })
            .and_then(|definition| definition.keycap);
    }
    if let Some(parameters) = part.generator_parameters.as_mut()
        && let Some(generator) = doc
            .definitions
            .iter()
            .find(|definition| definition.id == definition_id)
            .and_then(|definition| definition.generator.as_ref())
    {
        // Parameters of the previous generator (its terminal nets, for
        // example) mean nothing to the new one and must not be saved on it.
        crate::generators::drop_foreign_parameters(&generator.source, parameters);
    }
    part.definition_id = definition_id;
    Ok(changed)
}

fn reconcile_membership(
    doc: &mut ProjectDoc,
    next: &Matrix,
    old_ids: &BTreeSet<String>,
    board_index: usize,
) -> BTreeSet<String> {
    let new_ids: BTreeSet<_> = next.part_ids.iter().map(String::as_str).collect();
    let removed: BTreeSet<_> = old_ids
        .iter()
        .filter(|id| !new_ids.contains(id.as_str()))
        .cloned()
        .collect();
    doc.parts.retain(|part| !removed.contains(&part.id));
    for board in &mut doc.boards {
        let is_target = board.id == next.board_id.as_deref().unwrap_or("");
        board
            .part_ids
            .retain(|id| !removed.contains(id) && (is_target || !old_ids.contains(id)));
    }
    for net in &mut doc.nets {
        net.pins.retain(|pin| !removed.contains(&pin.part_id));
    }
    doc.constraints.retain(|constraint| {
        !removed.contains(constraint.source()) && !removed.contains(constraint.target())
    });
    let board_outline_ids = if let Some(board) = doc.boards.get_mut(board_index) {
        append_missing_members(&mut board.part_ids, &next.part_ids);
        board.outline_ids.as_slice()
    } else {
        &[]
    };
    for feature in &mut doc.outline {
        if let OutlineFeature::PartEnvelope { id, part_ids, .. } = feature {
            if board_outline_ids.contains(id) {
                part_ids.retain(|member| !removed.contains(member));
                append_missing_members(part_ids, &next.part_ids);
            } else {
                part_ids.retain(|member| !old_ids.contains(member));
            }
        }
    }
    if doc.boards.is_empty()
        && let Some(OutlineFeature::PartEnvelope { part_ids, .. }) = doc
            .outline
            .iter_mut()
            .find(|feature| matches!(feature, OutlineFeature::PartEnvelope { .. }))
    {
        append_missing_members(part_ids, &next.part_ids);
    }
    removed
}

fn append_missing_members(part_ids: &mut Vec<String>, members: &[String]) {
    let mut present: BTreeSet<_> = part_ids.iter().cloned().collect();
    for member in members {
        if present.insert(member.clone()) {
            part_ids.push(member.clone());
        }
    }
}

#[cfg(test)]
mod projection_tests {
    use super::*;
    use crate::model::Mirror;

    fn project_matrix(
        matrix: &Matrix,
        parts: &[Part],
        mode: ProjectionMode,
    ) -> Result<MatrixScene, String> {
        let mut doc = ProjectDoc::empty("test", "Test");
        doc.parts = parts.to_vec();
        super::project_matrix(matrix, &doc, mode)
    }

    fn matrix() -> Matrix {
        Matrix {
            id: "m".into(),
            name: None,
            rows: 2,
            columns: 3,
            pitch: Vec2 { x: 19.0, y: 19.0 },
            origin: Vec2 { x: 0.0, y: 0.0 },
            definition_id: "missing".into(),
            part_ids: vec![
                "matrix/m/r0c0".into(),
                "matrix/m/r0c1".into(),
                "matrix/m/r0c2".into(),
            ],
            board_id: None,
            mirror: Some(Mirror::X),
            rotation: Some(10.0),
            edge_gap: None,

            diode_direction: None,
            row_layout: vec![],
            column_layout: vec![
                crate::model::ColumnLayout::default(),
                crate::model::ColumnLayout {
                    stagger: 3.0,
                    splay: 15.0,
                    ..Default::default()
                },
            ],
            anchor: None,
            cells: vec![MatrixCell {
                shift: None,
                bend: None,
                deleted: false,
                row: 1,
                column: 1,
                enabled: false,

                definition_id: None,
                variant: None,
                offset: Some(Vec2 { x: 2.0, y: -1.0 }),
                rotation: Some(7.0),
                assemblies: vec![],
                assemblies_local: None,
            }],
        }
    }

    fn part(id: &str, x: f64, y: f64) -> Part {
        Part {
            anchor: None,
            keycap: None,
            outline: None,
            id: id.into(),
            definition_id: "missing".into(),
            reference: id.into(),
            pose: Pose2 {
                at: Vec2 { x, y },
                rotation: 33.0,
            },
            side: Side::Front,
            locked: None,
            properties: None,
            generator_parameters: None,
        }
    }

    #[test]
    fn draft_is_geometry_only_and_contains_row_major_disabled_cells() {
        let scene = project_matrix(&matrix(), &[], ProjectionMode::Draft).unwrap();
        assert_eq!(scene.cells.len(), 6);
        assert!(scene.cells.iter().all(|cell| cell.member_id.is_none()));
        assert!(!scene.cells[4].enabled);
        assert_eq!(scene.cells[0].row, 0);
        assert_eq!(scene.cells[5].column, 2);
    }

    #[test]
    fn actual_projection_uses_saved_poses_and_parametric_empty_cells() {
        let m = matrix();
        let parts = vec![
            part("matrix/m/r0c0", 100.0, 10.0),
            part("matrix/m/r0c2", 100.0, 30.0),
            part("matrix/m/r0c1", 55.0, 66.0),
        ];
        let scene = project_matrix(&m, &parts, ProjectionMode::Actual).unwrap();
        assert_eq!(scene.cells[1].pose, parts[2].pose);
        assert_eq!(scene.cells[0].member_id.as_deref(), Some("matrix/m/r0c0"));
        assert_eq!(scene.cells[2].member_id.as_deref(), Some("matrix/m/r0c2"));
        assert!(scene.cells[4].member_id.is_none());
        assert!(scene.cells[4].pose.at.x.is_finite());
    }

    #[test]
    fn projection_enforces_geometry_validation_at_its_boundary() {
        let mut m = matrix();
        m.cells.push(m.cells[0].clone());
        assert!(project_matrix(&m, &[], ProjectionMode::Draft).is_err());
        m.cells.clear();
        m.pitch.x = f64::NAN;
        assert!(project_matrix(&m, &[], ProjectionMode::Actual).is_err());
    }

    #[test]
    fn projection_rejects_invalid_draft_geometry() {
        let mut m = matrix();
        m.rows = 0;
        assert!(valid_projection_matrix(&m).is_err());
        m.rows = 2;
        m.pitch.x = f64::NAN;
        assert!(valid_projection_matrix(&m).is_err());
        m.pitch.x = 19.0;
        {
            let values = (vec![None; m.columns as usize + 1])
                .into_iter()
                .map(|value| value.unwrap_or_default())
                .collect::<Vec<_>>();
            m.column_layout
                .resize_with(values.len().max(m.column_layout.len()), Default::default);
            for record in &mut m.column_layout {
                record.splay_origin = Vec2::default();
            }
            for (record, value) in m.column_layout.iter_mut().zip(values) {
                record.splay_origin = value;
            }
        }
        assert!(valid_projection_matrix(&m).is_err());
        {
            let values = (vec![Some(Vec2 {
                x: f64::NAN,
                y: 0.0,
            })])
            .into_iter()
            .map(|value| value.unwrap_or_default())
            .collect::<Vec<_>>();
            m.column_layout
                .resize_with(values.len().max(m.column_layout.len()), Default::default);
            for record in &mut m.column_layout {
                record.splay_origin = Vec2::default();
            }
            for (record, value) in m.column_layout.iter_mut().zip(values) {
                record.splay_origin = value;
            }
        }
        assert!(valid_projection_matrix(&m).is_err());
    }

    #[test]
    fn column_basis_applies_splay_mirror_and_matrix_rotation() {
        let mut m = matrix();
        {
            let values = vec![0.0];
            m.column_layout
                .resize_with(values.len().max(m.column_layout.len()), Default::default);
            for record in &mut m.column_layout {
                record.splay = 0.0;
            }
            for (record, value) in m.column_layout.iter_mut().zip(values) {
                record.splay = value;
            }
        }
        m.rotation = Some(90.0);
        m.mirror = None;
        let scene = project_matrix(&m, &[], ProjectionMode::Draft).unwrap();
        assert!((scene.columns[0].axis_x.x).abs() < 1e-9);
        assert!((scene.columns[0].axis_x.y - 1.0).abs() < 1e-9);
        m.mirror = Some(Mirror::X);
        let scene = project_matrix(&m, &[], ProjectionMode::Draft).unwrap();
        assert!((scene.columns[0].axis_x.y + 1.0).abs() < 1e-9);
        let determinant = scene.columns[0].axis_x.x * scene.columns[0].axis_y.y
            - scene.columns[0].axis_x.y * scene.columns[0].axis_y.x;
        assert!((determinant + 1.0).abs() < 1e-9);
    }
}
