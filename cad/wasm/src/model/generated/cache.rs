use super::*;
use boardstudio_cad::ExactModel;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

pub(super) struct CachedBody {
    geometry: PreparedCaseIR,
    scope: String,
    key_bytes: usize,
    pub(super) model: Option<Rc<ExactModel>>,
    pub(super) mesh: Option<Rc<MeshData>>,
    complexity: (usize, usize),
}

const CACHE_ENTRIES: usize = 64;
const CACHE_BYTES: usize = 64 * 1024 * 1024;
const CACHE_SOLIDS: usize = 256;
const CACHE_TOPOLOGY: usize = 65_536;
const CACHE_ENTRY_TOPOLOGY: usize = 32_768;
thread_local! {
    static CACHE: RefCell<VecDeque<Rc<CachedBody>>> = const { RefCell::new(VecDeque::new()) };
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

fn remember(entry: Rc<CachedBody>) {
    if entry.complexity.1 > CACHE_ENTRY_TOPOLOGY || exceeds_budget(entry.cost()) {
        return;
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(index) = cache
            .iter()
            .position(|old| old.scope == entry.scope && old.geometry == entry.geometry)
        {
            if entry.model.is_none() && cache[index].model.is_some() {
                return;
            }
            cache.remove(index);
        }
        let total = |cache: &VecDeque<Rc<CachedBody>>| {
            cache.iter().fold([0usize; 3], |acc, old| {
                let cost = old.cost();
                std::array::from_fn(|i| acc[i].saturating_add(cost[i]))
            })
        };
        cache.push_back(entry);
        while cache.len() > CACHE_ENTRIES || exceeds_budget(total(&cache)) {
            cache.pop_front();
        }
    });
}

pub(super) fn body(
    ir: &PreparedCaseIR,
    scope: &str,
    want_mesh: bool,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<Rc<CachedBody>, String> {
    load(ir, Some(scope), want_mesh, false, progress)
}

pub(super) fn preview_mesh_only(
    ir: &PreparedCaseIR,
    scope: &str,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<Rc<CachedBody>, String> {
    load(ir, Some(scope), true, true, progress)
}

pub(super) fn analysis_body(ir: &PreparedCaseIR) -> Result<Rc<CachedBody>, String> {
    // Analysis can consume identical exact geometry warmed under any preview scope.
    load(ir, None, false, false, &mut |_| Ok(()))
}

pub(super) fn stl_model(ir: &PreparedCaseIR) -> Result<Rc<ExactModel>, String> {
    let geometry = checked_geometry(ir)?;
    // A cold manufacturing export should not displace warm previews.
    let Some(cached) = lookup(&geometry, None) else {
        return boardstudio_cad::build_case(ir).map(Rc::new);
    };
    let entry = match &cached.model {
        Some(model) => return Ok(Rc::clone(model)),
        None => load_exact(ir, &cached.scope, geometry, None, false, &mut |_| Ok(()))?,
    };
    entry
        .model
        .clone()
        .ok_or_else(|| "STL export requires an exact model".into())
}

fn checked_geometry(ir: &PreparedCaseIR) -> Result<PreparedCaseIR, String> {
    if ir.revision > MAX_REVISION {
        return Err("Invalid CAD revision".into());
    }
    Ok(geometry_key(ir))
}

fn lookup(geometry: &PreparedCaseIR, scope: Option<&str>) -> Option<Rc<CachedBody>> {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let index = match scope {
            Some(scope) => cache
                .iter()
                .rposition(|entry| &entry.geometry == geometry && entry.scope == scope),
            None => cache
                .iter()
                .rposition(|entry| &entry.geometry == geometry && entry.model.is_some())
                .or_else(|| cache.iter().rposition(|entry| &entry.geometry == geometry)),
        }?;
        let entry = cache.remove(index)?;
        cache.push_back(Rc::clone(&entry));
        Some(entry)
    })
}

fn load(
    ir: &PreparedCaseIR,
    scope: Option<&str>,
    want_mesh: bool,
    allow_fast_preview: bool,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<Rc<CachedBody>, String> {
    let geometry = checked_geometry(ir)?;
    let cached = lookup(&geometry, scope);
    if let Some(entry) = cached.as_ref().filter(|entry| {
        (allow_fast_preview || entry.model.is_some()) && (!want_mesh || entry.mesh.is_some())
    }) {
        return Ok(Rc::clone(entry));
    }
    let scope = scope
        .or_else(|| cached.as_ref().map(|entry| entry.scope.as_str()))
        .unwrap_or_default();
    if allow_fast_preview
        && cached.is_none()
        && let Some(mesh) = boardstudio_cad::preview_layered_mesh(ir)?
    {
        progress("tessellating")?;
        return Ok(store(geometry, scope, None, Some(mesh)));
    }
    load_exact(ir, scope, geometry, cached.as_deref(), want_mesh, progress)
}

fn load_exact(
    ir: &PreparedCaseIR,
    scope: &str,
    geometry: PreparedCaseIR,
    cached: Option<&CachedBody>,
    want_mesh: bool,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<Rc<CachedBody>, String> {
    let model = if let Some(model) = cached.and_then(|entry| entry.model.as_ref()) {
        Rc::clone(model)
    } else {
        progress("building")?;
        Rc::new(boardstudio_cad::build_case(ir)?)
    };
    let mesh = if want_mesh {
        progress("tessellating")?;
        Some(
            boardstudio_cad::mesh_profile(&model)
                .map_err(|error| format!("Case body '{}': {error}", ir.body.id))?,
        )
    } else {
        None
    };
    // Rebuild display tessellation from the exact model even if a fast mesh was cached.
    Ok(store(geometry, scope, Some(model), mesh))
}

fn store(
    geometry: PreparedCaseIR,
    scope: &str,
    model: Option<Rc<ExactModel>>,
    mesh: Option<boardstudio_cad::MeshBuffers>,
) -> Rc<CachedBody> {
    // Charge the full scope and a conservative serialized estimate for the typed key.
    let key_bytes = scope.len().saturating_add(format!("{geometry:?}").len());
    let complexity = model
        .as_ref()
        .map_or((0, 0), |model| model.cache_complexity());
    let mesh = mesh.map(|mesh| {
        Rc::new(MeshData {
            positions: mesh.positions,
            normals: mesh.normals,
        })
    });
    let entry = Rc::new(CachedBody {
        geometry,
        scope: scope.to_owned(),
        key_bytes,
        model,
        mesh,
        complexity,
    });
    remember(Rc::clone(&entry));
    entry
}
