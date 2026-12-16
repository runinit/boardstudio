//! Sticky placement footer for the selected catalog entry or key assembly preset.
use super::*;

fn footer_title(base: &str, placed_count: usize) -> String {
    if placed_count > 0 {
        format!("{base} · placed ×{placed_count}")
    } else {
        base.to_owned()
    }
}

fn entry_footer_subtitle(entry: &CatalogEntry) -> String {
    let source = details_logic::source_name(entry.source, &entry.definition);
    let pads = entry.definition.pads.len();
    let envelope = details_logic::envelope_size(&entry.definition);
    match (pads, envelope) {
        (p, Some((w, h))) if p > 0 => format!("{p} pads · {w:.1} × {h:.1} mm"),
        (p, None) if p > 0 => format!("{p} pads · {source}"),
        (0, Some((w, h))) => format!("{w:.1} × {h:.1} mm · {source}"),
        _ => source.to_owned(),
    }
}

/// Whether a Layout return target still names something in `document`.
pub(super) fn return_target_exists(
    document: &ProjectDoc,
    context: &crate::objects::TreeContext,
) -> bool {
    use crate::objects::TreeContext;
    match context {
        TreeContext::Matrix { matrix_id }
        | TreeContext::Row { matrix_id, .. }
        | TreeContext::Column { matrix_id, .. }
        | TreeContext::Key { matrix_id, .. } => document
            .matrices
            .iter()
            .any(|matrix| matrix.id == *matrix_id),
        TreeContext::Component {
            matrix_id: Some(matrix_id),
            ..
        } => document
            .matrices
            .iter()
            .any(|matrix| matrix.id == *matrix_id),
        _ => false,
    }
}

/// "Board · half · source matrix" summary of where the catalog places parts.
pub(super) fn destination_label(document: &ProjectDoc, handoff: &PartsPlacementHandoff) -> String {
    let board = document
        .boards
        .iter()
        .find(|board| board.id == handoff.board_id())
        .map_or(handoff.board_id(), |board| board.name.as_str());
    let half = handoff.instance_id().map(|instance_id| {
        document
            .hardware
            .as_ref()
            .and_then(|hardware| {
                hardware
                    .instances
                    .iter()
                    .find(|instance| instance.id == instance_id)
            })
            .map_or(instance_id, |instance| instance.name.as_str())
    });
    let matrix = handoff.source_matrix_id.as_deref().map(|matrix_id| {
        document
            .matrices
            .iter()
            .find(|matrix| matrix.id == matrix_id)
            .and_then(|matrix| matrix.name.as_deref())
            .unwrap_or(matrix_id)
    });
    std::iter::once(board)
        .chain(half)
        .chain(matrix)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Placed parts per definition id plus the total, limited to the scoped board when one is open.
pub(super) fn placement_counts(
    document: &ProjectDoc,
    scope: &Option<Scope>,
) -> (std::collections::HashMap<String, usize>, usize) {
    let board_part_ids: Option<std::collections::HashSet<&str>> = scope.as_ref().and_then(|s| {
        document
            .boards
            .iter()
            .find(|board| board.id == s.board_id)
            .map(|board| board.part_ids.iter().map(String::as_str).collect())
    });
    let mut by_def = std::collections::HashMap::<String, usize>::new();
    let mut total = 0usize;
    for part in &document.parts {
        if board_part_ids
            .as_ref()
            .is_none_or(|ids| ids.contains(part.id.as_str()))
        {
            *by_def.entry(part.definition_id.clone()).or_default() += 1;
            total += 1;
        }
    }
    (by_def, total)
}

/// Everything the sticky footer reads or fires, borrowed from one catalog render.
pub(super) struct CatalogFooter<'a> {
    pub(super) snapshot: &'a AcceptedSnapshot,
    pub(super) scope: &'a Option<Scope>,
    pub(super) layout_target: Signal<Option<String>>,
    pub(super) handoff: Option<&'a PartsPlacementHandoff>,
    pub(super) on_override_destination: Callback<Option<String>>,
    pub(super) quick_options_pending: Signal<bool>,
    pub(super) on_return_to_layout: Callback<()>,
    pub(super) profile_editor: crate::parts_mechanical_profile::ProfileEditorTarget,
    pub(super) selection: CatalogSelection,
    pub(super) placed_by_def: &'a std::collections::HashMap<String, usize>,
    pub(super) placed_total: usize,
    pub(super) apply_to_key: bool,
    pub(super) controller_placement_enabled: bool,
    pub(super) placement_busy: bool,
    pub(super) placement_error: Option<&'a str>,
    pub(super) on_place_controller: EventHandler<String>,
    pub(super) on_place_component: EventHandler<crate::part_placement::ComponentPlacementAction>,
    pub(super) on_place_assembly: EventHandler<crate::objects::MatrixPlacementSource>,
    pub(super) on_open_customize: EventHandler<()>,
}

impl CatalogFooter<'_> {
    pub(super) fn render(
        self,
        active_assembly: Option<assembly_editor::MatrixPresetId>,
        selected_entry: Option<&CatalogEntry>,
    ) -> Element {
        let placed_total = self.placed_total;
        let has_return = self.handoff.is_some_and(|handoff| {
            handoff.return_target().is_some_and(|target| {
                return_target_exists(&self.snapshot.document, &target.context)
            })
        });
        let placed_hint = (placed_total > 0 || has_return).then(|| {
            let on_return = self.on_return_to_layout;
            let plural = if placed_total == 1 { "" } else { "s" };
            rsx! {
                p { class: "od-catalog-footer-hint",
                    if placed_total > 0 {
                        "{placed_total} placement{plural} on the board. "
                    }
                    button {
                        r#type: "button",
                        class: "od-footer-link",
                        onclick: move |_| on_return.call(()),
                        if has_return { "Back to Layout" } else { "View in Layout" }
                    }
                }
            }
        });
        let error = self.placement_error.map(|message| {
            rsx! { Alert { variant: AlertVariant::Destructive, "{message}" } }
        });
        if let Some(preset_id) = active_assembly {
            self.assembly(preset_id, error, placed_hint)
        } else if let Some(entry) = selected_entry {
            self.entry(entry, error, placed_hint)
        } else {
            rsx! {}
        }
    }

    fn assembly(
        &self,
        preset_id: assembly_editor::MatrixPresetId,
        error: Option<Element>,
        placed_hint: Option<Element>,
    ) -> Element {
        let selection = self.selection;
        let mut assembly_selection = selection.assembly_selection;
        let mut assembly_orientation = selection.assembly_orientation;
        let mut generation = selection.generation;
        let placement_busy = self.placement_busy;
        let on_place_assembly = self.on_place_assembly;
        let on_open_customize = self.on_open_customize;
        let info = assembly_editor::preset_info(preset_id);
        let placed_count = self
            .placed_by_def
            .get(info.definition_id)
            .copied()
            .unwrap_or(0);
        let title = footer_title(info.name, placed_count);
        let destination = self.handoff.map(|handoff| {
            let on_override = self.on_override_destination;
            rsx! {
                boardstudio_web_ui_shared::inspector_primitives::KeyValueRow {
                    label: "Destination".to_owned(),
                    value: destination_label(&self.snapshot.document, handoff),
                    wrap: true,
                }
                {placement_layout_select(
                    self.snapshot,
                    self.scope,
                    handoff.layout_target().map(str::to_owned),
                    move |value| on_override.call(value),
                )}
            }
        });
        let target_layout = self
            .handoff
            .and_then(|handoff| handoff.layout_target().map(str::to_owned));
        let mut layout_target = self.layout_target;
        let mut sync_destination = move || {
            if *layout_target.peek() != target_layout {
                layout_target.set(target_layout.clone());
            }
        };
        let asm_options = rsx! {
            ChoiceRow::<bool> {
                aria_label: format!("Mounting mode for {}", info.name),
                value: info.hotswap,
                choice_style: ChoiceStyle::Mode,
                options: vec![
                    (false, "Solder".to_owned()),
                    (true, "Hotswap".to_owned()),
                ],
                on_select: move |hotswap| {
                    let next = info.with_hotswap(hotswap);
                    assembly_selection.set(Some(next));
                    selection.bump_preview();
                },
            }
            // North rotates the whole assembly (switch, diode and LED) by 180°.
            ChoiceRow::<assembly_editor::SwitchOrientation> {
                aria_label: "Assembly orientation".to_owned(),
                value: assembly_orientation(),
                choice_style: ChoiceStyle::Mode,
                options: vec![
                    (assembly_editor::SwitchOrientation::South, "South".to_owned()),
                    (assembly_editor::SwitchOrientation::North, "North".to_owned()),
                ],
                on_select: move |next| {
                    assembly_orientation.set(next);
                    generation.with_mut(|v| *v = v.wrapping_add(1));
                },
            }
            {destination}
            {error}
        };
        rsx! {
            StickyActionFooter {
                title,
                badge: "Assembly",
                badge_tone: StatusBadgeTone::Neutral,
                subtitle: format!("{} · {}", info.composition_label(), info.cutout_label()),
                options: Some(asm_options),
                Button {
                    variant: ButtonVariant::Default,
                    class: TOUCH_CLS,
                    disabled: placement_busy,
                    onclick: move |_| {
                        sync_destination();
                        on_place_assembly.call(crate::objects::MatrixPlacementSource::Preset(preset_id));
                    },
                    "+ Place key assembly"
                }
                button {
                    r#type: "button",
                    class: "od-footer-link",
                    onclick: move |_| on_open_customize.call(()),
                    "Customize…"
                }
                if let Some(hint) = placed_hint {
                    {hint}
                }
            }
        }
    }

    fn entry(
        &self,
        entry: &CatalogEntry,
        error: Option<Element>,
        placed_hint: Option<Element>,
    ) -> Element {
        let placement_busy = self.placement_busy;
        let apply_to_key = self.apply_to_key;
        let on_place_controller = self.on_place_controller;
        let on_place_component = self.on_place_component;
        let on_open_customize = self.on_open_customize;
        let def = &entry.definition;
        let placed_count = self.placed_by_def.get(&def.id).copied().unwrap_or(0);
        let title = footer_title(preferred_label(def), placed_count);
        let badge = details_logic::category_label(def);
        let subtitle = entry_footer_subtitle(entry);
        let is_controller = matches!(def.kind, PartKind::Controller);
        let definition_id = def.id.clone();
        let clearance_id = def.id.clone();
        let clearance_scope = self.scope.clone();
        let profile_editor = self.profile_editor;
        let kind = def.kind;
        let can_apply_to_key = matrix_input_available(def);
        let place_controller = self.controller_placement_enabled && is_controller;
        let apply_unavailable = apply_to_key && !can_apply_to_key && !place_controller;
        // Replacing a selected key has no destination of its own.
        let destination = self
            .handoff
            .filter(|_| !apply_to_key || place_controller)
            .map(|handoff| {
                let on_override = self.on_override_destination;
                rsx! {
                    boardstudio_web_ui_shared::inspector_primitives::KeyValueRow {
                        label: "Destination".to_owned(),
                        value: destination_label(&self.snapshot.document, handoff),
                        wrap: true,
                    }
                    {placement_layout_select(
                        self.snapshot,
                        self.scope,
                        handoff.layout_target().map(str::to_owned),
                        move |value| on_override.call(value),
                    )}
                }
            });
        let target_layout = self
            .handoff
            .and_then(|handoff| handoff.layout_target().map(str::to_owned));
        let local_layout = target_layout.is_some();
        let mut layout_target = self.layout_target;
        // Placement reads the bridge target: align it with the handoff first.
        let mut sync_destination = move || {
            if *layout_target.peek() != target_layout {
                layout_target.set(target_layout.clone());
            }
        };
        let mut sync_controller = sync_destination.clone();
        let offer_mirror_only = !apply_to_key
            && !place_controller
            && self.scope.as_ref().is_some_and(|scope| {
                has_unique_mirror_board_pair(&self.snapshot.document, &scope.board_id)
            });
        let component_id = definition_id.clone();
        let mut place = move |mirror_only| {
            if !apply_to_key {
                sync_destination();
            }
            on_place_component.call(
                crate::part_placement::ComponentPlacementAction::PartsInspector {
                    definition_id: component_id.clone(),
                    kind,
                    mirror_only,
                },
            );
        };
        let mut place_mirror = place.clone();

        let quick_options_pending = self.quick_options_pending;
        let quick_options = quick_options::offers_quick_options(def).then(|| {
            rsx! {
                quick_options::GeneratorQuickOptions {
                    key: "{def.id}",
                    snapshot: self.snapshot.clone(),
                    scope: self.scope.clone(),
                    selected: self.selection.selected,
                    definition: def.clone(),
                    pending: quick_options_pending,
                }
            }
        });
        let footer_options = (error.is_some()
            || destination.is_some()
            || quick_options.is_some()
            || apply_unavailable)
            .then(|| {
            rsx! {
                {quick_options}
                {destination}
                if apply_unavailable {
                    Callout { "This footprint needs an independent press contact pair to replace a matrix key. Clear the key selection to place it as a standalone component." }
                }
                {error}
            }
        });
        rsx! {
            StickyActionFooter {
                title,
                badge,
                badge_tone: StatusBadgeTone::Neutral,
                subtitle,
                options: footer_options,
                if place_controller {
                    Button {
                        variant: ButtonVariant::Default,
                        class: TOUCH_CLS,
                        disabled: placement_busy || quick_options_pending(),
                        onclick: move |_| {
                            sync_controller();
                            on_place_controller.call(definition_id.clone());
                        },
                        if placement_busy { "Preparing controller…" } else { "+ Place controller" }
                    }
                } else {
                    Button {
                        variant: ButtonVariant::Default,
                        class: TOUCH_CLS,
                        disabled: placement_busy || quick_options_pending() || apply_unavailable,
                        onclick: move |_| place(offer_mirror_only && local_layout),
                        if apply_to_key { "Apply to selected key" }
                        else if offer_mirror_only && local_layout { "Only this half" }
                        else { "+ Place on board" }
                    }
                    if offer_mirror_only && !local_layout {
                        Button {
                            variant: ButtonVariant::Secondary,
                            class: TOUCH_CLS,
                            disabled: placement_busy || quick_options_pending(),
                            onclick: move |_| place_mirror(true),
                            "Only this half"
                        }
                    }
                }
                button {
                    r#type: "button",
                    class: "od-footer-link",
                    onclick: move |_| on_open_customize.call(()),
                    "Customize…"
                }
                button {
                    r#type: "button",
                    class: "od-footer-link",
                    onclick: {
                        let selection = self.selection;
                        move |_| {
                            selection.select(None, clearance_scope.clone(), clearance_id.clone());
                            profile_editor.open(clearance_scope.clone(), clearance_id.clone(), true);
                        }
                    },
                    "Clearance…"
                }
                if let Some(hint) = placed_hint {
                    {hint}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::TreeContext;

    #[test]
    fn destination_names_board_and_source_matrix_with_id_fallbacks() {
        let mut document = ProjectDoc::empty("doc", "Fixture");
        document.boards.push(
            serde_json::from_value(serde_json::json!({
                "id": "board", "name": "Main board", "outlineIds": [], "partIds": [],
                "netIds": [], "thickness": 1.6
            }))
            .expect("board fixture"),
        );
        let scope = Scope {
            session_epoch: boardstudio_application::SessionEpoch(1),
            scope_epoch: 1,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: Some("left".into()),
        };
        let mut handoff = PartsPlacementHandoff::for_scope(scope);
        handoff.source_matrix_id = Some("m1".into());
        assert_eq!(
            destination_label(&document, &handoff),
            "Main board · left · m1"
        );
        let missing = TreeContext::Matrix {
            matrix_id: "m1".into(),
        };
        assert!(!return_target_exists(&document, &missing));
        assert!(!return_target_exists(
            &document,
            &TreeContext::Board {
                board_id: "board".into()
            }
        ));
    }
}
