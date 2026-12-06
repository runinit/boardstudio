use super::super::*;
use super::batching::MeshBatch;
use super::scene_sync::visible_scene_objects;

impl Renderer {
    pub(in crate::wasm) fn update_shadows(&mut self) {
        // The light's depth material has no section clip, so it would include
        // geometry removed by the section plane.
        let shadows_visible = !self.live_preview_active
            && self.state.view != "section"
            && self.state.mode != "wireframe";
        self.ground.set_shadow_visible(shadows_visible);
        if self.live_preview_active {
            self.light.clear_shadow_map();
            self.directional_shadow_key = None;
            self.desired_directional_shadow_key = None;
            self.directional_shadow_dirty = false;
            return;
        }
        for batch in &mut self.batches {
            if batch.triangles_dirty {
                batch.sync_active_triangles();
            }
        }

        // Collect casters once into scratch storage; the fingerprints, ground
        // update and directional map below used to re-walk the scene each time.
        let casters = shadow_casters(
            &self.objects,
            &self.batches,
            self.transient_board.as_deref(),
        );
        let world_key = caster_fingerprint(casters.iter().copied());
        let contact_key = contact_shadow_fingerprint(casters.iter().copied());
        // The contact-shadow raster stays synchronous (its rebuild counter is
        // pinned by renderer tests); only the 1024px directional depth pass
        // defers to the next `render()` so `patchBodies` never blocks on it.
        self.ground.update(
            casters.iter().copied(),
            world_key,
            contact_key,
            shadows_visible,
        );

        let key = (shadows_visible && !casters.is_empty()).then(|| {
            let direction: [f32; 3] = self.light.direction.into();
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            (world_key, direction.map(f32::to_bits)).hash(&mut hash);
            hash.finish()
        });
        self.desired_directional_shadow_key = key;
        if key != self.directional_shadow_key {
            self.light.clear_shadow_map();
            self.directional_shadow_key = None;
            self.directional_shadow_dirty = key.is_some();
        }
    }

    /// Depth pass deferred out of `update_shadows`: at most one 1024px shadow
    /// render per visible frame, coalescing `resetView + setScene + fit +
    /// setState` storms that used to block `patchBodies` for ~537 ms.
    pub(in crate::wasm) fn flush_directional_shadow(&mut self) {
        if !self.directional_shadow_dirty {
            return;
        }
        self.directional_shadow_dirty = false;
        let desired = self.desired_directional_shadow_key;
        if desired == self.directional_shadow_key {
            return;
        }
        // Converge the GPU map to the desired key: `resetView` clears to no
        // map, scene/state packets regenerate exactly one 1024px depth pass.
        self.light.clear_shadow_map();
        self.directional_shadow_key = desired;
        if desired.is_some() {
            for batch in &mut self.batches {
                if batch.triangles_dirty {
                    batch.sync_active_triangles();
                }
            }
            let casters = shadow_casters(
                &self.objects,
                &self.batches,
                self.transient_board.as_deref(),
            );
            let _ = self
                .light
                .generate_shadow_map(1024, casters.iter().map(|o| &o.object.geometry));
        }
    }
}

/// Meshes that cast the directional/contact shadows: visible triangle meshes
/// excluding the selection stroke, batched print layers and keycap legends.
fn shadow_casters<'a>(
    objects: &'a [RenderObject],
    batches: &'a [MeshBatch],
    transient: Option<&'a [RenderObject]>,
) -> Vec<&'a RenderObject> {
    visible_scene_objects(objects, batches, transient)
        .filter(|o| o.id != "pcb-selection" && !is_print_layer(&o.groups) && o.has_triangles())
        .collect()
}

fn caster_fingerprint<'a>(casters: impl Iterator<Item = &'a RenderObject>) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for caster in casters {
        caster.fingerprint.geometry.hash(&mut hash);
        let transform: [[f32; 4]; 4] = caster.object.geometry.transformation().into();
        transform.map(|col| col.map(f32::to_bits)).hash(&mut hash);
    }
    hash.finish()
}

/// Fingerprint of caster geometry and unexploded poses, invariant to `explodeAmount`
/// Z shifts so contact-shadow rasterization does not rerun on slider ticks.
fn contact_shadow_fingerprint<'a>(casters: impl Iterator<Item = &'a RenderObject>) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for caster in casters {
        caster.fingerprint.geometry.hash(&mut hash);
        let pose: [[f32; 4]; 4] = caster.world_transform().into();
        pose.map(|col| col.map(f32::to_bits)).hash(&mut hash);
    }
    hash.finish()
}
