use super::automatic::{self, EnvelopeCache};
use super::board::{LinkedProblem, alternative_findings, board_composition};
use super::compose::{ComposedOutline, OutlineCache, compose};
use super::features::feature_geometry_with_reuse;
use crate::model::{
    Board, BoardContours, BoardOutlineScene, CaseOutlineProjection, CasePcbFeatures, Contour,
    Finding, FindingMarker, OutlineFeature, ProjectDoc, Scope, Severity, Vec2,
};

pub type OutlineProjection = (OutlineCache, Vec<Contour>, Vec<Finding>);

pub fn outlines(
    doc: &ProjectDoc,
    previous: Option<&OutlineCache>,
    moved: &[String],
) -> OutlineProjection {
    project_outlines(doc, previous, moved, None).0
}

/// Project the draft's outlines and share the composition with the board scene
/// when the board consumes exactly the project's ordered feature list.
///
/// Keep the cache within one accepted document with stable feature and part
/// order, membership, and envelope sources. Parts outside `moved` must have
/// stationary evaluated poses. Each feature retains at most one union prefix.
pub fn outlines_with_board_reuse(
    doc: &ProjectDoc,
    previous: &OutlineCache,
    moved: &[String],
    cache: &mut EnvelopeCache,
) -> (OutlineProjection, Option<BoardSceneGeometry>) {
    project_outlines(doc, Some(previous), moved, Some(cache))
}

fn shared_outline_board(doc: &ProjectDoc) -> Option<&Board> {
    let [board] = doc.boards.as_slice() else {
        return None;
    };
    // Saved outlines and protected gaps can select different sources or
    // refresh recovery between composition and publication.
    (doc.board_outlines.is_empty()
        && board
            .outline_ids
            .iter()
            .map(String::as_str)
            .eq(doc.outline.iter().map(OutlineFeature::id))
        && !doc.outline.iter().any(|feature| {
            matches!(feature, OutlineFeature::PartEnvelope { settings, .. }
                if settings.repair.as_ref().is_some_and(|repair| !repair.keep_gaps.is_empty()))
        }))
    .then_some(board)
}

fn project_outlines(
    doc: &ProjectDoc,
    previous: Option<&OutlineCache>,
    moved: &[String],
    envelopes: Option<&mut EnvelopeCache>,
) -> (OutlineProjection, Option<BoardSceneGeometry>) {
    let mut cache = OutlineCache {
        layouts: doc.layouts.clone(),
        ..Default::default()
    };
    let mut features: Vec<OutlineFeature> = doc.outline.clone();
    for board in &doc.boards {
        if crate::outline_versions::active_snapshot(doc, &board.id).is_some() {
            features.extend(crate::outline_versions::features(doc, board));
        }
    }
    let shared_board = envelopes.as_ref().and_then(|_| shared_outline_board(doc));
    let mut reuse = envelopes.and_then(|cache| {
        shared_board.map(|_| automatic::EnvelopeReuse {
            moved: moved.iter().map(String::as_str).collect(),
            cache,
            feature_index: 0,
        })
    });
    for (feature_index, feature) in features.into_iter().enumerate() {
        let paths = previous
            .filter(|old| old.layouts == doc.layouts)
            .and_then(|old| old.paths.get(feature.id()))
            .filter(|(old_feature, _)| old_feature == &feature && !depends_on(&feature, moved))
            .map(|(_, paths)| paths.clone())
            .unwrap_or_else(|| {
                if let Some(reuse) = &mut reuse {
                    reuse.feature_index = feature_index;
                }
                feature_geometry_with_reuse(doc, &feature, reuse.as_mut())
            });
        if let Some((shadowed, _)) = cache.paths.insert(feature.id().into(), (feature, paths)) {
            cache.shadowed.insert(shadowed.id().into());
        }
    }
    // Independent board composition takes the first feature for a duplicate ID.
    let pcb_features = automatic::has_pcb_features(doc);
    if let Some(board) = shared_board.filter(|_| cache.paths.len() == doc.outline.len()) {
        let result = if pcb_features {
            board_composition(doc, &cache, board).0
        } else {
            compose(doc.outline.iter(), &cache, None)
        };
        let contours = result.contours.clone();
        let findings = result.findings.clone();
        let mut geometry = BoardSceneGeometry::default();
        geometry.push_board(doc, &cache, board, result, None);
        return ((cache, contours, findings), Some(geometry));
    }
    let (contours, mut findings) = if doc
        .boards
        .iter()
        .any(|board| crate::outline_versions::active_snapshot(doc, &board.id).is_some())
        || pcb_features
    {
        let mut contours = vec![];
        let mut findings = vec![];
        for board in &doc.boards {
            let (result, problem) = board_composition(doc, &cache, board);
            if let Some(problem) = &problem {
                findings.push(problem.finding(&board.id));
            }
            contours.extend(result.contours);
            findings.extend(result.findings);
        }
        // Outlines without a board owner retain their existing scripting behavior.
        let result = compose(
            doc.outline.iter().filter(|feature| {
                !doc.boards
                    .iter()
                    .any(|board| board.outline_ids.iter().any(|id| id == feature.id()))
            }),
            &cache,
            None,
        );
        contours.extend(result.contours);
        findings.extend(result.findings);
        (contours, findings)
    } else {
        let result = compose(doc.outline.iter(), &cache, None);
        (result.contours, result.findings)
    };
    findings.extend(alternative_findings(doc));
    ((cache, contours, findings), None)
}

fn depends_on(feature: &OutlineFeature, moved: &[String]) -> bool {
    crate::outline_controls::dependencies(feature)
        .iter()
        .any(|id| moved.iter().any(|moved| moved == id))
}

pub fn board_outline_scenes(doc: &ProjectDoc, cache: &OutlineCache) -> Vec<BoardOutlineScene> {
    doc.boards
        .iter()
        .map(|board| {
            let (mut result, _) = board_composition(doc, cache, board);
            take_board_outline_scene(doc, board, &mut result)
        })
        .collect()
}

fn take_board_outline_scene(
    doc: &ProjectDoc,
    board: &Board,
    result: &mut ComposedOutline,
) -> BoardOutlineScene {
    // A linked refinement's material bridges follow its current projection.
    let bridges = match crate::outline_versions::active_version(doc, &board.id) {
        Some(version) if version.ownership.is_fixed() => {
            crate::outline_versions::active_snapshot(doc, &board.id)
                .map(|snapshot| snapshot.bridges.clone())
                .unwrap_or_else(|| std::mem::take(&mut result.bridges))
        }
        _ => std::mem::take(&mut result.bridges),
    };
    BoardOutlineScene {
        board_id: board.id.clone(),
        source_contours: std::mem::take(&mut result.source),
        bridges,
        gaps: std::mem::take(&mut result.gaps),
        case_outline: None,
    }
}

fn take_case_outline(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    board: &Board,
    result: &mut ComposedOutline,
) -> Option<CaseOutlineProjection> {
    // Case drops second-board pair records after materializing them. Keep those
    // scopes on the direct path until their projected outline inputs are proven equal.
    if doc.mirrored_pairs.iter().any(|pair| {
        matches!(
            pair.destination,
            boardstudio_model::mirrored_half::MirrorDestination::SecondBoard(_)
        )
    }) || crate::outline_versions::active_snapshot(doc, &board.id).is_some()
    {
        return None;
    }
    // A generated board reads its ordered IDs from the document. A project-wide
    // cache entry can instead come from a different board's active snapshot.
    if board.outline_ids.iter().enumerate().any(|(index, id)| {
        cache.shadowed.contains(id)
            || board.outline_ids[..index].contains(id)
            || !cache.paths.get(id).is_some_and(|(cached, _)| {
                doc.outline.iter().find(|feature| feature.id() == id) == Some(cached)
            })
    }) {
        return None;
    }
    Some(
        if let Some(finding) = result
            .findings
            .iter()
            .find(|finding| finding.severity == Severity::Error)
        {
            CaseOutlineProjection::Failed(finding.message.as_str().into())
        } else if result.base_contours.is_some() || !result.mounting_tabs.is_empty() {
            CaseOutlineProjection::PcbFeatures(std::sync::Arc::new(CasePcbFeatures {
                base_contours: result.base_contours.take(),
                mounting_tabs: std::mem::take(&mut result.mounting_tabs),
            }))
        } else {
            CaseOutlineProjection::Unchanged
        },
    )
}

#[derive(Clone, Default)]
pub struct BoardSceneGeometry {
    pub contours: Vec<BoardContours>,
    pub outlines: Vec<BoardOutlineScene>,
    pub findings: Vec<Finding>,
    pub markers: Vec<FindingMarker>,
}

impl BoardSceneGeometry {
    fn push_board(
        &mut self,
        doc: &ProjectDoc,
        cache: &OutlineCache,
        board: &Board,
        mut result: ComposedOutline,
        problem: Option<LinkedProblem>,
    ) {
        let mut outline = take_board_outline_scene(doc, board, &mut result);
        if problem.is_none() {
            outline.case_outline = take_case_outline(doc, cache, board, &mut result);
        }
        self.outlines.push(outline);
        self.contours.push(finish_board_contours(
            board,
            result,
            problem,
            &mut self.findings,
            &mut self.markers,
        ));
    }
}

/// Project the source and fabricated outlines from one composition per board.
pub fn board_scene_geometry(doc: &ProjectDoc, cache: &OutlineCache) -> BoardSceneGeometry {
    let mut scene = BoardSceneGeometry::default();
    for board in &doc.boards {
        let (result, problem) = board_composition(doc, cache, board);
        scene.push_board(doc, cache, board, result, problem);
    }
    scene
}

pub fn board_contours(
    doc: &ProjectDoc,
    cache: &OutlineCache,
) -> (Vec<BoardContours>, Vec<Finding>, Vec<FindingMarker>) {
    let mut boards = Vec::with_capacity(doc.boards.len());
    let mut findings = vec![];
    let mut markers = vec![];
    for board in &doc.boards {
        let (result, problem) = board_composition(doc, cache, board);
        boards.push(finish_board_contours(
            board,
            result,
            problem,
            &mut findings,
            &mut markers,
        ));
    }
    (boards, findings, markers)
}

fn finish_board_contours(
    board: &Board,
    result: ComposedOutline,
    problem: Option<LinkedProblem>,
    findings: &mut Vec<Finding>,
    markers: &mut Vec<FindingMarker>,
) -> BoardContours {
    markers.extend(corner_markers_for(&board.id, &result.corner_locations));
    if let Some(problem) = problem {
        // The last valid shape is what the board displays; the finding identifies
        // the board and version it belongs to and locates it on the workbench.
        markers.push(FindingMarker {
            finding_id: problem.finding_id(&board.id),
            board_id: board.id.clone(),
            contours: result
                .contours
                .iter()
                .filter(|contour| !contour.hole)
                .cloned()
                .collect(),
        });
    }
    findings.extend(result.findings.into_iter().map(|problem| {
        Finding {
            id: format!("board:{}:feature:{}", board.id, problem.id),
            severity: problem.severity,
            scope: Scope::Pcb,
            message: problem.message,
            target_ids: vec![board.id.clone()]
                .into_iter()
                .chain(problem.target_ids)
                .collect(),
        }
    }));
    BoardContours {
        board_id: board.id.clone(),
        contours: result.contours,
    }
}

/// Mark only the vertices where finishing actually reduced the requested size.
fn corner_markers_for(board_id: &str, locations: &[Vec2]) -> Vec<FindingMarker> {
    if locations.is_empty() {
        return vec![];
    }
    let contours: Vec<_> = locations
        .iter()
        .map(|p| Contour {
            hole: false,
            points: vec![
                Vec2 {
                    x: p.x - 0.8,
                    y: p.y - 0.8,
                },
                Vec2 {
                    x: p.x + 0.8,
                    y: p.y - 0.8,
                },
                Vec2 {
                    x: p.x + 0.8,
                    y: p.y + 0.8,
                },
                Vec2 {
                    x: p.x - 0.8,
                    y: p.y + 0.8,
                },
            ],
        })
        .collect();
    [
        "outline:corners:fitted".to_owned(),
        format!("board:{board_id}:feature:outline:corners:fitted"),
    ]
    .into_iter()
    .map(|finding_id| FindingMarker {
        finding_id,
        board_id: board_id.to_owned(),
        contours: contours.clone(),
    })
    .collect()
}
