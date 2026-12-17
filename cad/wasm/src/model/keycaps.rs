//! Mesh-only keycap display construction. Presets arrive from the Rust core.
pub(super) use super::common::MeshData;
use super::common::{CaseResultData, case_result_to_js, deserialize, js_error};
use wasm_bindgen::prelude::*;

mod adapter;
mod mesh_template;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod print_bench_tests;
#[cfg(test)]
mod print_legend_tests;
mod printing;
mod request;
#[cfg(test)]
mod test_support;

#[cfg(all(test, not(target_arch = "wasm32")))]
use adapter::geometry_key as keycap_geometry_key_native;

use request::Request;
use std::collections::VecDeque;

/// Bounded LRU cache keyed by string with an entry-count and byte/triangle cost cap.
pub(super) struct BoundedCache<V> {
    entries: VecDeque<(String, V, usize)>,
    total_cost: usize,
    max_entries: usize,
    max_cost: usize,
}

impl<V> BoundedCache<V> {
    pub(super) const fn new(max_entries: usize, max_cost: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            total_cost: 0,
            max_entries,
            max_cost,
        }
    }

    fn index(&self, key: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|(cached_key, _, _)| cached_key == key)
    }

    pub(super) fn take(&mut self, key: &str) -> Option<V> {
        let index = self.index(key)?;
        let (_, value, cost) = self.entries.remove(index)?;
        self.total_cost = self.total_cost.saturating_sub(cost);
        Some(value)
    }

    pub(super) fn get_cloned(&mut self, key: &str) -> Option<V>
    where
        V: Clone,
    {
        let index = self.index(key)?;
        let entry = self.entries.remove(index)?;
        let value = entry.1.clone();
        self.entries.push_back(entry);
        Some(value)
    }

    pub(super) fn insert(&mut self, key: String, value: V, cost: usize) {
        if cost > self.max_cost || self.max_entries == 0 {
            return;
        }
        self.take(&key);
        self.total_cost = self.total_cost.saturating_add(cost);
        self.entries.push_back((key, value, cost));
        while self.entries.len() > self.max_entries || self.total_cost > self.max_cost {
            if let Some((_, _, evicted_cost)) = self.entries.pop_front() {
                self.total_cost = self.total_cost.saturating_sub(evicted_cost);
            } else {
                break;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.total_cost = 0;
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(super) fn contains(&self, key: &str) -> bool {
        self.index(key).is_some()
    }

    #[cfg(test)]
    pub(super) fn total_cost(&self) -> usize {
        self.total_cost
    }
}

pub(super) fn mesh_bytes(mesh: &MeshData) -> usize {
    (mesh.positions.len() + mesh.normals.len()) * 4
}

include!("keycaps/validation.rs");

#[wasm_bindgen]
pub fn build_keycaps(input: JsValue) -> Result<JsValue, JsValue> {
    // serde-wasm-bindgen ignores `#[serde(deny_unknown_fields)]` on JS objects.
    if input.is_null() || !input.is_object() || js_sys::Array::is_array(&input) {
        return Err(js_error("Invalid CAD input: expected an object"));
    }
    if js_sys::Reflect::has(&input, &"export".into()).unwrap_or(false) {
        return Err(js_error("Invalid CAD input: unknown field `export`"));
    }
    let object: &js_sys::Object = input.unchecked_ref();
    let proto = js_sys::Object::get_prototype_of(object);
    let plain_proto = js_sys::Object::get_prototype_of(&js_sys::Object::new());
    if !proto.is_null() && proto != plain_proto {
        return Err(js_error("Invalid CAD input: expected a plain object"));
    }
    // Include non-enumerable own properties so hidden flags cannot slip past.
    if let Some(unknown) = js_sys::Object::get_own_property_names(object)
        .iter()
        .filter_map(|key| key.as_string())
        .find(|key| !matches!(key.as_str(), "revision" | "specs" | "printable"))
    {
        return Err(js_error(format!(
            "Invalid CAD input: unknown field `{unknown}`"
        )));
    }
    let request: Request = deserialize(input)?;
    case_result_to_js(build(request).map_err(js_error)?)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
struct NativeKeycapBody {
    id: String,
    name: String,
    positions: Vec<f32>,
    normals: Vec<f32>,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn build_keycaps_native(
    specs: Vec<boardstudio_contracts::KeycapSpec>,
    printable: bool,
) -> Result<Vec<NativeKeycapBody>, String> {
    let result = build(Request::new(1, specs, printable))?;
    Ok(result
        .bodies
        .unwrap_or_default()
        .into_iter()
        .map(|body| {
            let mesh = std::rc::Rc::unwrap_or_clone(body.mesh);
            NativeKeycapBody {
                id: body.id,
                name: body.name,
                positions: mesh.positions,
                normals: mesh.normals,
            }
        })
        .collect())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn clear_keycap_caches_native() {
    adapter::clear_caches();
}

fn build(request: Request) -> Result<CaseResultData, String> {
    let bodies = if request.printable {
        adapter::build_printable(&request.specs)?
    } else {
        adapter::build(&request.specs)?
    };
    Ok(CaseResultData {
        revision: request.revision,
        step: Vec::new(),
        bodies: Some(bodies),
    })
}

#[cfg(test)]
mod print_tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn bounded_cache_skips_oversize_entry_without_evicting_existing() {
        let mut cache = BoundedCache::new(4, 100);
        cache.insert("small-1".into(), 1u32, 40);
        cache.insert("small-2".into(), 2u32, 40);
        assert_eq!(cache.len(), 2);

        cache.insert("oversize".into(), 99u32, 101);
        assert!(!cache.contains("oversize"));
        assert!(cache.contains("small-1"));
        assert!(cache.contains("small-2"));
        assert_eq!(cache.len(), 2);

        cache.insert("exact-cap".into(), 3u32, 100);
        assert!(cache.contains("exact-cap"));
        assert_eq!(cache.len(), 1);
    }

    fn print_input(mount: &str) -> serde_json::Value {
        serde_json::json!({
            "revision": 9, "printable": true,
            "specs": [{"id":"print-cap", "reference":"SW1", "profile":"g20",
                "mount":mount, "row":3, "size":{"x":18.2,"y":18.2},
                "topSize":{"x":13.2,"y":13.2}, "height":6.5, "tilt":0,
                "dishDepth":0, "spherical":false, "wallThickness":1.2,
                "pose":{"at":{"x":0,"y":0},"rotation":0}, "side":"front",
                "z":0, "travel":4, "legend":"", "color":"#eee", "legendColor":"#222"}]
        })
    }

    #[test]
    fn printable_tilted_legend_retains_closed_material() {
        let mut input = print_input("alps");
        input["specs"][0]["height"] = 14.into();
        input["specs"][0]["tilt"] = 8.into();
        input["specs"][0]["legend"] = "O".into();
        let result = build(serde_json::from_value(input).unwrap())
            .expect("tilted legend must form a closed print operand");
        assert_eq!(
            result.bodies.unwrap().len(),
            1,
            "printable keycap emits one blank cap body"
        );
    }

    #[test]
    fn printable_keycaps_are_single_closed_bodies_with_independent_socket_volumes() {
        for (mount, expected_volume) in [
            ("mx", 824.019207008451),
            ("alps", 817.503207008451),
            ("choc-v1", 833.697207008451),
            ("choc-v2", 836.018207008451),
        ] {
            let input = print_input(mount);
            let result = build(serde_json::from_value(input).unwrap()).expect("printable flat cap");
            assert_eq!(result.revision, 9);
            assert!(result.step.is_empty(), "printing never creates keycap STEP");
            let bodies = result.bodies.unwrap();
            assert_eq!(bodies.len(), 1);
            assert_eq!(bodies[0].id, "keycap:print-cap");
            let mesh = &bodies[0].mesh;
            let mut edges = BTreeMap::new();
            let mut volume = 0.0_f64;
            for triangle in mesh.positions.as_chunks::<9>().0 {
                let points =
                    [0, 1, 2].map(|i| [triangle[3 * i], triangle[3 * i + 1], triangle[3 * i + 2]]);
                for i in 0..3 {
                    let key = |p: [f32; 3]| p.map(|v| if v == 0.0 { 0 } else { v.to_bits() });
                    *edges
                        .entry((key(points[i]), key(points[(i + 1) % 3])))
                        .or_insert(0usize) += 1;
                }
                let [a, b, c] = points.map(|p| p.map(f64::from));
                volume += (a[0] * (b[1] * c[2] - b[2] * c[1])
                    + a[1] * (b[2] * c[0] - b[0] * c[2])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]))
                    / 6.0;
            }
            for (&(a, b), &count) in &edges {
                assert_eq!(count, 1, "{mount}: duplicate directed edge");
                assert_eq!(
                    edges.get(&(b, a)),
                    Some(&1),
                    "{mount}: open or inconsistent edge"
                );
            }
            // Frozen analytic rounded-loft volume plus stem material minus roof overlap.
            assert!(
                (volume - expected_volume).abs() < 0.05,
                "{mount}: volume {volume}, expected {expected_volume}"
            );
        }
    }
}
