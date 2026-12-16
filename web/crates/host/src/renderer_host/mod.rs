//! Packaged renderer initialization and lifetime of a canvas attachment.
//!
//! The backend is selected by target (`web.rs` on wasm32, `inert.rs`
//! natively); both expose the same item names so viewport code calls without
//! `cfg`. The wasm backend materializes scene packets for JavaScript.
#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod backend;
#[cfg(not(target_arch = "wasm32"))]
#[path = "inert.rs"]
mod backend;

#[cfg(any(target_arch = "wasm32", test))]
mod body_patch;
#[cfg(any(target_arch = "wasm32", test))]
mod model_reuse;

use boardstudio_model::model::{BoardReference, Contour, PcbPreview};
use boardstudio_model::scope::Scope;
use std::rc::Rc;

pub use backend::*;

/// Scene payload and warm-pool matching metadata for [`RendererPageHost::acquire_pooled_with_meshes`].
pub struct PooledSceneRequest<'a> {
    pub input: serde_json::Value,
    pub meshes: Option<&'a SceneMeshBuffers>,
    pub sequence: u64,
    pub scene_key: Option<String>,
    pub case_scene: Option<CaseCanvasScene<'a>>,
    pub initial_pose: Option<&'a str>,
    pub initial_display_state: Option<serde_json::Value>,
}

/// Backend-selected warm-pool capacity: Layout 3D, Keycaps 3D and Case 3D
/// canvases all stay warm simultaneously across intra-project switches.
/// The wasm backend parks canvases here; the native backend has no canvases.
/// Only compiled where a backend can reference it (wasm) or under test.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const WARM_POOL_CAPACITY: usize = 3;

/// Placement decision for parking a canvas into the bounded warm pool.
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ParkPlacement {
    /// Park the canvas, first evicting the pool slot at `evict` (`None` when
    /// the pool still has room).
    Park { evict: Option<usize> },
    /// Drop the parking canvas instead of parking it.
    Dispose,
}

/// Decide where a parking canvas goes. An unkeyed scratch canvas (Parts or a
/// draft preview) must never clobber a keyed warm scene, so when the pool is
/// already full of keyed canvases it is disposed immediately. Otherwise an
/// unkeyed slot is evicted before FIFO-evicting the oldest keyed slot.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn park_placement(pool_keyed: &[bool], parking_keyed: bool) -> ParkPlacement {
    if !parking_keyed && pool_keyed.iter().filter(|keyed| **keyed).count() >= WARM_POOL_CAPACITY {
        return ParkPlacement::Dispose;
    }
    if pool_keyed.len() < WARM_POOL_CAPACITY {
        return ParkPlacement::Park { evict: None };
    }
    ParkPlacement::Park {
        evict: Some(pool_keyed.iter().rposition(|keyed| !keyed).unwrap_or(0)),
    }
}

/// Warm-pool readiness for an exact `scene_key` hit. A disposed or
/// context-lost parked canvas is never a warm hit (the acquire path discards
/// it), so readiness queries must ignore it too. Pure over the borrowed pool
/// fields so native unit tests cover the wasm `has_parked_scene` query.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn parked_scene_hit(
    parked_key: Option<&str>,
    key: &str,
    disposed: bool,
    lost: bool,
) -> bool {
    !disposed && !lost && parked_key == Some(key)
}

/// Warm-pool readiness for a retained Case scene while its updated PCB is still
/// being prepared. Mirrors `Canvas::defer_case_scene` (the acquire/start path):
/// only a ready parked Case canvas for the same location skips `submit_scene`
/// and `resize()` when the incoming projection has `!scene.pcb_ready`.
/// When `scene.pcb_ready` is true and the scene changed (no exact `scene_key`
/// hit), mounting must still take the cold-mount paint debounce rather than
/// uploading the changed scene synchronously on the click frame.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn parked_case_hit(
    parked_key: Option<&str>,
    parked_scope: Option<&Scope>,
    parked_pcb_ready: bool,
    scene: CaseCanvasScene<'_>,
    disposed: bool,
    lost: bool,
) -> bool {
    !disposed
        && !lost
        && !scene.pcb_ready
        && parked_pcb_ready
        && parked_key.is_some()
        && parked_scope.is_some_and(|scope| scope.same_location(scene.scope))
}

#[derive(Debug, PartialEq, Eq)]
pub enum RendererStatus {
    ContextLost,
    ContextRestored,
    Resized,
    Error(String),
}

/// A 3D world point projected into canvas-local CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedPoint {
    pub x: f64,
    pub y: f64,
    pub visible: bool,
}

/// Accessibility and DOM attributes applied to the pooled 3D `<canvas>` on mount/reattach.
#[derive(Clone, Copy, Debug)]
pub struct CanvasAttributes<'a> {
    pub accessible_name: &'a str,
    pub case_viewer: bool,
}

#[derive(Clone, Copy)]
/// A Case projection may lack the newly accepted PCB while its preview is prepared.
pub struct CaseCanvasScene<'a> {
    pub scope: &'a Scope,
    pub pcb_ready: bool,
}

/// A board packet stays in JavaScript memory while the page and renderer retain it.
#[derive(Clone, Debug)]
pub struct BoardMeshes {
    pub key: String,
    #[cfg(target_arch = "wasm32")]
    pub buffer: js_sys::ArrayBuffer,
}

#[derive(Clone, Debug)]
pub enum BoardMeshReply {
    Prebuilt(Rc<BoardMeshes>),
    Surfaces(Rc<PcbPreview>),
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Debug)]
pub struct PendingBoardMeshes(
    futures_util::future::Shared<
        futures_channel::oneshot::Receiver<Result<BoardMeshReply, String>>,
    >,
);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub struct PendingBoardMeshes;

#[cfg(target_arch = "wasm32")]
impl PendingBoardMeshes {
    pub fn new(reply: futures_channel::oneshot::Receiver<Result<BoardMeshReply, String>>) -> Self {
        use futures_util::FutureExt as _;
        Self(reply.shared())
    }

    /// Meshes already in hand, such as a cache hit. They read as ready at once.
    pub fn ready(reply: BoardMeshReply) -> Self {
        use futures_util::FutureExt as _;
        let (send, receive) = futures_channel::oneshot::channel();
        let _ = send.send(Ok(reply));
        let meshes = Self::new(receive);
        // `Shared::peek` reports the output only after a poll completes it.
        let _ = meshes.0.clone().now_or_never();
        meshes
    }

    fn result(&self) -> Result<&BoardMeshReply, String> {
        self.0
            .peek()
            .ok_or("Board meshes are still being prepared")?
            .as_ref()
            .map_err(|_| "Board mesh worker abandoned the preview")?
            .as_ref()
            .map_err(Clone::clone)
    }
}

#[cfg(target_arch = "wasm32")]
enum CaseBoardSource<'a> {
    Prebuilt(&'a BoardMeshes),
    Surfaces(&'a PcbPreview),
}

/// The immutable PCB source shared by Case projections and renderer replay.
#[derive(Debug)]
pub struct CaseSceneBase {
    preview: PcbPreview,
    contours: Vec<Contour>,
    reference: Option<BoardReference>,
    #[cfg(target_arch = "wasm32")]
    board_meshes: Option<PendingBoardMeshes>,
    #[cfg(target_arch = "wasm32")]
    object: std::cell::OnceCell<js_sys::Object>,
}

impl CaseSceneBase {
    pub fn new(
        preview: PcbPreview,
        contours: Vec<Contour>,
        reference: Option<BoardReference>,
    ) -> Self {
        Self {
            preview,
            contours,
            reference,
            #[cfg(target_arch = "wasm32")]
            board_meshes: None,
            #[cfg(target_arch = "wasm32")]
            object: std::cell::OnceCell::new(),
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn with_board_meshes(mut self, board_meshes: Option<PendingBoardMeshes>) -> Self {
        self.board_meshes = board_meshes;
        self
    }

    pub fn board_meshes_pending(&self) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            self.board_meshes
                .as_ref()
                .is_some_and(|meshes| meshes.0.peek().is_none())
        }
        #[cfg(not(target_arch = "wasm32"))]
        false
    }

    pub async fn wait_for_board_meshes(&self) {
        #[cfg(target_arch = "wasm32")]
        if let Some(meshes) = &self.board_meshes {
            let _ = meshes.0.clone().await;
        }
    }

    pub fn outline(thickness: f64, contours: Vec<Contour>) -> Self {
        Self::new(
            PcbPreview {
                revision: 0,
                thickness,
                contours: Vec::new(),
                surfaces: Vec::new(),
                holes: Vec::new(),
                models: Vec::new(),
                diagnostics: Vec::new(),
            },
            contours,
            None,
        )
    }

    pub fn preview(&self) -> &PcbPreview {
        &self.preview
    }

    pub fn contours(&self) -> &[Contour] {
        &self.contours
    }

    pub fn reference(&self) -> Option<&BoardReference> {
        self.reference.as_ref()
    }

    #[cfg(any(target_arch = "wasm32", test))]
    fn same_placement(&self, other: &Self) -> bool {
        let placement = |reference: Option<&BoardReference>| {
            reference.map(|reference| (reference.pose, reference.elevation))
        };
        self.preview.thickness == other.preview.thickness
            && placement(self.reference()) == placement(other.reference())
    }

    #[cfg(any(target_arch = "wasm32", test))]
    fn same_board(&self, other: &Self) -> bool {
        if !self.same_placement(other)
            || self.contours != other.contours
            || self.preview.models != other.preview.models
        {
            return false;
        }
        #[cfg(target_arch = "wasm32")]
        {
            let Ok((left, right)) = self
                .board_source()
                .and_then(|left| other.board_source().map(|right| (left, right)))
            else {
                return false;
            };
            match (left, right) {
                (CaseBoardSource::Prebuilt(left), CaseBoardSource::Prebuilt(right)) => {
                    left.key == right.key
                }
                (CaseBoardSource::Surfaces(left), CaseBoardSource::Surfaces(right)) => {
                    left.holes == right.holes && left.surfaces == right.surfaces
                }
                _ => false,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.preview.holes == other.preview.holes
                && self.preview.surfaces == other.preview.surfaces
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn board_source(&self) -> Result<CaseBoardSource<'_>, String> {
        Ok(
            match self
                .board_meshes
                .as_ref()
                .map(PendingBoardMeshes::result)
                .transpose()?
            {
                Some(BoardMeshReply::Prebuilt(meshes)) => CaseBoardSource::Prebuilt(meshes),
                Some(BoardMeshReply::Surfaces(preview)) => CaseBoardSource::Surfaces(preview),
                None => CaseBoardSource::Surfaces(&self.preview),
            },
        )
    }
}

/// Companion half mesh payload carried alongside the primary board in a
/// two-half assembly (e.g. left/right split halves) with an explicit half id
/// and 4x4 column-major transform.
#[derive(Clone, Default)]
pub struct HalfSceneMeshBuffers {
    pub half_id: String,
    pub transform: [f32; 16],
    pub mirrored: bool,
    pub meshes: SceneMeshBuffers,
}

/// Typed mesh payload transferred to the 3D renderer as `Float32Array` buffers instead of
/// JSON number arrays, avoiding per-coordinate JS/WASM boundary calls.
#[derive(Clone, Default)]
pub struct SceneMeshBuffers {
    pub bodies: Vec<SceneMeshEntry>,
    pub models: Vec<SceneMeshEntry>,
    pub base_scene: Option<Rc<CaseSceneBase>>,
    /// Optional geometry hashes parallel to `bodies`. Missing hashes use Rc identity.
    pub body_hashes: Vec<Option<u64>>,
    pub legends: Rc<[LegendDecal]>,
    pub halves: Vec<HalfSceneMeshBuffers>,
}

/// Format a `[tx, ty, tz, yaw, pitch, distance, fov_y_degrees]` camera pose into
/// the `"pose:..."` command string accepted by `Renderer::view`.
pub fn format_camera_pose_command(pose: &[f32; 7]) -> Result<String, String> {
    if !pose.iter().all(|value| value.is_finite()) || pose[5] <= 0.0 || pose[6] <= 0.0 {
        return Err("Camera pose values must be finite with positive distance and FOV".into());
    }
    Ok(format!(
        "pose:{},{},{},{},{},{},{}",
        pose[0], pose[1], pose[2], pose[3], pose[4], pose[5], pose[6]
    ))
}

/// An indexed roof patch in the same coordinate frame as its owner mesh.
/// UVs are relative to the legend's atlas cell, with V increasing down.
#[derive(Clone, Debug, PartialEq)]
pub struct LegendDecal {
    pub owner_id: String,
    pub text: String,
    pub color: String,
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

#[derive(Clone)]
pub struct SceneMeshEntry {
    pub id: String,
    pub name: Option<String>,
    pub color: Option<String>,
    pub explosion_group: Option<String>,
    pub positions: std::rc::Rc<[f32]>,
    pub normals: std::rc::Rc<[f32]>,
    pub colors: Option<std::rc::Rc<[f32]>>,
    pub lines: Option<std::rc::Rc<[f32]>>,
    /// Precomputed split feature edges (`3 * N` floats each), matching
    /// `BodyInput.edgeStarts`/`edgeEnds`. Both present together or both
    /// omitted; an empty pair means "precomputed: 0 feature edges".
    pub edge_starts: Option<std::rc::Rc<[f32]>>,
    pub edge_ends: Option<std::rc::Rc<[f32]>>,
}

pub(crate) type Status = std::rc::Rc<dyn Fn(RendererStatus)>;

/// One board outline contour in board-local millimetres.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineContour {
    pub points: Vec<[f32; 2]>,
    pub hole: bool,
}

/// A live drag's new board outline. The renderer re-tessellates it against the
/// accepted board's thickness, placement and drills; `keep_holes` keeps those
/// drills, which stay valid only while no part moved.
#[derive(Clone, Debug, PartialEq)]
pub struct TransientBoardOutline {
    pub contours: Vec<OutlineContour>,
    pub keep_holes: bool,
}

/// Live object tint. Interference uses the destructive/warning theme tokens
/// and takes priority over placement focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlightSeverity {
    Active,
    Dim,
    Red,
    Amber,
}

/// One render object tinted for live interference feedback. The frame's
/// highlight list is the full tint set: objects not named render normally.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveHighlight {
    pub id: String,
    pub severity: HighlightSeverity,
}

/// One transient proxy mesh standing in for geometry fused into exact CSG
/// bodies (gasket pads, mount bosses, port openings). `id` is the render
/// object the frame poses through `ids`/`matrices`; `mesh` carries its
/// triangle-soup buffers (authored at the gesture-start pose) and should use
/// the same id. Equality is buffer identity: cloned frames that share the
/// `Rc` buffers compare equal, rebuilt meshes resend and the renderer
/// fingerprint-reuses the GPU upload.
#[derive(Clone)]
pub struct LiveProxy {
    pub id: String,
    pub mesh: SceneMeshEntry,
}

impl std::fmt::Debug for LiveProxy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LiveProxy")
            .field("id", &self.id)
            .field("position_floats", &self.mesh.positions.len())
            .field("normal_floats", &self.mesh.normals.len())
            .finish_non_exhaustive()
    }
}

impl PartialEq for LiveProxy {
    fn eq(&self, other: &Self) -> bool {
        fn same_buffer(a: &Option<std::rc::Rc<[f32]>>, b: &Option<std::rc::Rc<[f32]>>) -> bool {
            match (a, b) {
                (None, None) => true,
                (Some(a), Some(b)) => std::rc::Rc::ptr_eq(a, b),
                _ => false,
            }
        }
        self.id == other.id
            && self.mesh.id == other.mesh.id
            && self.mesh.name == other.mesh.name
            && self.mesh.color == other.mesh.color
            && self.mesh.explosion_group == other.mesh.explosion_group
            && std::rc::Rc::ptr_eq(&self.mesh.positions, &other.mesh.positions)
            && std::rc::Rc::ptr_eq(&self.mesh.normals, &other.mesh.normals)
            && same_buffer(&self.mesh.colors, &other.mesh.colors)
            && same_buffer(&self.mesh.lines, &other.mesh.lines)
    }
}

/// One live drag frame for the renderer's accepted scene: a rigid pose per
/// moved render-object id (`matrices` holds sixteen column-major floats per id)
/// and an optional transient board outline. Objects not named keep their
/// accepted placement. `highlights` is the frame's full tint set; `proxies`
/// is the gesture's full transient-mesh set (including it on every frame is
/// harmless: the renderer reuses unchanged uploads by fingerprint).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LivePreviewBuffers {
    pub ids: Vec<String>,
    pub matrices: Vec<f32>,
    pub board_outline: Option<TransientBoardOutline>,
    pub highlights: Vec<LiveHighlight>,
    pub proxies: Vec<LiveProxy>,
}

/// Parse a CSS colour token value (`#rgb`, `#rrggbb`, `#rrggbbaa`,
/// `rgb()`/`rgba()` comma form, or `oklch()`) into linear-agnostic sRGB
/// `[r, g, b, a]` components in `0.0..=1.0`. This is the host-side half of
/// theme-token resolution for live highlights: the web backend reads the
/// `--destructive` / `--warning` custom properties and converts them here,
/// so no highlight colour is ever hard-coded in Rust.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn parse_css_color(value: &str) -> Option<[f32; 4]> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    if let Some(inner) = value
        .strip_prefix("oklch(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return parse_oklch_color(inner);
    }
    if let Some(inner) = ["rgba(", "rgb("]
        .iter()
        .find_map(|prefix| value.strip_prefix(prefix))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return parse_rgb_color(inner);
    }
    None
}

#[cfg(any(target_arch = "wasm32", test))]
fn parse_hex_color(hex: &str) -> Option<[f32; 4]> {
    let channel = |digits: &str| {
        u8::from_str_radix(digits, 16)
            .ok()
            .map(|v| f32::from(v) / 255.0)
    };
    match hex.len() {
        3 => {
            let mut rgba = [0.0, 0.0, 0.0, 1.0];
            for (slot, digit) in rgba[..3].iter_mut().zip(hex.chars()) {
                *slot = channel(&digit.to_string().repeat(2))?;
            }
            Some(rgba)
        }
        6 | 8 => Some([
            channel(&hex[0..2])?,
            channel(&hex[2..4])?,
            channel(&hex[4..6])?,
            if hex.len() == 8 {
                channel(&hex[6..8])?
            } else {
                1.0
            },
        ]),
        _ => None,
    }
}

#[cfg(any(target_arch = "wasm32", test))]
fn parse_alpha(token: Option<&str>) -> Option<f32> {
    match token {
        None => Some(1.0),
        Some(token) => {
            let token = token.trim();
            if let Some(percent) = token.strip_suffix('%') {
                percent.parse::<f32>().ok().map(|v| v / 100.0)
            } else {
                token.parse::<f32>().ok()
            }
        }
    }
}

#[cfg(any(target_arch = "wasm32", test))]
fn parse_rgb_color(inner: &str) -> Option<[f32; 4]> {
    let mut parts = inner.split(',');
    let channel = |token: &str| -> Option<f32> {
        let token = token.trim();
        if let Some(percent) = token.strip_suffix('%') {
            percent.parse::<f32>().ok().map(|v| v / 100.0)
        } else {
            token.parse::<f32>().ok().map(|v| v / 255.0)
        }
    };
    let rgba = [
        channel(parts.next()?)?,
        channel(parts.next()?)?,
        channel(parts.next()?)?,
        parse_alpha(parts.next())?,
    ];
    if parts.next().is_some() || rgba.iter().any(|v| !v.is_finite()) {
        return None;
    }
    Some(rgba.map(|v| v.clamp(0.0, 1.0)))
}

#[cfg(any(target_arch = "wasm32", test))]
fn parse_oklch_color(inner: &str) -> Option<[f32; 4]> {
    let (coords, alpha) = match inner.split_once('/') {
        Some((coords, alpha)) => (coords, Some(alpha)),
        None => (inner, None),
    };
    let mut coords = coords.split_whitespace();
    // CSS allows lightness (and chroma) as percentages: `oklch(62% 0.2 25)`
    // is lightness 0.62; percentage chroma maps 100% to 0.4 per spec.
    let percent_or = |token: &str, percent_scale: f64| -> Option<f64> {
        if let Some(percent) = token.strip_suffix('%') {
            percent.parse::<f64>().ok().map(|v| v * percent_scale)
        } else {
            token.parse::<f64>().ok()
        }
    };
    let lightness: f64 = percent_or(coords.next()?, 0.01)?;
    let chroma: f64 = percent_or(coords.next()?, 0.004)?;
    let hue: f64 = coords.next()?.parse().ok()?;
    if coords.next().is_some() || ![lightness, chroma, hue].iter().all(|v| v.is_finite()) {
        return None;
    }
    let alpha = parse_alpha(alpha)?;
    let (r, g, b) = oklch_to_srgb(lightness, chroma, hue);
    Some([r, g, b, alpha.clamp(0.0, 1.0)])
}

/// OKLCH to gamma-encoded sRGB, mirroring `scripts/check-theme-contrast.py`
/// so the highlight tint matches the contrast gate's colour math.
#[cfg(any(target_arch = "wasm32", test))]
fn oklch_to_srgb(lightness: f64, chroma: f64, hue_deg: f64) -> (f32, f32, f32) {
    let hue = hue_deg.to_radians();
    let (a, b) = (chroma * hue.cos(), chroma * hue.sin());
    let l = (lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (lightness - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
    let gamma = |value: f64| {
        let value = value.clamp(0.0, 1.0);
        if value <= 0.003_130_8 {
            (12.92 * value) as f32
        } else {
            (1.055 * value.powf(1.0 / 2.4) - 0.055) as f32
        }
    };
    (
        gamma(4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s),
        gamma(-1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s),
        gamma(-0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_color(value: &str, expected: [f32; 4]) {
        let actual = parse_css_color(value).unwrap_or_else(|| panic!("unparsed: {value}"));
        for (a, e) in actual.iter().zip(expected) {
            assert!((a - e).abs() < 0.002, "{value}: {actual:?} != {expected:?}");
        }
    }

    #[test]
    fn unkeyed_park_disposes_against_three_keyed_canvases() {
        // Parts/draft scratch parking against a full pool of keyed scenes
        // (Layout 3D + Keycaps 3D + Case 3D) must dispose, never evict keyed.
        assert_eq!(
            park_placement(&[true, true, true], false),
            ParkPlacement::Dispose,
            "unkeyed park against 3 keyed canvases disposes immediately"
        );
        assert_eq!(
            park_placement(&[true, true], false),
            ParkPlacement::Park { evict: None },
            "unkeyed park with room parks without evicting"
        );
    }

    #[test]
    fn keyed_park_prefers_evicting_unkeyed_slot() {
        assert_eq!(
            park_placement(&[true, true, true], true),
            ParkPlacement::Park { evict: Some(0) },
            "full keyed pool FIFO-evicts the oldest slot"
        );
        assert_eq!(
            park_placement(&[true, false, true], true),
            ParkPlacement::Park { evict: Some(1) },
            "a keyed park evicts the unkeyed slot before any keyed one"
        );
        assert_eq!(
            park_placement(&[false, false, false], true),
            ParkPlacement::Park { evict: Some(2) },
            "the most recently parked unkeyed slot is evicted first"
        );
        assert_eq!(
            park_placement(&[true, true], true),
            ParkPlacement::Park { evict: None },
            "keyed park with room evicts nothing"
        );
    }

    fn case_scope(board_id: &str, instance_id: Option<&str>, scope_epoch: u64) -> Scope {
        Scope {
            session_epoch: boardstudio_model::scope::SessionEpoch(1),
            scope_epoch,
            document_id: "project".into(),
            board_id: board_id.into(),
            instance_id: instance_id.map(str::to_owned),
        }
    }

    #[test]
    fn parked_scene_hit_ignores_dead_and_unkeyed_canvases() {
        assert!(parked_scene_hit(Some("warm:1"), "warm:1", false, false));
        for (parked, key, disposed, lost) in [
            (None, "warm:1", false, false),
            (Some("warm:2"), "warm:1", false, false),
            (Some("warm:1"), "warm:1", true, false),
            (Some("warm:1"), "warm:1", false, true),
        ] {
            assert!(
                !parked_scene_hit(parked, key, disposed, lost),
                "parked={parked:?} key={key} disposed={disposed} lost={lost}"
            );
        }
    }

    #[test]
    fn parked_case_hit_matches_ready_retained_case_canvases_while_pcb_pending() {
        fn scene(scope: &Scope, pcb_ready: bool) -> CaseCanvasScene<'_> {
            CaseCanvasScene { scope, pcb_ready }
        }
        let hit = |key: Option<&str>,
                   parked_scope: Option<&Scope>,
                   parked_ready: bool,
                   scope: &Scope,
                   pcb_ready: bool,
                   disposed: bool,
                   lost: bool| {
            parked_case_hit(
                key,
                parked_scope,
                parked_ready,
                scene(scope, pcb_ready),
                disposed,
                lost,
            )
        };
        let parked = case_scope("board-1", None, 0);
        // Retained ready Case scene matches while the new PCB is still pending
        // (`!scene.pcb_ready`), mirroring `Canvas::defer_case_scene`.
        assert!(hit(
            Some("warm:1"),
            Some(&parked),
            true,
            &parked,
            false,
            false,
            false
        ));
        // A revisit epoch keeps the warm hit; location ignores `scope_epoch`.
        let revisit = case_scope("board-1", None, 7);
        assert!(hit(
            Some("warm:1"),
            Some(&parked),
            true,
            &revisit,
            false,
            false,
            false
        ));
        // A changed scene with `pcb_ready: true` (no exact `warm_scene_key` hit)
        // or a parked draft (`parked_pcb_ready: false`) must NOT take the
        // synchronous warm fast path because `start()` will run `submit_scene`.
        assert!(!hit(
            Some("warm:1"),
            Some(&parked),
            true,
            &parked,
            true,
            false,
            false
        ));
        assert!(!hit(
            Some("warm:1"),
            Some(&parked),
            false,
            &parked,
            false,
            false,
            false
        ));
        // Unkeyed scratch canvases, dead canvases and other locations miss.
        let other_board = case_scope("board-2", None, 0);
        let other_instance = case_scope("board-1", Some("n1"), 0);
        for (key, scope, disposed, lost) in [
            (None, &parked, false, false),
            (Some("warm:1"), &other_board, false, false),
            (Some("warm:1"), &other_instance, false, false),
            (Some("warm:1"), &parked, true, false),
            (Some("warm:1"), &parked, false, true),
        ] {
            assert!(
                !hit(key, Some(&parked), true, scope, false, disposed, lost),
                "key={key:?} board={} disposed={disposed} lost={lost}",
                scope.board_id,
            );
        }
        // A parked canvas with no Case scope never matches.
        assert!(!hit(
            Some("warm:1"),
            None,
            true,
            &parked,
            false,
            false,
            false
        ));
    }

    #[test]
    fn css_colors_parse_theme_token_forms() {
        assert_color("#a2191f", [162.0 / 255.0, 25.0 / 255.0, 31.0 / 255.0, 1.0]);
        assert_color("#FFF1D9", [1.0, 241.0 / 255.0, 217.0 / 255.0, 1.0]);
        assert_color("#f00", [1.0, 0.0, 0.0, 1.0]);
        assert_color(
            "  #ff838980 ",
            [1.0, 131.0 / 255.0, 137.0 / 255.0, 128.0 / 255.0],
        );
        assert_color(
            "rgb(162, 25, 31)",
            [162.0 / 255.0, 25.0 / 255.0, 31.0 / 255.0, 1.0],
        );
        assert_color(
            "rgba(162, 25, 31, 0.5)",
            [162.0 / 255.0, 25.0 / 255.0, 31.0 / 255.0, 0.5],
        );
        // Reference values from the OKLCH conversion in check-theme-contrast.py.
        assert_color("oklch(0.577 0.245 27.325)", [0.90646, 0.0, 0.04221, 1.0]);
        assert_color("oklch(0.65 0.16 55)", [0.84208, 0.43615, 0.01427, 1.0]);
        assert_color(
            "oklch(0.704 0.191 22.216 / 50%)",
            [1.0, 0.39115, 0.40386, 0.5],
        );
        assert_color("oklch(1 0 0)", [1.0, 1.0, 1.0, 1.0]);
        assert_color("oklch(0 0 0)", [0.0, 0.0, 0.0, 1.0]);
        // Percentage lightness/chroma forms equal their fraction forms.
        assert_color("oklch(65% 0.16 55)", [0.84208, 0.43615, 0.01427, 1.0]);
        assert_color(
            "oklch(62% 50% 25)",
            parse_css_color("oklch(0.62 0.2 25)").unwrap_or_else(|| panic!("fraction form parses")),
        );
    }

    #[test]
    fn css_colors_reject_malformed_tokens() {
        for value in [
            "",
            "transparent",
            "#12",
            "#gggggg",
            "oklch(0.5 0.1)",
            "oklch(nan 0 0)",
            "rgb(1, 2)",
            "rgb(1, 2, 3, 4, 5)",
            "var(--destructive)",
        ] {
            assert_eq!(parse_css_color(value), None, "{value}");
        }
    }

    #[test]
    fn live_proxy_equality_tracks_buffer_identity() {
        let proxy = |positions: &[f32]| LiveProxy {
            id: "live-proxy:mount:m1".into(),
            mesh: SceneMeshEntry {
                id: "live-proxy:mount:m1".into(),
                name: None,
                color: None,
                explosion_group: None,
                positions: positions.into(),
                normals: [0.0, 0.0, 1.0].as_slice().into(),
                colors: None,
                lines: None,
                edge_starts: None,
                edge_ends: None,
            },
        };
        let frame = proxy(&[0.0, 0.0, 0.0]);
        assert_eq!(frame, frame.clone(), "cloned frames share Rc buffers");
        assert_ne!(frame, proxy(&[0.0, 0.0, 0.0]), "rebuilt buffers resend");
        assert_ne!(frame, proxy(&[1.0, 0.0, 0.0]));
    }

    #[test]
    fn camera_pose_command_formats_valid_poses_and_rejects_invalid_ones() {
        let cmd = format_camera_pose_command(&[1.5, -2.0, 3.25, 0.78, 0.62, 180.0, 34.0])
            .unwrap_or_else(|err| panic!("expected valid pose: {err}"));
        assert_eq!(cmd, "pose:1.5,-2,3.25,0.78,0.62,180,34");
        assert!(format_camera_pose_command(&[f32::NAN, 0.0, 0.0, 0.0, 0.0, 100.0, 34.0]).is_err());
        assert!(
            format_camera_pose_command(&[0.0, 0.0, 0.0, 0.0, f32::INFINITY, 100.0, 34.0]).is_err()
        );
        assert!(format_camera_pose_command(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 34.0]).is_err());
        assert!(format_camera_pose_command(&[0.0, 0.0, 0.0, 0.0, 0.0, 100.0, 0.0]).is_err());
    }
}
