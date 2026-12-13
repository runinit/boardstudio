//! Shared state for internal gasket construction.

use super::super::shared::{Candidate, GasketFoam, GasketSettings};
use super::envelope::InternalEnvelope;
use super::tabs::PcbTab;
use crate::mechanical::keepouts::KeepoutMap;
use crate::model::*;

pub(super) struct InternalGasket<'a> {
    pub(super) document: &'a ProjectDoc,
    pub(super) config: &'a MechanicalConfiguration,
    pub(super) settings: &'a GasketSettings,
    pub(super) style: GasketStyle,
    pub(super) carrier: GasketCarrier,
    pub(super) plate_mode: PlateMode,
    pub(super) closure: &'a CaseClosureSpec,
    pub(super) compression: &'a GasketCompressionSpec,
    pub(super) foam: &'a GasketFoam,
    pub(super) nominal: &'a [Contour],
    pub(super) rings: &'a [Contour],
    /// Pre-tab base rings under `GasketCarrier::Pcb` (tower footprints overlap
    /// the tab solids they carry by design), or physical PCB outer rings under
    /// `GasketCarrier::Plate` so towers, rails, and closures avoid leftover PCB
    /// tab ears on the board.
    pub(super) base_rings: &'a [Contour],
    pub(super) outer: &'a [Contour],
    pub(super) top_opening: &'a [Contour],
    pub(super) keepouts: &'a KeepoutMap,
    pub(super) closures: Vec<(String, Candidate)>,
    pub(super) user_rail_exclusions: Vec<Vec<Vec2>>,
    pub(super) suppressed_rail_ids: Vec<String>,
    pub(super) suppressed_rail_zones: Vec<Vec<Vec2>>,
    pub(super) pcb_tabs: &'a [PcbTab],
    pub(super) shell_openings: &'a [CaseOpening],
    pub(super) accepted_contours: &'a [Contour],
    pub(super) two_piece: Option<&'a TwoPieceSpec>,
    pub(super) env: &'a InternalEnvelope,
}
