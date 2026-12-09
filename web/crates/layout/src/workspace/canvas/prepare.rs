//! Pure scene indexing, projection, ghost collection, and snap-origin preparation for Layout canvas.

use crate::canvas_projection::{Projection, project, resolved_matrix_keycap};
use crate::outline_snapping;
use crate::screen_scale::{px_to_world, ui_px_to_world};
use boardstudio_model::model::{
    Matrix, MatrixScene, Part, PartDefinition, PartKind, Pose2, ProjectDoc, SceneDelta, Transform,
    Vec2,
};
use boardstudio_web_ui_model::split_focus::{self, SplitHalf};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

use super::{SceneHighlights, SceneSource, SceneViewport};

pub fn snap_origins(
    document: &ProjectDoc,
    board_id: &str,
    scene: &SceneDelta,
) -> Vec<outline_snapping::Origin> {
    let board_parts: HashSet<_> = document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .into_iter()
        .flat_map(|board| board.part_ids.iter().map(String::as_str))
        .collect();
    let definitions: BTreeMap<_, _> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    document
        .parts
        .iter()
        .filter(|part| board_parts.contains(part.id.as_str()))
        .map(|part| {
            let definition = definitions.get(part.definition_id.as_str()).copied();
            let keycap = definition
                .filter(|definition| definition.kind == PartKind::Switch)
                .and_then(|definition| part.keycap.or(definition.keycap));
            let local = if let Some(size) = keycap {
                vec![
                    Vec2 {
                        x: -size.x / 2.0,
                        y: -size.y / 2.0,
                    },
                    Vec2 {
                        x: size.x / 2.0,
                        y: -size.y / 2.0,
                    },
                    Vec2 {
                        x: size.x / 2.0,
                        y: size.y / 2.0,
                    },
                    Vec2 {
                        x: -size.x / 2.0,
                        y: size.y / 2.0,
                    },
                ]
            } else {
                definition.map_or_else(Vec::new, |definition| definition.courtyard.clone())
            };
            // Snap half-frame parts at their evaluated board pose, like the canvas draws them.
            let pose = scene
                .transforms
                .iter()
                .find(|transform| transform.id == part.id)
                .map(|transform| transform.pose)
                .unwrap_or_else(|| {
                    boardstudio_core_kernel::matrix::layout::evaluated_part_pose(document, part)
                });
            let (sin, cos) = pose.rotation.to_radians().sin_cos();
            let world = local
                .into_iter()
                .map(|point| Vec2 {
                    x: pose.at.x + point.x * cos - point.y * sin,
                    y: pose.at.y + point.x * sin + point.y * cos,
                })
                .collect();
            outline_snapping::Origin {
                reference: part.reference.clone(),
                center: pose.at,
                polygon: outline_snapping::convex_hull(world),
            }
        })
        .collect()
}

pub(super) struct GhostRect {
    pub matrix_id: String,
    pub row: u32,
    pub column: u32,
    pub pose: Pose2,
    pub size: Vec2,
}

pub(super) struct PreparedScene<'a> {
    pub document: &'a Arc<ProjectDoc>,
    pub visible_indices: Vec<usize>,
    pub visible: Vec<&'a Part>,
    pub definition_indices: BTreeMap<&'a str, usize>,
    pub definitions: BTreeMap<&'a str, &'a PartDefinition>,
    pub matrices: Vec<&'a Matrix>,
    pub matrix_scenes: BTreeMap<&'a str, &'a MatrixScene>,
    pub dimmed_half: Option<SplitHalf>,
    pub dim_label_anchor: Option<(SplitHalf, f64, f64)>,
    pub is_spacing_ghost: bool,
    pub spacing_note_anchor: Option<(f64, f64, String)>,
    pub badge_highlight: Vec<String>,
    pub label_font: f64,
    view_width_world: f64,
    surface_width_px: f64,
}

impl<'a> PreparedScene<'a> {
    pub(super) fn new(
        source: &'a SceneSource,
        highlights: &'a SceneHighlights,
        viewport: &'a SceneViewport,
    ) -> Self {
        let document = &source.document;
        let scene_data = &source.scene;
        let board_part_ids: HashSet<_> = document
            .boards
            .iter()
            .find(|board| board.id == source.board_id)
            .into_iter()
            .flat_map(|board| board.part_ids.iter().map(String::as_str))
            .collect();
        let visible_indices: Vec<_> = document
            .parts
            .iter()
            .enumerate()
            .filter(|(_, part)| board_part_ids.contains(part.id.as_str()))
            .map(|(index, _)| index)
            .collect();
        let visible: Vec<_> = visible_indices
            .iter()
            .map(|index| &document.parts[*index])
            .collect();
        let definition_indices: BTreeMap<_, _> = document
            .definitions
            .iter()
            .enumerate()
            .map(|(index, definition)| (definition.id.as_str(), index))
            .collect();
        let definitions: BTreeMap<_, _> = document
            .definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect();
        let matrices: Vec<_> = document
            .matrices
            .iter()
            .filter(|matrix| {
                matrix
                    .board_id
                    .as_deref()
                    .is_some_and(|id| id == source.board_id)
                    || (matrix.board_id.is_none()
                        && (matrix
                            .part_ids
                            .iter()
                            .any(|id| board_part_ids.contains(id.as_str()))
                            || (matrix.part_ids.is_empty() && document.boards.len() <= 1)))
            })
            .collect();
        let matrix_scenes: BTreeMap<_, _> = scene_data
            .matrix_scenes
            .iter()
            .map(|matrix| (matrix.matrix_id.as_str(), matrix))
            .collect();

        let preview_active = highlights.preview_active;
        let spacing_note: Option<(f64, f64)> = if preview_active {
            None
        } else {
            highlights
                .spacing_ghost
                .as_ref()
                .map(|ghost| (ghost.axis_x, ghost.delta_mm))
        };

        let dimmed_half = viewport
            .focused_half
            .map(|focused| focused.other())
            .filter(|_| split_focus::has_split(document));
        let dim_label_anchor = compute_dim_label_anchor(
            document,
            &matrices,
            &definitions,
            &matrix_scenes,
            dimmed_half,
        );
        let badge_highlight = viewport
            .anchor_badge
            .as_ref()
            .map(|badge| badge.highlight.clone())
            .unwrap_or_default();
        let view_width_world = viewport.view_width_world;
        let surface_width_px = viewport.surface_width_px;
        let ui_px = |pixels: f64| ui_px_to_world(pixels, view_width_world, surface_width_px);
        let spacing_note_anchor = spacing_note.and_then(|(axis_x, delta_mm)| {
            compute_spacing_note_anchor(
                &matrices,
                &definitions,
                &matrix_scenes,
                axis_x,
                delta_mm,
                ui_px(14.0),
            )
        });
        let label_font = ui_px(11.0);

        Self {
            document,
            visible_indices,
            visible,
            definition_indices,
            definitions,
            matrices,
            matrix_scenes,
            dimmed_half,
            dim_label_anchor,
            is_spacing_ghost: spacing_note.is_some(),
            spacing_note_anchor,
            badge_highlight,
            label_font,
            view_width_world,
            surface_width_px,
        }
    }

    pub(super) fn project(&'a self, transforms: &'a [Transform]) -> Projection<'a> {
        project(
            &self.visible,
            &self.matrices,
            &self.matrix_scenes,
            transforms,
        )
    }

    pub(super) fn collect_ghosts(
        &self,
        projection: &Projection<'_>,
        highlights: &SceneHighlights,
    ) -> Vec<GhostRect> {
        let spacing_source: Option<&Arc<SceneDelta>> = (!highlights.preview_active)
            .then(|| highlights.spacing_ghost.as_ref().map(|ghost| &ghost.scene))
            .flatten();
        let ghost_source: Option<&Arc<SceneDelta>> =
            highlights.accepted_scene.as_ref().or(spacing_source);
        let ghost_matrix_scenes: Option<BTreeMap<&str, &MatrixScene>> = ghost_source.map(|src| {
            src.matrix_scenes
                .iter()
                .map(|matrix| (matrix.matrix_id.as_str(), matrix))
                .collect()
        });
        collect_ghosts(
            &self.matrices,
            &self.definitions,
            &self.matrix_scenes,
            projection,
            ghost_matrix_scenes.as_ref(),
        )
    }

    pub(super) fn px(&self, pixels: f64) -> f64 {
        px_to_world(pixels, self.view_width_world, self.surface_width_px)
    }
}

fn compute_dim_label_anchor(
    document: &ProjectDoc,
    matrices: &[&Matrix],
    definitions: &BTreeMap<&str, &PartDefinition>,
    matrix_scenes: &BTreeMap<&str, &MatrixScene>,
    dimmed_half: Option<SplitHalf>,
) -> Option<(SplitHalf, f64, f64)> {
    let dimmed = dimmed_half?;
    let mut count = 0_u32;
    let (mut sum_x, mut top_y) = (0.0, f64::NEG_INFINITY);
    for matrix in matrices {
        if split_focus::matrix_half(document, &matrix.id) != Some(dimmed) {
            continue;
        }
        let size = resolved_matrix_keycap(
            None,
            definitions.get(matrix.definition_id.as_str()).copied(),
            matrix,
        );
        if let Some(projected) = matrix_scenes.get(matrix.id.as_str()) {
            for cell in projected.cells.iter().filter(|cell| cell.enabled) {
                count += 1;
                sum_x += cell.pose.at.x;
                top_y = top_y.max(cell.pose.at.y + size.y / 2.0);
            }
        }
    }
    (count > 0 && top_y.is_finite()).then(|| (dimmed, sum_x / f64::from(count), top_y))
}

fn collect_ghosts(
    matrices: &[&Matrix],
    definitions: &BTreeMap<&str, &PartDefinition>,
    matrix_scenes: &BTreeMap<&str, &MatrixScene>,
    projection: &Projection<'_>,
    ghost_matrix_scenes: Option<&BTreeMap<&str, &MatrixScene>>,
) -> Vec<GhostRect> {
    let mut ghosts = Vec::new();
    let Some(accepted_scenes) = ghost_matrix_scenes else {
        return ghosts;
    };
    for matrix in matrices {
        let (Some(displayed), Some(accepted)) = (
            matrix_scenes.get(matrix.id.as_str()),
            accepted_scenes.get(matrix.id.as_str()),
        ) else {
            continue;
        };
        for cell in accepted.cells.iter().filter(|cell| cell.enabled) {
            let unchanged = displayed.cells.iter().any(|shown| {
                shown.enabled
                    && shown.row == cell.row
                    && shown.column == cell.column
                    && shown.pose == cell.pose
            });
            if unchanged {
                continue;
            }
            let member = cell
                .member_id
                .as_deref()
                .and_then(|id| projection.visible_by_id.get(id).copied());
            let definition = match member {
                Some(part) => definitions.get(part.definition_id.as_str()).copied(),
                None => definitions.get(matrix.definition_id.as_str()).copied(),
            };
            ghosts.push(GhostRect {
                matrix_id: matrix.id.clone(),
                row: cell.row,
                column: cell.column,
                pose: cell.pose,
                size: resolved_matrix_keycap(member, definition, matrix),
            });
        }
    }
    ghosts
}

fn compute_spacing_note_anchor(
    matrices: &[&Matrix],
    definitions: &BTreeMap<&str, &PartDefinition>,
    matrix_scenes: &BTreeMap<&str, &MatrixScene>,
    axis_x: f64,
    delta_mm: f64,
    gap_world: f64,
) -> Option<(f64, f64, String)> {
    let mut top_y = f64::NEG_INFINITY;
    for matrix in matrices {
        let size = resolved_matrix_keycap(
            None,
            definitions.get(matrix.definition_id.as_str()).copied(),
            matrix,
        );
        if let Some(projected) = matrix_scenes.get(matrix.id.as_str()) {
            for cell in projected.cells.iter().filter(|cell| cell.enabled) {
                top_y = top_y.max(cell.pose.at.y + size.y / 2.0);
            }
        }
    }
    top_y.is_finite().then(|| {
        (
            axis_x,
            top_y + gap_world,
            boardstudio_web_ui_model::spacing_ghost::spacing_note(delta_mm),
        )
    })
}
