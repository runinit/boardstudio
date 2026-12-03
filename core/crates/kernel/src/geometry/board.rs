use super::automatic;
use super::compose::{ComposedOutline, OutlineCache, compose};
use super::features::feature_geometry;
use crate::model::{
    Board, Contour, Finding, OutlineFeature, ProjectDoc, ResolvedMountingTab, Scope, Severity, Vec2,
};

/// A linked refinement whose current projection does not resolve.
///
/// The link stays active: the refinement keeps its settings and choices, the board
/// shows its last valid projection, and a located finding names the board, version and
/// cause. It is not manufactured into a valid current result, so it blocks the
/// affected exports while saving and further editing remain available.
pub struct LinkedProblem {
    pub version_id: String,
    pub version_name: String,
    pub message: String,
}

impl LinkedProblem {
    pub fn finding_id(&self, board_id: &str) -> String {
        format!("board:{board_id}:outline:linked:{}", self.version_id)
    }

    pub fn finding(&self, board_id: &str) -> Finding {
        Finding {
            id: self.finding_id(board_id),
            severity: Severity::Error,
            scope: Scope::Pcb,
            message: format!(
                "Linked refinement {} cannot resolve from the board's current components: {}. Showing its last valid shape; the refinement stays linked and exports stay blocked until it resolves.",
                self.version_name, self.message
            ),
            target_ids: vec![board_id.to_owned(), self.version_id.clone()],
        }
    }
}

/// Compose one board, keeping the link and falling back to the last valid projection
/// when a linked refinement cannot resolve from the current components.
pub(super) fn base_board_composition(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    board: &Board,
) -> (ComposedOutline, Option<LinkedProblem>) {
    let result = compose(
        crate::outline_versions::features(doc, board).iter(),
        cache,
        crate::outline_versions::settings(doc, &board.id),
    );
    let Some(version) = crate::outline_versions::active_version(doc, &board.id) else {
        return (result, None);
    };
    if version.ownership.is_fixed() {
        return (result, None);
    }
    // Only an outline-composition failure is a resolution failure. Clearance,
    // support and overhang findings come from the separate fabrication checks and
    // must report the *current* projection instead of pinning a stale one.
    let failure = result
        .findings
        .iter()
        .find(|finding| {
            finding.severity == Severity::Error && matches!(finding.scope, Scope::Outline)
        })
        .map(|finding| finding.message.clone())
        .or_else(|| {
            result
                .contours
                .is_empty()
                .then(|| "the current components resolve to no board area".to_owned())
        });
    let Some(message) = failure else {
        return (result, None);
    };
    let problem = LinkedProblem {
        version_id: version.id.clone(),
        version_name: version.name.clone(),
        message,
    };
    let mut last_valid = cache.clone();
    for feature in &version.geometry.features {
        let geometry = feature_geometry(doc, feature);
        last_valid
            .paths
            .insert(feature.id().into(), (feature.clone(), geometry));
    }
    let fallback = compose(
        version.geometry.features.iter(),
        &last_valid,
        Some(&version.geometry.settings),
    );
    (fallback, Some(problem))
}

pub(super) fn board_composition(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    board: &Board,
) -> (ComposedOutline, Option<LinkedProblem>) {
    let (mut result, problem) = base_board_composition(doc, cache, board);
    if problem.is_none()
        && !result
            .findings
            .iter()
            .any(|finding| finding.severity == Severity::Error)
        && automatic::has_pcb_features(doc)
    {
        let fixed = crate::outline_versions::active_version(doc, &board.id)
            .is_some_and(|version| version.ownership.is_fixed());
        match automatic::compose_pcb_features(doc, board, &result.contours, fixed) {
            Ok(features) => {
                if let Some(contours) = features.contours {
                    result.base_contours = Some(std::mem::replace(&mut result.contours, contours));
                }
                result.mounting_tabs = features.tabs;
            }
            Err(message) => result.findings.push(Finding {
                id: "outline:pcb-features:invalid".into(),
                severity: Severity::Error,
                scope: Scope::Outline,
                message,
                target_ids: vec![board.id.clone()],
            }),
        }
    }
    (result, problem)
}

/// Accepted board fabrication geometry and its independently usable plate source.
pub struct ResolvedBoardOutline {
    /// Finished body before PCB features. Fixed owners supply their authored perimeter.
    pub base_board_contours: Vec<Contour>,
    pub board_contours: Vec<Contour>,
    pub resolved_mounting_tabs: Vec<ResolvedMountingTab>,
}

pub fn resolve_board_outline(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    board_id: &str,
) -> Result<ResolvedBoardOutline, String> {
    let board = doc
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .ok_or_else(|| format!("Unknown board {board_id}"))?;
    let (result, problem) = board_composition(doc, cache, board);
    if let Some(problem) = problem {
        return Err(problem.message);
    }
    if let Some(finding) = result
        .findings
        .into_iter()
        .find(|finding| finding.severity == Severity::Error)
    {
        return Err(finding.message);
    }
    Ok(ResolvedBoardOutline {
        base_board_contours: result
            .base_contours
            .unwrap_or_else(|| result.contours.clone()),
        board_contours: result.contours,
        resolved_mounting_tabs: result.mounting_tabs,
    })
}

fn board_outline_cache(doc: &ProjectDoc, board: &Board) -> OutlineCache {
    let wanted: Vec<OutlineFeature> = crate::outline_versions::features(doc, board);
    let wanted_ids: std::collections::BTreeSet<&str> =
        wanted.iter().map(OutlineFeature::id).collect();
    let mut cache = OutlineCache {
        layouts: doc.layouts.clone(),
        ..Default::default()
    };
    for feature in doc
        .outline
        .iter()
        .filter(|feature| wanted_ids.contains(feature.id()))
        .cloned()
        .chain(
            crate::outline_versions::active_snapshot(doc, &board.id)
                .map(|_| wanted.clone())
                .unwrap_or_default(),
        )
    {
        let paths = feature_geometry(doc, &feature);
        cache.paths.insert(feature.id().into(), (feature, paths));
    }
    cache
}

/// Resolve one board's outline directly, computing feature geometry only for
/// that board's features. Equivalent to `outlines(doc, None, &[])` followed by
/// [`resolve_board_outline`] for `board_id`, without composing (and discarding)
/// every other board / unowned outline feature. Cache entries are built in the
/// same order `project_outlines` uses (document features first, then the active
/// snapshot's features overwriting by id) so results are identical.
pub fn resolve_board_outline_direct(
    doc: &ProjectDoc,
    board_id: &str,
) -> Result<ResolvedBoardOutline, String> {
    let board = doc
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .ok_or_else(|| format!("Unknown board {board_id}"))?;
    let cache = board_outline_cache(doc, board);
    resolve_board_outline(doc, &cache, board_id)
}

/// Re-compose gasket-tab contours at KiCad's `0.00025 mm` arc-fitting precision
/// when `contours` matches this board's resolved `0.005 mm` runtime outline,
/// preserving exact circle intersections for clipped tab fillets.
pub fn fabrication_board_contours(
    doc: &ProjectDoc,
    board: &Board,
    contours: &[Contour],
) -> Option<Vec<Contour>> {
    if !automatic::has_pcb_tabs(doc) {
        return None;
    }
    let cache = board_outline_cache(doc, board);
    let (base, problem) = base_board_composition(doc, &cache, board);
    if problem.is_some()
        || base
            .findings
            .iter()
            .any(|finding| finding.severity == Severity::Error)
    {
        return None;
    }
    let fixed = crate::outline_versions::active_version(doc, &board.id)
        .is_some_and(|version| version.ownership.is_fixed());
    let coarse = automatic::compose_pcb_features(doc, board, &base.contours, fixed).ok()?;
    if coarse.contours.as_deref().unwrap_or(&base.contours) != contours {
        return None;
    }
    automatic::compose_exact_pcb_features(doc, board, &base.contours, fixed)
        .ok()?
        .contours
}

/// Nominal circular supports for the tab and slot vertices surviving clipping.
/// The exporter only uses candidates which match the accepted contours.
pub fn pcb_feature_arcs(doc: &ProjectDoc, board: &Board) -> Vec<[Vec2; 3]> {
    if automatic::has_pcb_features(doc) {
        automatic::pcb_feature_arcs(doc, board)
    } else {
        Vec::new()
    }
}

/// Recompute every linked alternative and report its failures without letting them
/// block the selected outline or another board (ADR-0001/0002).
pub(super) fn alternative_findings(doc: &ProjectDoc) -> Vec<Finding> {
    let mut findings = vec![];
    for board in &doc.boards {
        let Some(state) = doc
            .board_outlines
            .iter()
            .find(|state| state.board_id == board.id)
        else {
            continue;
        };
        for version in &state.versions {
            if version.ownership.is_fixed()
                || state.active_version_id.as_deref() == Some(version.id.as_str())
            {
                continue;
            }
            let features = crate::outline_versions::resolved_features(doc, &board.id, version);
            let failure = features
                .iter()
                .find_map(|feature| feature_geometry(doc, feature).err())
                .or_else(|| {
                    features
                        .is_empty()
                        .then(|| "it has no boundary features".to_owned())
                });
            let Some(message) = failure else {
                continue;
            };
            findings.push(Finding {
                id: format!("board:{}:outline:linked:{}", board.id, version.id),
                severity: Severity::Error,
                scope: Scope::Pcb,
                message: format!(
                    "Linked refinement {} cannot resolve from the board's current components: {}. It is not selected, so it does not block current output.",
                    version.name, message
                ),
                target_ids: vec![board.id.clone(), version.id.clone()],
            });
        }
    }
    findings
}
