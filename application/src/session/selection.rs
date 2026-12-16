use super::*;
use std::collections::HashSet;

impl Session {
    pub fn select_parts(
        &mut self,
        part_ids: Vec<String>,
        range_part_ids: Vec<String>,
        mode: SelectionMode,
    ) -> CommandOutcome<()> {
        let before = self.model.clone();
        let result = self.select_parts_inner(part_ids, range_part_ids, mode);
        self.finish_command(&before, result, Vec::new())
    }

    fn select_parts_inner(
        &mut self,
        part_ids: Vec<String>,
        range_part_ids: Vec<String>,
        mode: SelectionMode,
    ) -> Result<(), String> {
        if self.model.lifecycle == Lifecycle::Closed {
            return Err("session is closed".into());
        }
        let Some(snapshot) = &self.model.accepted else {
            return Err("no accepted document is open".into());
        };
        let document = crate::resolved_document(&snapshot.document);
        let valid: HashSet<_> = document.parts.iter().map(|part| part.id.as_str()).collect();
        let mut incoming = part_ids;
        incoming.retain(|id| valid.contains(id.as_str()));
        let first = incoming.first().cloned();
        if mode == SelectionMode::Range {
            let mut order = range_part_ids;
            order.retain(|id| valid.contains(id.as_str()));
            let anchor = self.model.selection_anchor_id.as_ref().or(first.as_ref());
            if let (Some(anchor), Some(last)) = (anchor, incoming.last())
                && let (Some(a), Some(b)) = (
                    order.iter().position(|id| id == anchor),
                    order.iter().position(|id| id == last),
                )
            {
                self.model.selected_part_ids = order.drain(a.min(b)..=a.max(b)).collect();
            }
        } else {
            update_selection(&mut self.model.selected_part_ids, incoming, mode);
        }
        self.model.selection_mode = mode;
        if first.is_some() {
            self.model.selection_anchor_id = first;
        }
        Ok(())
    }

    pub fn select_matrix_cell(&mut self, selection: MatrixCellSelection) -> CommandOutcome<bool> {
        let before = self.model.clone();
        let result = self.select_matrix_cell_inner(selection);
        self.finish_command(&before, result, Vec::new())
    }

    fn select_matrix_cell_inner(&mut self, selection: MatrixCellSelection) -> Result<bool, String> {
        let MatrixCellSelection {
            scope,
            matrix_id,
            target_part_id,
            part_ids,
            mode,
        } = selection;
        if self.model.lifecycle == Lifecycle::Closed {
            return Err("session is closed".into());
        }
        let Some(snapshot) = self.model.accepted.as_ref() else {
            return Err("no accepted document is open".into());
        };
        if !self.scope_is_current(&scope) {
            return Ok(false);
        }
        let document = crate::resolved_document(&snapshot.document);
        let board = document
            .boards
            .iter()
            .find(|board| board.id == scope.board_id);
        let matrix = document.matrices.iter().find(|matrix| {
            matrix.id == matrix_id
                && matrix
                    .board_id
                    .as_ref()
                    .is_none_or(|id| id == &scope.board_id)
        });
        let scene = snapshot
            .scene
            .matrix_scenes
            .iter()
            .find(|scene| scene.matrix_id == matrix_id);
        let (Some(board), Some(matrix), Some(scene)) = (board, matrix, scene) else {
            return Ok(false);
        };
        let board_parts: HashSet<_> = board.part_ids.iter().map(String::as_str).collect();
        let document_parts: HashSet<_> =
            document.parts.iter().map(|part| part.id.as_str()).collect();
        let owns_part = |id: &str| board_parts.contains(id) && document_parts.contains(id);
        let primary = |id: &str| owns_part(id) && matrix.part_ids.iter().any(|member| member == id);
        let cell_at = |id: &str| {
            scene
                .cells
                .iter()
                .filter(|cell| cell.enabled && cell.member_id.as_deref() == Some(id))
                .map(|cell| (cell.row, cell.column))
                .min()
        };
        let Some((row, column)) = cell_at(&target_part_id).filter(|_| primary(&target_part_id))
        else {
            return Ok(false);
        };
        let anchor = self.model.selection_anchor_id.as_deref();
        if mode == SelectionMode::Range
            && let Some((r, c)) = anchor.filter(|id| primary(id)).and_then(cell_at)
        {
            // Only a range needs ordered cells. Single hits never materialize the matrix.
            let mut cells: Vec<_> = scene
                .cells
                .iter()
                .filter_map(|cell| {
                    let id = cell.member_id.as_deref()?;
                    (cell.enabled
                        && (r.min(row)..=r.max(row)).contains(&cell.row)
                        && (c.min(column)..=c.max(column)).contains(&cell.column)
                        && primary(id))
                    .then_some((cell.row, cell.column, id))
                })
                .collect();
            cells.sort_unstable();
            self.model.selected_part_ids =
                cells.into_iter().map(|(_, _, id)| id.to_owned()).collect();
            self.model.selection_mode = mode;
        } else {
            let mode = if mode == SelectionMode::Range {
                SelectionMode::Replace
            } else {
                mode
            };
            let mut incoming = part_ids;
            incoming.retain(|id| owns_part(id));
            update_selection(&mut self.model.selected_part_ids, incoming, mode);
            self.model.selection_mode = mode;
            self.model.selection_anchor_id = Some(target_part_id);
        }
        Ok(true)
    }

    pub(super) fn reconcile_selection_and_board(&mut self) {
        let Some(snapshot) = &self.model.accepted else {
            return;
        };
        let resolved = crate::resolved_document(&snapshot.document);
        let parts = resolved
            .parts
            .iter()
            .map(|part| part.id.as_str())
            .collect::<HashSet<_>>();
        self.model
            .selected_part_ids
            .retain(|id| parts.contains(id.as_str()));
        if !snapshot
            .document
            .boards
            .iter()
            .any(|board| board.id == self.model.active_board_id)
        {
            self.model.active_board_id = snapshot
                .document
                .boards
                .first()
                .map_or_else(String::new, |board| board.id.clone());
        }
        if self.model.active_instance_id.as_ref().is_some_and(|id| {
            !snapshot.document.hardware.as_ref().is_some_and(|h| {
                h.instances
                    .iter()
                    .any(|i| &i.id == id && i.board_id == self.model.active_board_id)
            })
        }) {
            self.model.active_instance_id = None;
        }
    }
}

/// Apply validated IDs in order. Range callers supply the already expanded range.
pub fn update_selection(selection: &mut Vec<String>, incoming: Vec<String>, mode: SelectionMode) {
    if matches!(mode, SelectionMode::Replace | SelectionMode::Range) {
        *selection = incoming;
        return;
    }
    for id in incoming {
        match selection.iter().position(|current| current == &id) {
            Some(index) if mode == SelectionMode::Toggle => {
                selection.remove(index);
            }
            None => selection.push(id),
            _ => {}
        }
    }
}
