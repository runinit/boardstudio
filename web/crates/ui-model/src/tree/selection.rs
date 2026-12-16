//! Selection resolution and tree-context lookup for the PCB tree.
use super::*;

/// Visit enabled members using IDs borrowed from the matrix, including companions.
fn visit_members<'a>(
    matrix: &'a Matrix,
    scene: &MatrixScene,
    is_live: impl Fn(&str) -> bool,
    mut visit: impl FnMut(&'a str, u32, u32),
) {
    let matrix_parts: HashSet<_> = matrix.part_ids.iter().map(String::as_str).collect();
    let mut configurations = HashMap::new();
    for config in &matrix.cells {
        #[cfg(test)]
        CELL_CONFIG_VISITS.set(CELL_CONFIG_VISITS.get() + 1);
        configurations
            .entry((config.row, config.column))
            .or_insert(config);
    }
    for cell in scene.cells.iter().filter(|cell| cell.enabled) {
        let Some(primary) = cell.member_id.as_deref().filter(|id| is_live(id)) else {
            continue;
        };
        let mut member = |id: &str| {
            if let Some(&id) = matrix_parts.get(id) {
                visit(id, cell.row, cell.column);
            }
        };
        member(primary);
        if let Some(config) = configurations.get(&(cell.row, cell.column)) {
            for assembly in &config.assemblies {
                let id = format!("{primary}/{}", assembly.id);
                if is_live(&id) {
                    member(&id);
                }
            }
        }
    }
}

pub fn resolve_selection(
    model: &boardstudio_application::ReadModel,
    context: &TreeContext,
) -> Option<Vec<String>> {
    SelectionSource::new(model)?.resolve(context)
}

/// One accepted board and its scene for the lifetime of a selection operation.
pub struct SelectionSource<'a> {
    document: std::borrow::Cow<'a, ProjectDoc>,
    scene: &'a SceneDelta,
    board_index: usize,
}

impl<'a> SelectionSource<'a> {
    pub fn new(model: &'a boardstudio_application::ReadModel) -> Option<Self> {
        let snapshot = model.accepted.as_ref()?;
        let document = boardstudio_application::resolved_document(&snapshot.document);
        Self::from_geometry(document, &snapshot.scene, &model.active_board_id)
    }

    /// Use already resolved geometry with its matching accepted scene.
    pub fn from_geometry(
        document: std::borrow::Cow<'a, ProjectDoc>,
        scene: &'a SceneDelta,
        board_id: &str,
    ) -> Option<Self> {
        let board_index = document
            .boards
            .iter()
            .position(|board| board.id == board_id)?;
        Some(Self {
            document,
            scene,
            board_index,
        })
    }

    fn board(&self) -> &Board {
        &self.document.boards[self.board_index]
    }

    pub(crate) fn resolve(&self, context: &TreeContext) -> Option<Vec<String>> {
        self.lookup(context, true)
    }

    pub(crate) fn is_resolvable(&self, context: &TreeContext) -> bool {
        self.lookup(context, false).is_some()
    }

    fn lookup(&self, context: &TreeContext, project_members: bool) -> Option<Vec<String>> {
        let document = self.document.as_ref();
        let board = self.board();
        let live_parts = (project_members
            && matches!(
                context,
                TreeContext::LayoutGroup { .. }
                    | TreeContext::Matrix { .. }
                    | TreeContext::Row { .. }
                    | TreeContext::Column { .. }
            ))
        .then(|| {
            let board_parts: HashSet<_> = board.part_ids.iter().map(String::as_str).collect();
            document
                .parts
                .iter()
                .filter(|part| board_parts.contains(part.id.as_str()))
                .map(|part| part.id.as_str())
                .collect::<HashSet<_>>()
        });
        let is_live = |id: &str| {
            live_parts.as_ref().map_or_else(
                || {
                    board.part_ids.iter().any(|owned| owned == id)
                        && document.parts.iter().any(|part| part.id == id)
                },
                |parts| parts.contains(id),
            )
        };
        let enabled_primary =
            |item: &Matrix, scene: &MatrixScene, row: u32, column: u32| -> Option<String> {
                let id = scene
                    .cells
                    .iter()
                    .find(|cell| cell.row == row && cell.column == column && cell.enabled)?
                    .member_id
                    .as_ref()?;
                (is_live(id) && item.part_ids.contains(id)).then(|| id.clone())
            };
        let matrix_ordered_members = |item: &Matrix, scene: &MatrixScene| -> Vec<String> {
            let mut selected = HashSet::new();
            visit_members(item, scene, is_live, |id, row, column| {
                // Repeated IDs take the last projected cell, as in the scene lookup.
                let include = match context {
                    TreeContext::Row { row: wanted, .. } => row == *wanted,
                    TreeContext::Column { column: wanted, .. } => column == *wanted,
                    _ => true,
                };
                if include {
                    selected.insert(id);
                } else {
                    selected.remove(id);
                }
            });
            item.part_ids
                .iter()
                .filter(|id| selected.contains(id.as_str()))
                .cloned()
                .collect()
        };
        match context {
            TreeContext::Outline { board_id } => (board.id == *board_id).then(Vec::new),
            TreeContext::OutlineVersion {
                board_id,
                version_id,
            } => (board.id == *board_id
                && version_id.as_ref().is_none_or(|id| {
                    document
                        .board_outlines
                        .iter()
                        .find(|state| state.board_id == *board_id)
                        .is_some_and(|state| state.versions.iter().any(|version| version.id == *id))
                }))
            .then(Vec::new),
            TreeContext::Bridge {
                board_id,
                bridge_id,
            } => (board.id == *board_id
                && self
                    .scene
                    .board_outline_scenes
                    .iter()
                    .find(|scene| scene.board_id == *board_id)
                    .is_some_and(|scene| {
                        scene.bridges.iter().any(|bridge| bridge.id == *bridge_id)
                    }))
            .then(Vec::new),
            TreeContext::Board { board_id } if board_id == &board.id => Some(Vec::new()),
            TreeContext::MountedModule {
                board_id,
                module_id,
            } if board_id == &board.id
                && document
                    .modules
                    .iter()
                    .any(|module| module.id == *module_id && module.host_board_id == *board_id) =>
            {
                Some(Vec::new())
            }
            TreeContext::LayoutGroup {
                board_id,
                layout_ids,
            } if board_id == &board.id => {
                if layout_ids.is_empty() {
                    return None;
                }
                let mut ids = Vec::new();
                for id in layout_ids {
                    let layout = document
                        .layouts
                        .iter()
                        .find(|layout| layout.id == *id && layout.board_id == board.id)?;
                    if project_members {
                        ids.extend(layout.part_ids.iter().filter(|id| is_live(id)).cloned());
                    }
                    for matrix_id in &layout.matrix_ids {
                        let (matrix, scene) =
                            matrix_for_board(document, self.scene, board, matrix_id)?;
                        if project_members {
                            ids.extend(matrix_ordered_members(matrix, scene));
                        }
                    }
                }
                let mut seen = HashSet::new();
                ids.retain(|id| seen.insert(id.clone()));
                Some(ids)
            }
            TreeContext::Matrix { matrix_id }
            | TreeContext::Row { matrix_id, .. }
            | TreeContext::Column { matrix_id, .. } => {
                let (matrix, scene) = matrix_for_board(document, self.scene, board, matrix_id)?;
                match context {
                    TreeContext::Row { row, .. } if *row >= matrix.rows => None,
                    TreeContext::Column { column, .. } if *column >= matrix.columns => None,
                    _ if !project_members => Some(Vec::new()),
                    _ => Some(matrix_ordered_members(matrix, scene)),
                }
            }
            TreeContext::Key {
                matrix_id,
                row,
                column,
            } => {
                let (matrix, scene) = matrix_for_board(document, self.scene, board, matrix_id)?;
                if *row >= matrix.rows || *column >= matrix.columns {
                    return None;
                }
                if !project_members {
                    return Some(Vec::new());
                }
                Some(
                    enabled_primary(matrix, scene, *row, *column)
                        .into_iter()
                        .collect(),
                )
            }
            TreeContext::Component {
                part_id,
                matrix_id,
                row,
                column,
                assembly_id,
            } => {
                if let Some(matrix_id) = matrix_id {
                    let (matrix, scene) = matrix_for_board(document, self.scene, board, matrix_id)?;
                    let (row, column, assembly_id) = ((*row)?, (*column)?, assembly_id.as_deref()?);
                    if row >= matrix.rows || column >= matrix.columns {
                        return None;
                    }
                    matrix
                        .cells
                        .iter()
                        .find(|cell| cell.row == row && cell.column == column)?
                        .assemblies
                        .iter()
                        .find(|assembly| assembly.id == assembly_id)?;
                    let actual = enabled_primary(matrix, scene, row, column)
                        .map(|id| format!("{id}/{assembly_id}"));
                    if part_id.is_some() && part_id != &actual {
                        return None;
                    }
                    let live = actual.filter(|id| matrix.part_ids.contains(id) && is_live(id));
                    if part_id.is_none() && live.is_some() {
                        return None;
                    }
                    Some(live.into_iter().collect())
                } else {
                    let id = part_id.as_ref()?;
                    if !document.parts.iter().any(|part| part.id == *id) {
                        return None;
                    }
                    Some(is_live(id).then(|| id.clone()).into_iter().collect())
                }
            }
            _ => None,
        }
    }
}

pub(crate) fn context_is_resolvable(
    model: &boardstudio_application::ReadModel,
    context: &TreeContext,
) -> bool {
    SelectionSource::new(model).is_some_and(|source| source.is_resolvable(context))
}

pub fn context_for_part(
    model: &boardstudio_application::ReadModel,
    part_id: &str,
) -> Option<TreeContext> {
    SelectionSource::new(model)?.part(part_id)
}

impl SelectionSource<'_> {
    pub fn part(&self, part_id: &str) -> Option<TreeContext> {
        #[cfg(test)]
        CONTEXT_LOOKUPS.set(CONTEXT_LOOKUPS.get() + 1);
        let document = self.document.as_ref();
        let board = self.board();
        if !board.part_ids.iter().any(|id| id == part_id)
            || !document.parts.iter().any(|part| part.id == part_id)
        {
            return None;
        }
        let mut matrix_member = false;
        for matrix in matrices_on_board(document, &board.id) {
            if !matrix.part_ids.iter().any(|id| id == part_id) {
                continue;
            }
            matrix_member = true;
            let Some(scene) = self
                .scene
                .matrix_scenes
                .iter()
                .find(|scene| scene.matrix_id == matrix.id)
            else {
                continue;
            };
            for cell in scene.cells.iter().filter(|cell| cell.enabled) {
                let Some(primary) = cell.member_id.as_deref() else {
                    continue;
                };
                if primary == part_id {
                    return Some(TreeContext::Key {
                        matrix_id: matrix.id.clone(),
                        row: cell.row,
                        column: cell.column,
                    });
                }
                // Only the matching primary can own this companion; avoid scanning every cell's assemblies.
                let Some(assembly_id) = part_id
                    .strip_prefix(primary)
                    .and_then(|suffix| suffix.strip_prefix('/'))
                else {
                    continue;
                };
                if matrix
                    .cells
                    .iter()
                    .find(|item| item.row == cell.row && item.column == cell.column)
                    .is_some_and(|config| {
                        config
                            .assemblies
                            .iter()
                            .any(|assembly| assembly.id == assembly_id)
                    })
                {
                    return Some(TreeContext::Component {
                        part_id: Some(part_id.to_owned()),
                        matrix_id: Some(matrix.id.clone()),
                        row: Some(cell.row),
                        column: Some(cell.column),
                        assembly_id: Some(assembly_id.to_owned()),
                    });
                }
            }
        }
        if matrix_member {
            return None;
        }
        Some(explicit_part(part_id))
    }

    pub fn eligible_ids(&self) -> Vec<String> {
        self.eligible_with_live(|_| {})
    }

    pub(crate) fn eligible_with_live(&self, mut on_live: impl FnMut(&str)) -> Vec<String> {
        let document = self.document.as_ref();
        let board = self.board();
        let board_parts = board.part_ids.iter().map(String::as_str).collect();
        let live: HashSet<_> = document.parts.iter().map(|part| part.id.as_str()).collect();
        let matrices = visible_matrices(document, &board.id, &board_parts);
        let owned: HashSet<_> = matrices
            .iter()
            .flat_map(|matrix| matrix.part_ids.iter().map(String::as_str))
            .collect();
        let mut eligible = HashSet::new();
        for matrix in matrices {
            let Some(scene) = self
                .scene
                .matrix_scenes
                .iter()
                .find(|scene| scene.matrix_id == matrix.id)
            else {
                continue;
            };
            // Eligibility projects every member the scene names, live or not: the
            // board-level filter below still removes dead ids, but a live companion
            // of a removed primary stays eligible exactly as `context_for_part`
            // resolves it.
            visit_members(
                matrix,
                scene,
                |_| true,
                |id, _, _| {
                    eligible.insert(id);
                },
            );
        }
        board
            .part_ids
            .iter()
            .filter(|id| live.contains(id.as_str()))
            .inspect(|id| on_live(id))
            .filter(|id| !owned.contains(id.as_str()) || eligible.contains(id.as_str()))
            .cloned()
            .collect()
    }
}

/// Build the explicit component/Part Inspector context used by a finding action.
/// Ordinary hit testing still calls `context_for_part` and therefore keeps primary
/// matrix members in Key mode; a finding has already resolved a Part target and
/// React deliberately opens that part's component Inspector instead.
pub fn component_context_for_finding_part(
    model: &boardstudio_application::ReadModel,
    part_id: &str,
) -> Option<TreeContext> {
    let context = context_for_part(model, part_id)?;
    component_context_for_explicit_part(part_id, &context)
}

pub(crate) fn component_context_for_explicit_part(
    part_id: &str,
    ordinary: &TreeContext,
) -> Option<TreeContext> {
    matches!(
        ordinary,
        TreeContext::Key { .. } | TreeContext::Component { .. }
    )
    .then(|| explicit_part(part_id))
}

pub fn context_for_cell(
    model: &boardstudio_application::ReadModel,
    matrix_id: &str,
    row: u32,
    column: u32,
) -> Option<TreeContext> {
    SelectionSource::new(model)?.cell(matrix_id, row, column)
}

impl SelectionSource<'_> {
    pub(super) fn cell(&self, matrix_id: &str, row: u32, column: u32) -> Option<TreeContext> {
        let (matrix, scene) =
            matrix_for_board(&self.document, self.scene, self.board(), matrix_id)?;
        if row >= matrix.rows
            || column >= matrix.columns
            || !scene
                .cells
                .iter()
                .any(|cell| cell.row == row && cell.column == column)
        {
            return None;
        }
        Some(TreeContext::Key {
            matrix_id: matrix.id.clone(),
            row,
            column,
        })
    }
}

pub fn context_label(
    model: &boardstudio_application::ReadModel,
    context: &TreeContext,
) -> Option<String> {
    let snapshot = model.accepted.as_ref()?;
    let document = boardstudio_application::resolved_document(&snapshot.document);
    let document = document.as_ref();
    match context {
        TreeContext::Outline { .. } | TreeContext::OutlineVersion { .. } => {
            Some("Board outline".into())
        }
        TreeContext::Bridge { bridge_id, .. } => Some(format!("Bridge {bridge_id}")),
        TreeContext::Board { board_id } => document
            .boards
            .iter()
            .find(|board| board.id == *board_id)
            .map(|board| board.name.clone()),
        TreeContext::MountedModule { module_id, .. } => document
            .modules
            .iter()
            .find(|module| module.id == *module_id)
            .and_then(|module| {
                document
                    .module_definitions
                    .iter()
                    .find(|definition| definition.id == module.definition_id)
                    .map(|definition| definition.name.clone())
            }),
        TreeContext::LayoutGroup { layout_ids, .. } => Some(if layout_ids.len() > 1 {
            "Linked halves".into()
        } else {
            "Layout".into()
        }),
        TreeContext::Matrix { matrix_id } => document
            .matrices
            .iter()
            .find(|matrix| matrix.id == *matrix_id)
            .map(|matrix| matrix_display_name(document, matrix)),
        TreeContext::Row { row, .. } => Some(format!("Row {}", row + 1)),
        TreeContext::Column { column, .. } => Some(format!("Column {}", column + 1)),
        TreeContext::Key {
            matrix_id,
            row,
            column,
        } => {
            let cell = snapshot
                .scene
                .matrix_scenes
                .iter()
                .find(|scene| scene.matrix_id == *matrix_id)?
                .cells
                .iter()
                .find(|cell| cell.row == *row && cell.column == *column)?;
            let member = cell.enabled.then_some(cell.member_id.as_deref()).flatten();
            Some(
                member
                    .and_then(|id| {
                        document
                            .parts
                            .iter()
                            .find(|part| part.id == id)
                            .map(|part| part.reference.clone())
                    })
                    .unwrap_or_else(|| format!("Empty slot · Key {}.{}", column + 1, row + 1)),
            )
        }
        TreeContext::Component {
            part_id,
            matrix_id,
            row,
            column,
            assembly_id,
        } => {
            if let Some(part_id) = part_id
                && let Some(part) = document.parts.iter().find(|part| part.id == *part_id)
            {
                return Some(part.reference.clone());
            }
            if let (Some(_), Some(row), Some(column), Some(assembly_id)) =
                (matrix_id, row, column, assembly_id)
            {
                return Some(format!(
                    "Cell component · Key {}.{} · {assembly_id}",
                    column + 1,
                    row + 1
                ));
            }
            None
        }
    }
}

/// Host-compatible scope currency shared by every presentation crate. The wasm
/// selection module owns the Dioxus adapter, but this predicate is the single
/// production implementation used on both targets and in native tests.
/// Full behavior: the accepted board, instance, session and document still match
/// `scope`, and the tree context still resolves against the accepted document.
/// Stale scopes and unresolvable selections both return `false`.
pub fn active_board_scope_matches(
    model: &boardstudio_application::ReadModel,
    scope: &boardstudio_application::Scope,
) -> bool {
    model.active_board_id == scope.board_id
        && model.active_instance_id == scope.instance_id
        && model.accepted.as_ref().is_some_and(|snapshot| {
            snapshot.session_epoch == scope.session_epoch
                && snapshot.document.id == scope.document_id
        })
}

/// Host-compatible selection currency shared by every presentation crate. See
/// [`active_board_scope_matches`]: scope currency plus tree resolvability.
pub fn selection_context_is_current(
    model: &boardstudio_application::ReadModel,
    scope: &boardstudio_application::Scope,
    context: &TreeContext,
) -> bool {
    active_board_scope_matches(model, scope) && context_is_resolvable(model, context)
}
