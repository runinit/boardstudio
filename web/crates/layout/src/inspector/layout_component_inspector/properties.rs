use super::*;

pub(super) fn layout_assignment(
    layout_binding: &ComponentLayoutBinding,
    layout_choice: Memo<Option<String>>,
    owner: LayoutComponentInspectorOwner,
    on_action: EventHandler<LayoutComponentInspectorAction>,
) -> Element {
    let choices = std::iter::once((String::new(), "Board / ungrouped".to_owned()))
        .chain(
            layout_binding
                .layouts
                .iter()
                .map(|layout| (layout.id.to_string(), layout.name.to_string())),
        )
        .collect::<Vec<_>>();
    rsx! {
        SelectField::<String> {
            id: format!("layout-choice-{}-Component-layout", dioxus::core::current_scope_id().0),
            label: "Layout",
            aria_label: "Component layout",
            value: layout_choice().unwrap_or_default(),
            options: choices,
            on_commit: move |choice: String| {
                on_action.call(LayoutComponentInspectorAction::AssignLayout {
                    owner: owner.clone(),
                    layout_id: (!choice.is_empty()).then_some(choice),
                })
            },
        }
    }
}

pub(super) fn position_fields(
    owner: &LayoutComponentInspectorOwner,
    placement: &ComponentPosition,
    position_unavailable: bool,
    mut error: Signal<Option<String>>,
    on_action: EventHandler<LayoutComponentInspectorAction>,
) -> Element {
    let position = placement.position;
    let field = |axis| {
        let (id_suffix, label, aria_label, accepted) = match axis {
            ComponentPositionAxis::X => (10, "Position X", "X mm", position.x),
            ComponentPositionAxis::Y => (9, "Position Y", "Y mm", position.y),
        };
        let id = format!(
            "layout-input-{}-{id_suffix}",
            dioxus::core::current_scope_id().0
        );
        let owner = owner.clone();
        rsx! {
            NumericField {
                id,
                label,
                unit: "mm",
                draft_owner: format!("{}-{}", owner.context_generation, owner.scope.scope_epoch),
                aria_label,
                value: accepted,
                precision: 2,
                step: Some(0.1),
                disabled_reason: position_unavailable.then(|| "Position is unavailable".to_owned()),
                on_commit: move |value| {
                    error.set(None);
                    on_action.call(LayoutComponentInspectorAction::SetPosition {
                        owner: owner.clone(),
                        axis,
                        value,
                    });
                },
            }
        }
    };
    rsx! {
        div { class: "od-field-row",
            {field(ComponentPositionAxis::X)}
            {field(ComponentPositionAxis::Y)}
        }
    }
}
