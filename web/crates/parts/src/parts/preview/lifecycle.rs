//! Preview lifecycle hooks: the generation-scoped 3D lease, mode resets, and stage layer publication.
use super::*;

/// The 3D sample lease slot, pinned to the current owner generation and
/// invalidated when the preview unmounts.
pub(super) fn use_preview_lease(
    generation: u64,
) -> Rc<crate::parts_preview::PartsPreviewLeaseSlot> {
    let lease_slot = use_hook(|| Rc::new(crate::parts_preview::PartsPreviewLeaseSlot::default()));
    lease_slot.select_generation(generation);
    use_drop({
        let lease_slot = lease_slot.clone();
        move || lease_slot.invalidate()
    });
    lease_slot
}

/// Resets the view to 2D on a fresh activation, retires superseded lease
/// generations, and retires the lease whenever the preview leaves 3D.
pub(super) fn use_preview_mode_resets(
    definition_id: &String,
    activation: u64,
    generation: u64,
    view_mode: PreviewViewMode,
    lease_slot: &Rc<crate::parts_preview::PartsPreviewLeaseSlot>,
) {
    let previous_activation = use_hook(|| Rc::new(RefCell::new(None::<(String, u64, u64)>)));
    use_effect(use_reactive((definition_id, &activation, &generation), {
        let previous_activation = previous_activation.clone();
        let lease_slot = lease_slot.clone();
        move |(definition_id, activation_generation, generation)| {
            let activation = (definition_id.clone(), activation_generation, generation);
            let mut previous = previous_activation.borrow_mut();
            if let Some((previous_definition, previous_activation, previous_generation)) =
                previous.replace(activation)
            {
                if should_reset_preview_mode(
                    Some((previous_definition.as_str(), previous_activation)),
                    (definition_id.as_str(), activation_generation),
                ) {
                    view_mode.set.call(PartsViewMode::Footprint2D);
                }
                if previous_generation != generation {
                    lease_slot.invalidate_generation(previous_generation);
                }
            }
        }
    }));
    // Retire the 3D lease whenever the preview leaves 3D, however the switch
    // was initiated (dock-owned or local toggle). `invalidate` is idempotent.
    let was_3d = use_hook(|| Rc::new(Cell::new(view_mode.show_3d())));
    use_effect(use_reactive(&view_mode.show_3d(), {
        let lease_slot = lease_slot.clone();
        let was_3d = was_3d.clone();
        move |now_3d| {
            if was_3d.replace(now_3d) && !now_3d {
                lease_slot.invalidate();
            }
        }
    }));
}

/// Publishes the visible 2D layers to the workspace stage dock, clearing them on unmount.
pub(super) fn use_published_stage_layers(
    stage_layers: Option<PartsStageViewLayers>,
    published_layers: StageLayersSnapshot,
) {
    use_effect(use_reactive((&published_layers,), move |(published,)| {
        let Some(mut target) = stage_layers.map(|layers| layers.layers) else {
            return;
        };
        if *target.peek() != published {
            target.set(published);
        }
    }));
    use_drop(move || {
        let Some(mut target) = stage_layers.map(|layers| layers.layers) else {
            return;
        };
        if target
            .try_peek()
            .is_ok_and(|cur| !cur.layers.is_empty() || !cur.definition_id.is_empty())
        {
            let _ = target
                .try_write()
                .map(|mut cur| *cur = StageLayersSnapshot::default());
        }
    });
}
