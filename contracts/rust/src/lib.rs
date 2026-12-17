//! Wire types and lightweight input-topology predicates shared by the document engine and CAD adapter.
//! No geometry engine, worker, or platform dependencies belong in this crate.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
mod case;
mod collision;
mod export;
pub mod feature_edges;
pub mod keycap_roof;
mod part_types;
mod polygon;
pub mod polygon_inset;
mod primitives;
pub mod qualification;
mod ring_topology;
mod socket_hardware;
pub mod step_wire;

pub use self::export::{ExportMeshOptions, ExportMeshQuality, StlVerificationReport};
pub use self::feature_edges::{
    FxBuildHasher, FxHasher, feature_edges_from_triangles, quantize_coord, quantize_point,
};
pub use self::part_types::{
    EnvelopeOrigin, EnvelopeSource, MatrixTerminals, Pad, PadShape, PartKind, PartModel,
    ReservedNet, SocketConstruction, SocketContactGroup, SocketLayout, SocketRequirement,
};
pub use self::polygon::{path_contains, path_signed_area, polygon_contains, polygon_signed_area};
pub use self::polygon_inset::{
    PolygonInset, box_hit, box2, edges_cross, in_poly, inset_ccw_polygon, poly_dist, seg_dist,
    signed_area_2d, simplify_collinear, strictly_inside, strictly_outside,
};
pub use self::primitives::{
    MAX_COORDINATE_MM, MechanicalDrillShape, MechanicalShape, Side, Vec2, Vec3,
};
pub use self::step_wire::{
    CadBounds, CadGeneratedAnalysis, CadGeneratedFaceOccurrence, CadGeneratedSourceFace,
    CadStepAccuracy, CadStepFaceOccurrence, CadStepLineOccurrence, CadStepPrecision,
    CadStepSourceFace, CadStepUncertainty, CadVendorStep,
};

pub use self::collision::{
    AffineTransformError, CadStepImportOptions, ClosestPointsWitness, ContactWitness,
    MAX_PAIR_BUFFER_BYTES, MAX_SAFE_INTEGER, MeshObservation, QualifiedCollisionOperand,
    QualifiedCollisionQuery, RawCollisionOperand, RawCollisionQuery, TrianglePairProvenance,
    TriangleProvenance, checked_pair_buffer_bytes, is_sha256_hex, triangle_tag_buffer_bytes,
    validate_affine_row_transform, validate_triangle_tag_buffers,
};

pub use self::case::{
    BodyOp, BodyRole, CableAccessSpec, CableOvermoldSpec, CaseAssemblyIR, CaseBody, CaseIR,
    CasePcbCircularSupport, CasePcbDrill, CasePcbSlot, CasePcbSource, CasePcbSourceContour,
    CasePcbSourcePrimitive, Contour, ExactRing, ExplosionGroup, FeatureSemantic, GasketContactZone,
    McuPinPreset, MountingTabInterface, PartStackSpec, PcbSocketPreset, PortInterface, Pose3,
    PreparedCaseAssemblyIR, PreparedCaseIR, PreparedCaseRegion, RecessSpec, RingSegment,
    SocketKind, TabKeepoutPolicy, TopInterface, TopInterfaceFace,
};
pub use self::socket_hardware::{
    DecodedSocketSpec, FEMALE_CONTACT_MM, KIPRJMOD_PREFIX, McuPinVisual, MountingBomItem,
    PARAMETRIC_SOCKET_ASSET_PREFIX, PARAMETRIC_SOCKET_PATH_PREFIX, PARAMETRIC_SOCKET_PATH_SUFFIX,
    SOCKET_TAIL_DIAMETER_MM, SocketHardwareKind, SocketHardwareOwner, SocketHardwarePiece,
    decode_socket_spec, describe_mcu_pin, describe_pcb_preset, is_parametric_socket_asset_id,
    is_parametric_socket_path, mcu_pin_visual, parametric_socket_asset_id, parametric_socket_path,
    parametric_socket_spec_from_asset_id, parametric_socket_spec_from_path, pin_style_from_token,
    pin_style_token,
};
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pose2 {
    pub at: Vec2,
    pub rotation: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeycapProfile {
    Cherry,
    Oem,
    Dcs,
    Dsa,
    Sa,
    HiPro,
    G20,
    Choc,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeycapMount {
    Mx,
    ChocV1,
    ChocV2,
    Alps,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeycapConfiguration {
    pub boards: BTreeMap<String, KeycapBoardSettings>,
    pub matrices: BTreeMap<String, KeycapMatrixSettings>,
    pub keys: BTreeMap<String, KeycapKeySettings>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeycapBoardSettings {
    pub color: String,
    pub legend_color: String,
    pub clearance: f64,
}
impl Default for KeycapBoardSettings {
    fn default() -> Self {
        Self {
            color: "#e8e4dc".into(),
            legend_color: "#202630".into(),
            clearance: 0.5,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeycapMatrixSettings {
    pub profile: Option<KeycapProfile>,
    pub mount: Option<KeycapMount>,
    pub first_row: u8,
    pub wall_thickness: f64,
}
impl Default for KeycapMatrixSettings {
    fn default() -> Self {
        Self {
            profile: None,
            mount: None,
            first_row: 1,
            wall_thickness: 1.2,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeycapKeySettings {
    pub mount: Option<KeycapMount>,
    pub legend: Option<String>,
    pub color: Option<String>,
    pub row: Option<u8>,
    pub units: Option<Vec2>,
    pub profile: Option<KeycapProfile>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeycapSpec {
    pub id: String,
    pub reference: String,
    pub profile: KeycapProfile,
    pub mount: KeycapMount,
    pub row: u8,
    pub size: Vec2,
    pub top_size: Vec2,
    pub height: f64,
    pub tilt: f64,
    pub dish_depth: f64,
    pub spherical: bool,
    pub wall_thickness: f64,
    pub pose: Pose2,
    pub side: Side,
    pub z: f64,
    pub travel: f64,
    pub legend: String,
    pub color: String,
    pub legend_color: String,
}

/// Reports whether a support-prism ring crosses or touches itself.
///
/// Exact consecutive duplicates and one repeated closing point are ignored in
/// the local predicate input. The caller's points are never changed. Predicate
/// signs are exact for the represented f64 coordinates; no grid or tolerance
/// is applied. Non-finite points fail closed as `true`. Callers remain
/// responsible for vertex-count, area, and height checks.
///
/// Delegates to the X-sweep cached exact predicate in
/// `ring_topology` so both entry points share one collinear-touching semantic.
pub fn support_polygon_has_self_intersection(points: &[[f64; 2]]) -> bool {
    ring_topology::ring_has_self_intersection(points)
}

/// A normalized profile region: counter-clockwise exterior and clockwise holes.
pub type NormalizedProfileRegion = (Vec<[f64; 2]>, Vec<Vec<[f64; 2]>>);

/// Validates and normalizes one prepared case profile region.
///
/// The returned exterior is counter-clockwise and holes are clockwise. Exact
/// consecutive duplicates and one closing duplicate are removed in the
/// returned coordinates. Rings must be finite, simple, nonzero-area, and each
/// hole must be strictly contained by the exterior without touching or
/// nesting another hole. Inputs are never changed.
pub fn normalize_case_profile_region(
    exterior: &[[f64; 2]],
    holes: &[Vec<[f64; 2]>],
) -> Result<NormalizedProfileRegion, String> {
    ring_topology::normalize_case_profile_region(exterior, holes)
}

#[cfg(test)]
mod support_polygon_tests {
    use super::support_polygon_has_self_intersection as self_intersects;

    #[test]
    fn non_finite_support_points_fail_closed() {
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(self_intersects(&[[0., 0.], [2., 0.], [0., invalid]]));
        }
    }

    #[test]
    fn detects_crossings_touches_and_nonadjacent_overlap() {
        let star = (0..5)
            .map(|i| {
                let a = std::f64::consts::TAU * ((i * 2) % 5) as f64 / 5.0
                    - std::f64::consts::FRAC_PI_2;
                [10.0 + 8.0 * a.cos(), 10.0 + 8.0 * a.sin()]
            })
            .collect::<Vec<_>>();
        assert!(self_intersects(&star));
        assert!(self_intersects(&[
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 4.0],
            [2.0, 0.0],
            [0.0, 4.0],
        ]));
        assert!(self_intersects(&[
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 4.0],
            [2.0, 0.0],
            [1.0, 0.0],
            [0.0, 4.0],
        ]));
        assert!(
            self_intersects(&[[0.0, 0.0], [4.0, 0.0], [2.0, 0.0], [2.0, 4.0],]),
            "adjacent collinear reversal overlaps itself"
        );
        assert!(
            !self_intersects(&[[0.0, 0.0], [2.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0],]),
            "straight collinear continuation remains valid"
        );
    }

    #[test]
    fn exact_orientation_covers_subnormal_products_and_large_finite_inputs() {
        fn exact_sign(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> i8 {
            use num_rational::BigRational;
            use num_traits::Zero;
            let exact =
                |value: f64| BigRational::from_float(value).expect("finite test coordinate");
            let (ax, ay) = (exact(a[0]), exact(a[1]));
            let (bx, by) = (exact(b[0]), exact(b[1]));
            let (cx, cy) = (exact(c[0]), exact(c[1]));
            let determinant = (&bx - &ax) * (&cy - &ay) - (&by - &ay) * (&cx - &ax);
            if determinant > BigRational::zero() {
                1
            } else if determinant < BigRational::zero() {
                -1
            } else {
                0
            }
        }
        assert_eq!(exact_sign([0.0, 0.0], [1e-200, 0.0], [0.0, 1e-200]), 1);
        assert_eq!(exact_sign([0.0, 0.0], [1e200, 0.0], [0.0, 1e200]), 1);
        assert_eq!(
            exact_sign(
                [1e16, 1e16],
                [1e16 + 2.0, 1e16 + 2.0],
                [1e16 + 4.0, 1e16 + 6.0]
            ),
            1
        );
        // Axis-aligned collinear triples hit the exact fast path and report a
        // reversal; non-degenerate subnormal/large triangles stay simple.
        assert!(self_intersects(&[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]]));
        assert!(self_intersects(&[[0.0, 0.0], [0.0, 1.0], [0.0, 2.0]]));
        assert!(!self_intersects(&[
            [0.0, 0.0],
            [1e-200, 0.0],
            [0.0, 1e-200]
        ]));
        assert!(!self_intersects(&[[0.0, 0.0], [1e200, 0.0], [0.0, 1e200]]));
    }

    #[test]
    fn near_touch_and_collinear_contact_match_exact_semantics() {
        // Near-touch with a 1e-12 gap stays valid; exact vertex contact fails.
        assert!(!self_intersects(&[
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 4.0],
            [2.0, 1e-12],
            [0.0, 4.0],
        ]));
        assert!(self_intersects(&[
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 4.0],
            [2.0, 0.0],
            [0.0, 4.0],
        ]));
        // Shared collinear overlap beyond an endpoint is a touch.
        assert!(self_intersects(&[
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 1.0],
            [2.0, 1.0],
            [2.0, 0.0],
            [0.0, 1.0],
        ]));
        // Fewer than three distinct vertices never self-intersect.
        assert!(!self_intersects(&[[0.0, 0.0], [1.0, 0.0]]));
        assert!(!self_intersects(&[[0.0, 0.0], [0.0, 0.0], [0.0, 0.0]]));
    }

    #[test]
    fn exact_duplicates_and_nearby_distinct_edges_are_preserved() {
        let ring = [
            [0.0, 0.0],
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [1e-10, 10.0],
            [1e-10, 5.0],
            [0.0, 5.0],
            [0.0, 0.0],
        ];
        let input_copy = ring;
        assert!(!self_intersects(&ring));
        assert_eq!(ring, input_copy, "predicate must not mutate caller points");
    }

    #[test]
    fn vec2_is_finite_rejects_nan_and_infinity() {
        use crate::Vec2;
        assert!(Vec2 { x: 1.0, y: -2.5 }.is_finite());
        assert!(
            !Vec2 {
                x: f64::NAN,
                y: 0.0
            }
            .is_finite()
        );
        assert!(
            !Vec2 {
                x: 0.0,
                y: f64::INFINITY
            }
            .is_finite()
        );
    }
}
