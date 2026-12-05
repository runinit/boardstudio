use super::*;
use boardstudio_cad::ExactModel;
use boardstudio_contracts::{CaseBody, PreparedCaseIR};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

#[cfg(target_arch = "wasm32")]
pub(super) fn now_ms() -> f64 {
    let global = js_sys::global();
    if let Ok(perf) = js_sys::Reflect::get(&global, &JsValue::from_str("performance"))
        && let Ok(now_fn) = js_sys::Reflect::get(&perf, &JsValue::from_str("now"))
        && let Ok(func) = now_fn.dyn_into::<js_sys::Function>()
        && let Ok(val) = func.call0(&perf)
        && let Some(ms) = val.as_f64()
        && ms.is_finite()
    {
        return ms;
    }
    js_sys::Date::now()
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn now_ms() -> f64 {
    0.0
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BodyTiming {
    pub(super) body_id: String,
    pub(super) pre_ms: f64,
    pub(super) fast_ms: f64,
    pub(super) build_ms: f64,
    pub(super) tessellate_ms: f64,
    pub(super) export_ms: f64,
    pub(super) tessellate_retries: u32,
    pub(super) cache_hit: bool,
    pub(super) fast_preview: bool,
}

pub(super) struct CachedBody {
    geometry: PreparedCaseIR,
    scope: String,
    key_bytes: usize,
    pub(super) model: Option<Rc<ExactModel>>,
    pub(super) mesh: Option<Rc<MeshData>>,
    complexity: (usize, usize),
}

fn same_body(a: &CaseBody, b: &CaseBody) -> bool {
    // Exhaustive destructure of both sides: a new `CaseBody` field fails to
    // compile until it is compared here or explicitly bound to `_` as
    // caller-visible identity (id/name/board_id/material_id).
    let CaseBody {
        role: a_role,
        explosion_group: a_explosion_group,
        pose: a_pose,
        ops: a_ops,
        allow_multi_shell: a_allow_multi_shell,
        feature_semantics: a_feature_semantics,
        features: a_features,
        openings: a_openings,
        id: _,
        name: _,
        board_id: _,
        kind: a_kind,
        thickness: a_thickness,
        clearance: a_clearance,
        material_id: _,
        z: a_z,
        wall_height: a_wall_height,
        wall_thickness: a_wall_thickness,
        cavity_corner_radius: a_cavity_corner_radius,
        mounts: a_mounts,
        pcb_source: a_pcb_source,
        gasket: a_gasket,
    } = a;
    let CaseBody {
        role: b_role,
        explosion_group: b_explosion_group,
        pose: b_pose,
        ops: b_ops,
        allow_multi_shell: b_allow_multi_shell,
        feature_semantics: b_feature_semantics,
        features: b_features,
        openings: b_openings,
        id: _,
        name: _,
        board_id: _,
        kind: b_kind,
        thickness: b_thickness,
        clearance: b_clearance,
        material_id: _,
        z: b_z,
        wall_height: b_wall_height,
        wall_thickness: b_wall_thickness,
        cavity_corner_radius: b_cavity_corner_radius,
        mounts: b_mounts,
        pcb_source: b_pcb_source,
        gasket: b_gasket,
    } = b;
    a_role == b_role
        && a_explosion_group == b_explosion_group
        && a_pose == b_pose
        && a_ops == b_ops
        && a_allow_multi_shell == b_allow_multi_shell
        && a_feature_semantics == b_feature_semantics
        && a_features == b_features
        && a_openings == b_openings
        && a_kind == b_kind
        && a_thickness == b_thickness
        && a_clearance == b_clearance
        && a_z == b_z
        && a_wall_height == b_wall_height
        && a_wall_thickness == b_wall_thickness
        && a_cavity_corner_radius == b_cavity_corner_radius
        && a_mounts == b_mounts
        && a_pcb_source == b_pcb_source
        && a_gasket == b_gasket
}

/// Zero-clone structural equality: the same geometry the stripped
/// `geometry_key` clone compares, without cloning the caller input.
pub(super) fn same_geometry(a: &PreparedCaseIR, b: &PreparedCaseIR) -> bool {
    // Exhaustive: a new `PreparedCaseIR` field must be compared or skipped here.
    let PreparedCaseIR {
        revision: _,
        body: _,
        regions: _,
    } = a;
    same_body(&a.body, &b.body) && a.regions == b.regions
}

fn vec_bytes<T>(vec: &Vec<T>) -> usize {
    vec.capacity().saturating_mul(size_of::<T>())
}

/// Rough top-level capacity estimate for the 64 MiB LRU budget (meshes dominate).
pub(super) fn estimated_ir_bytes(ir: &PreparedCaseIR) -> usize {
    let body = &ir.body;
    size_of::<PreparedCaseIR>()
        .saturating_add(body.id.capacity())
        .saturating_add(body.name.capacity())
        .saturating_add(body.board_id.capacity())
        .saturating_add(body.material_id.as_ref().map_or(0, String::capacity))
        .saturating_add(vec_bytes(&body.ops))
        .saturating_add(body.feature_semantics.len().saturating_mul(64))
        .saturating_add(body.features.as_ref().map_or(0, vec_bytes))
        .saturating_add(body.openings.as_ref().map_or(0, vec_bytes))
        .saturating_add(body.mounts.as_ref().map_or(0, vec_bytes))
        .saturating_add(vec_bytes(&ir.regions))
}

struct CacheState {
    entries: VecDeque<Rc<CachedBody>>,
    totals: [usize; 3],
}

fn add_cost(total: &mut [usize; 3], cost: [usize; 3]) {
    for (slot, add) in total.iter_mut().zip(cost) {
        *slot = slot.saturating_add(add);
    }
}

fn sub_cost(total: &mut [usize; 3], cost: [usize; 3]) {
    for (slot, sub) in total.iter_mut().zip(cost) {
        *slot = slot.saturating_sub(sub);
    }
}

impl CachedBody {
    pub(super) fn exact_model(&self) -> Result<&ExactModel, String> {
        self.model
            .as_deref()
            .ok_or_else(|| "CAD cache entry has no exact model".into())
    }

    fn cost(&self) -> [usize; 3] {
        let mesh_bytes = self.mesh.as_ref().map_or(0, |mesh| {
            mesh.positions
                .capacity()
                .saturating_add(mesh.normals.capacity())
                .saturating_add(mesh.edge_starts.as_ref().map_or(0, Vec::capacity))
                .saturating_add(mesh.edge_ends.as_ref().map_or(0, Vec::capacity))
                .saturating_mul(4)
        });
        [
            self.complexity.0,
            self.complexity.1,
            self.key_bytes.saturating_add(mesh_bytes),
        ]
    }
}

fn exceeds_budget([solids, topology, bytes]: [usize; 3]) -> bool {
    solids > CACHE_SOLIDS || topology > CACHE_TOPOLOGY || bytes > CACHE_BYTES
}

const CACHE_ENTRIES: usize = 64;
const CACHE_BYTES: usize = 64 * 1024 * 1024;
const CACHE_SOLIDS: usize = 256;
const CACHE_TOPOLOGY: usize = 65_536;
const CACHE_ENTRY_TOPOLOGY: usize = 32_768;
thread_local! {
    static CACHE: RefCell<CacheState> = const {
        RefCell::new(CacheState {
            entries: VecDeque::new(),
            totals: [0; 3],
        })
    };
    static EXPORT_CACHE: RefCell<CacheState> = const {
        RefCell::new(CacheState {
            entries: VecDeque::new(),
            totals: [0; 3],
        })
    };
}

fn geometry_key(ir: &PreparedCaseIR) -> PreparedCaseIR {
    let mut geometry = ir.clone();
    geometry.revision = 0;
    geometry.body.id = String::new();
    geometry.body.name = String::new();
    geometry.body.board_id = String::new();
    geometry.body.material_id = None;
    // Structural equality treats signed zero identically in every geometry field.
    geometry
}

impl CacheState {
    fn remember(&mut self, entry: Rc<CachedBody>) {
        if entry.complexity.1 > CACHE_ENTRY_TOPOLOGY || exceeds_budget(entry.cost()) {
            return;
        }
        if let Some(index) = self
            .entries
            .iter()
            .position(|old| old.scope == entry.scope && old.geometry == entry.geometry)
        {
            if entry.model.is_none() && self.entries[index].model.is_some() {
                return;
            }
            if let Some(old) = self.entries.remove(index) {
                sub_cost(&mut self.totals, old.cost());
            }
        }
        add_cost(&mut self.totals, entry.cost());
        self.entries.push_back(entry);
        while self.entries.len() > CACHE_ENTRIES || exceeds_budget(self.totals) {
            if let Some(old) = self.entries.pop_front() {
                sub_cost(&mut self.totals, old.cost());
            } else {
                break;
            }
        }
    }

    fn lookup(&mut self, ir: &PreparedCaseIR, scope: Option<&str>) -> Option<Rc<CachedBody>> {
        let index = match scope {
            // The <=64-entry cache scans directly with a cheap scalar prefilter
            // before the zero-clone structural comparison.
            Some(scope) => self
                .entries
                .iter()
                .rposition(|entry| entry.scope == scope && matches_candidate(entry, ir)),
            None => self
                .entries
                .iter()
                .rposition(|entry| entry.model.is_some() && matches_candidate(entry, ir))
                .or_else(|| {
                    self.entries
                        .iter()
                        .rposition(|entry| matches_candidate(entry, ir))
                }),
        }?;
        let entry = self.entries.remove(index)?;
        self.entries.push_back(Rc::clone(&entry));
        Some(entry)
    }
}

fn remember(entry: Rc<CachedBody>) {
    CACHE.with(|cache| cache.borrow_mut().remember(entry));
}

#[cfg(test)]
pub(super) fn body(
    ir: &PreparedCaseIR,
    scope: &str,
    want_mesh: bool,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<Rc<CachedBody>, String> {
    body_timed(ir, scope, want_mesh, progress).map(|(entry, _)| entry)
}

pub(super) fn body_timed(
    ir: &PreparedCaseIR,
    scope: &str,
    want_mesh: bool,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<(Rc<CachedBody>, BodyTiming), String> {
    load_timed(ir, Some(scope), want_mesh, false, progress)
}

#[cfg(test)]
pub(super) fn preview_mesh_only(
    ir: &PreparedCaseIR,
    scope: &str,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<Rc<CachedBody>, String> {
    preview_mesh_only_timed(ir, scope, progress).map(|(entry, _)| entry)
}

pub(super) fn preview_mesh_only_timed(
    ir: &PreparedCaseIR,
    scope: &str,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<(Rc<CachedBody>, BodyTiming), String> {
    load_timed(ir, Some(scope), true, true, progress)
}

pub(super) fn analysis_body(ir: &PreparedCaseIR) -> Result<Rc<CachedBody>, String> {
    // Analysis can consume identical exact geometry warmed under any preview scope.
    load_timed(ir, None, false, false, &mut |_| Ok(())).map(|(entry, _)| entry)
}

#[cfg(test)]
pub(super) fn manufacturing_model(ir: &PreparedCaseIR) -> Result<Rc<ExactModel>, String> {
    manufacturing_model_timed(ir).map(|(model, _)| model)
}

pub(super) fn manufacturing_model_timed(
    ir: &PreparedCaseIR,
) -> Result<(Rc<ExactModel>, BodyTiming), String> {
    let mut timing = BodyTiming {
        body_id: ir.body.id.clone(),
        ..BodyTiming::default()
    };
    let pre_start = now_ms();
    check_revision(ir)?;
    // A cold manufacturing export should not displace warm previews.
    let cached = lookup(ir, None);
    if let Some(cached) = &cached
        && let Some(model) = &cached.model
    {
        timing.pre_ms = (now_ms() - pre_start).max(0.0);
        timing.cache_hit = true;
        return Ok((Rc::clone(model), timing));
    }
    if let Some(model) = lookup_export(ir) {
        timing.pre_ms = (now_ms() - pre_start).max(0.0);
        timing.cache_hit = true;
        return Ok((model, timing));
    }
    timing.pre_ms = (now_ms() - pre_start).max(0.0);
    let Some(cached) = cached else {
        let build_start = now_ms();
        let model = boardstudio_cad::build_case(ir).map(Rc::new)?;
        timing.build_ms = (now_ms() - build_start).max(0.0);
        store_export(geometry_key(ir), Rc::clone(&model));
        return Ok((model, timing));
    };
    let geometry = geometry_key(ir);
    let (entry, exact_timing) =
        load_exact_timed(ir, &cached.scope, geometry, None, false, &mut |_| Ok(()))?;
    timing.build_ms = exact_timing.build_ms;
    timing.tessellate_ms = exact_timing.tessellate_ms;
    timing.tessellate_retries = exact_timing.tessellate_retries;
    let model = entry
        .model
        .clone()
        .ok_or_else(|| "Manufacturing export requires an exact model".to_string())?;
    Ok((model, timing))
}

fn check_revision(ir: &PreparedCaseIR) -> Result<(), String> {
    if ir.revision > MAX_REVISION {
        return Err("Invalid CAD revision".into());
    }
    Ok(())
}

fn matches_candidate(entry: &CachedBody, ir: &PreparedCaseIR) -> bool {
    entry.geometry.body.kind == ir.body.kind
        && entry.geometry.body.ops.len() == ir.body.ops.len()
        && entry.geometry.regions.len() == ir.regions.len()
        && same_geometry(&entry.geometry, ir)
}

fn lookup(ir: &PreparedCaseIR, scope: Option<&str>) -> Option<Rc<CachedBody>> {
    CACHE.with(|cache| cache.borrow_mut().lookup(ir, scope))
}

fn lookup_export(ir: &PreparedCaseIR) -> Option<Rc<ExactModel>> {
    EXPORT_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .lookup(ir, None)
            .and_then(|entry| entry.model.clone())
    })
}

fn load_timed(
    ir: &PreparedCaseIR,
    scope: Option<&str>,
    want_mesh: bool,
    allow_fast_preview: bool,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<(Rc<CachedBody>, BodyTiming), String> {
    let mut timing = BodyTiming {
        body_id: ir.body.id.clone(),
        ..BodyTiming::default()
    };
    let pre_start = now_ms();
    check_revision(ir)?;
    let cached = lookup(ir, scope);
    timing.pre_ms = (now_ms() - pre_start).max(0.0);
    if let Some(entry) = cached.as_ref().filter(|entry| {
        (allow_fast_preview || entry.model.is_some()) && (!want_mesh || entry.mesh.is_some())
    }) {
        timing.cache_hit = true;
        timing.fast_preview = entry.model.is_none();
        return Ok((Rc::clone(entry), timing));
    }
    let scope = scope
        .or_else(|| cached.as_ref().map(|entry| entry.scope.as_str()))
        .unwrap_or_default();
    if allow_fast_preview && cached.is_none() {
        let fast_start = now_ms();
        let fast_mesh = boardstudio_cad::preview_layered_mesh(ir)?;
        timing.fast_ms = (now_ms() - fast_start).max(0.0);
        if let Some(mesh) = fast_mesh {
            timing.fast_preview = true;
            progress("tessellating")?;
            return Ok((store(geometry_key(ir), scope, None, Some(mesh)), timing));
        }
    }
    // Only cache misses clone the caller input into a stripped geometry key.
    let (entry, exact_timing) = load_exact_timed(
        ir,
        scope,
        geometry_key(ir),
        cached.as_deref(),
        want_mesh,
        progress,
    )?;
    timing.build_ms = exact_timing.build_ms;
    timing.tessellate_ms = exact_timing.tessellate_ms;
    timing.tessellate_retries = exact_timing.tessellate_retries;
    Ok((entry, timing))
}

fn load_exact_timed(
    ir: &PreparedCaseIR,
    scope: &str,
    geometry: PreparedCaseIR,
    cached: Option<&CachedBody>,
    want_mesh: bool,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<(Rc<CachedBody>, BodyTiming), String> {
    let mut timing = BodyTiming {
        body_id: ir.body.id.clone(),
        ..BodyTiming::default()
    };
    let model = if let Some(model) = cached.and_then(|entry| entry.model.as_ref()) {
        Rc::clone(model)
    } else {
        progress("building")?;
        let build_start = now_ms();
        let model = Rc::new(boardstudio_cad::build_case(ir)?);
        timing.build_ms = (now_ms() - build_start).max(0.0);
        model
    };
    let mesh = if want_mesh {
        progress("tessellating")?;
        let tess_start = now_ms();
        let (mesh, retries) = boardstudio_cad::mesh_profile_with_retries(&model)
            .map_err(|error| format!("Case body '{}': {error}", ir.body.id))?;
        timing.tessellate_ms = (now_ms() - tess_start).max(0.0);
        timing.tessellate_retries = retries;
        Some(mesh)
    } else {
        None
    };
    // Rebuild display tessellation from the exact model even if a fast mesh was cached.
    Ok((store(geometry, scope, Some(model), mesh), timing))
}

fn make_entry(
    geometry: PreparedCaseIR,
    scope: &str,
    model: Option<Rc<ExactModel>>,
    mesh: Option<boardstudio_cad::MeshBuffers>,
) -> Rc<CachedBody> {
    // Charge the full scope and a rough capacity estimate for the typed key.
    let key_bytes = scope.len().saturating_add(estimated_ir_bytes(&geometry));
    let complexity = model
        .as_ref()
        .map_or((0, 0), |model| model.cache_complexity());
    let mesh = mesh.map(|mesh| {
        // Extract once per cached mesh so neither the worker reply path nor
        // the renderer ever runs triangle grouping for this body again.
        let (edge_starts, edge_ends) = super::super::feature_edges::extract_split(&mesh.positions);
        Rc::new(MeshData {
            positions: mesh.positions,
            normals: mesh.normals,
            edge_starts: Some(edge_starts),
            edge_ends: Some(edge_ends),
        })
    });
    Rc::new(CachedBody {
        geometry,
        scope: scope.to_owned(),
        key_bytes,
        model,
        mesh,
        complexity,
    })
}

fn store(
    geometry: PreparedCaseIR,
    scope: &str,
    model: Option<Rc<ExactModel>>,
    mesh: Option<boardstudio_cad::MeshBuffers>,
) -> Rc<CachedBody> {
    let entry = make_entry(geometry, scope, model, mesh);
    remember(Rc::clone(&entry));
    entry
}

fn store_export(geometry: PreparedCaseIR, model: Rc<ExactModel>) {
    let entry = make_entry(geometry, "", Some(model), None);
    EXPORT_CACHE.with(|cache| cache.borrow_mut().remember(entry));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ir() -> PreparedCaseIR {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../../test/fixtures/holed-plate.json"))
                .unwrap();
        let body = &fixture["bodies"][0];
        let contours = body["contours"].as_array().unwrap();
        let outer = contours.iter().find(|c| c["hole"] == false).unwrap()["points"].clone();
        let holes: Vec<_> = contours
            .iter()
            .filter(|c| c["hole"] == true)
            .map(|c| c["points"].clone())
            .collect();
        serde_json::from_value(serde_json::json!({
            "revision": body["revision"],
            "body": body["body"],
            "regions": [{
                "outer": outer, "holes": holes,
                "cavities": [], "gaskets": [], "mounts": [],
            }],
        }))
        .unwrap()
    }

    #[test]
    fn cached_body_computes_edges_once_and_charges_them() {
        let ir = test_ir();
        let entry = body(&ir, "feature-edges-test", true, &mut |_| Ok(())).unwrap();
        let mesh = entry.mesh.as_ref().unwrap();
        let starts = mesh.edge_starts.as_ref().unwrap();
        let ends = mesh.edge_ends.as_ref().unwrap();
        assert_eq!(starts.len(), ends.len());
        assert!(!starts.is_empty() && starts.len().is_multiple_of(3));
        assert!(starts.iter().chain(ends.iter()).all(|v| v.is_finite()));
        // Every emitted endpoint quantizes to a triangle vertex of the mesh.
        let vertices: std::collections::BTreeSet<[i32; 3]> = mesh
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| {
                [
                    (p[0] as f64 * 10000.0).round() as i32,
                    (p[1] as f64 * 10000.0).round() as i32,
                    (p[2] as f64 * 10000.0).round() as i32,
                ]
            })
            .collect();
        for point in starts
            .as_chunks::<3>()
            .0
            .iter()
            .chain(ends.as_chunks::<3>().0)
        {
            let key = [
                (point[0] as f64 * 10000.0).round() as i32,
                (point[1] as f64 * 10000.0).round() as i32,
                (point[2] as f64 * 10000.0).round() as i32,
            ];
            assert!(vertices.contains(&key), "edge endpoint {point:?}");
        }
        // The LRU cost charges the edge buffers alongside positions/normals.
        let mesh_bytes = mesh
            .positions
            .capacity()
            .saturating_add(mesh.normals.capacity())
            .saturating_add(starts.capacity())
            .saturating_add(ends.capacity())
            .saturating_mul(4);
        assert_eq!(entry.cost()[2], entry.key_bytes.saturating_add(mesh_bytes));
        // A cache hit returns the same mesh allocation: no recompute.
        let again = body(&ir, "feature-edges-test", true, &mut |_| Ok(())).unwrap();
        assert!(Rc::ptr_eq(
            entry.mesh.as_ref().unwrap(),
            again.mesh.as_ref().unwrap()
        ));
    }
}
