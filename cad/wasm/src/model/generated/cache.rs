use super::*;
use boardstudio_cad::ExactModel;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

pub(super) struct CachedBody {
    geometry: PreparedCaseIR,
    scope: String,
    key_bytes: usize,
    pub(super) model: Rc<ExactModel>,
    pub(super) mesh: Option<Rc<MeshData>>,
    complexity: (usize, usize),
}

const CACHE_ENTRIES: usize = 64;
const CACHE_BYTES: usize = 64 * 1024 * 1024;
const CACHE_SOLIDS: usize = 256;
const CACHE_TOPOLOGY: usize = 8192;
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
    if exceeds_budget(entry.cost()) {
        return;
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(index) = cache
            .iter()
            .position(|old| old.scope == entry.scope && old.geometry == entry.geometry)
        {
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
    load(ir, Some(scope), want_mesh, progress)
}

pub(super) fn analysis_body(ir: &PreparedCaseIR) -> Result<Rc<CachedBody>, String> {
    // Analysis can consume identical exact geometry warmed under any preview scope.
    load(ir, None, false, &mut |_| Ok(()))
}

fn load(
    ir: &PreparedCaseIR,
    scope: Option<&str>,
    want_mesh: bool,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<Rc<CachedBody>, String> {
    if ir.revision > MAX_REVISION {
        return Err("Invalid CAD revision".into());
    }
    let geometry = geometry_key(ir);
    let cached = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let index = cache.iter().rposition(|entry| {
            entry.geometry == geometry && scope.is_none_or(|scope| scope == entry.scope)
        })?;
        let entry = cache.remove(index)?;
        cache.push_back(Rc::clone(&entry));
        Some(entry)
    });
    if let Some(entry) = cached
        .as_ref()
        .filter(|entry| !want_mesh || entry.mesh.is_some())
    {
        return Ok(Rc::clone(entry));
    }
    let (model, complexity) = if let Some(entry) = cached {
        (Rc::clone(&entry.model), entry.complexity)
    } else {
        progress("building")?;
        let model = Rc::new(boardstudio_cad::build_case(ir)?);
        let complexity = model.cache_complexity();
        (model, complexity)
    };
    let mesh = if want_mesh {
        progress("tessellating")?;
        let mesh = boardstudio_cad::mesh_profile(&model)
            .map_err(|error| format!("Case body '{}': {error}", ir.body.id))?;
        Some(Rc::new(MeshData {
            positions: mesh.positions,
            normals: mesh.normals,
        }))
    } else {
        None
    };
    let scope = scope.unwrap_or_default();
    // Charge the full scope and a conservative serialized estimate for the typed key.
    let key_bytes = scope.len().saturating_add(format!("{geometry:?}").len());
    let entry = Rc::new(CachedBody {
        geometry,
        scope: scope.to_owned(),
        key_bytes,
        model,
        mesh,
        complexity,
    });
    remember(Rc::clone(&entry));
    Ok(entry)
}
