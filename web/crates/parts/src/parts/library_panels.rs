use super::*;
use boardstudio_model::model::PartKind;
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::inspector_fields::{TOUCH_CLS, TextField};
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, SectionHeading, StatusBadgeTone, StickyActionFooter,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CatalogCategory {
    All,
    Assemblies,
    Switches,
    Controllers,
    Hardware,
}

fn entry_category(kind: &PartKind) -> CatalogCategory {
    match kind {
        PartKind::Switch => CatalogCategory::Switches,
        PartKind::Controller => CatalogCategory::Controllers,
        PartKind::Connector
        | PartKind::Encoder
        | PartKind::Passive
        | PartKind::Utility
        | PartKind::Custom => CatalogCategory::Hardware,
    }
}

fn entry_spec_meta(entry: &CatalogEntry) -> String {
    let pads = entry.definition.pads.len();
    let envelope = details_logic::envelope_size(&entry.definition);
    match (&entry.definition.kind, pads, envelope) {
        (PartKind::Switch | PartKind::Controller, p, Some((w, _))) if p > 0 => {
            format!("{p}-pin · {w:.1} mm")
        }
        (PartKind::Controller, p, None) if p > 0 => format!("{p} pins"),
        (_, p, Some((w, _))) if p > 0 => format!("{p}-pad · {w:.1} mm"),
        (_, p, None) if p > 0 => format!("{p} pads"),
        (_, 0, Some((w, h))) => format!("{w:.1} × {h:.1} mm"),
        _ => details_logic::category_label(&entry.definition).to_owned(),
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

fn category_glyph(kind: CatalogCategory) -> Element {
    match kind {
        CatalogCategory::Assemblies => rsx! {
            svg { view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.7", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
                polygon { points: "12 2 2 7 12 12 22 7 12 2" }
                polyline { points: "2 17 12 22 22 17" }
                polyline { points: "2 12 12 17 22 12" }
            }
        },
        CatalogCategory::Switches => rsx! {
            svg { view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.7", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
                rect { x: "3", y: "5", width: "18", height: "14", rx: "2" }
                path { d: "M7 9h10M7 13h4M15 13h2" }
            }
        },
        CatalogCategory::Controllers => rsx! {
            svg { view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.7", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
                rect { x: "7", y: "7", width: "10", height: "10", rx: "1.5" }
                path { d: "M9 3v4M15 3v4M9 17v4M15 17v4M3 9h4M3 15h4M17 9h4M17 15h4" }
            }
        },
        CatalogCategory::Hardware | CatalogCategory::All => rsx! {
            svg { view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.7", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
                circle { cx: "12", cy: "12", r: "8" }
                circle { cx: "12", cy: "12", r: "2.5" }
            }
        },
    }
}

/// Dedicated `Parts > Catalog` tab: search, 5-category filter, flat groups, and sticky placement footer.
#[component]
pub fn PartsLibraryPanel(
    snapshot: AcceptedSnapshot,
    scope: Option<Scope>,
    workspace: Signal<Workspace>,
    mut query: PartsQuery,
    mut selected: PartsSelection,
    mut view_generation: Signal<u64>,
    selected_context: Signal<Option<crate::objects::ScopedTreeContext>>,
    on_place_controller: EventHandler<String>,
    on_place_component: EventHandler<crate::part_placement::ComponentPlacementAction>,
    controller_placement_enabled: bool,
    placement_busy: bool,
    placement_error: Option<String>,
    layout_target: Signal<Option<String>>,
    on_place_assembly: EventHandler<crate::objects::MatrixPlacementSource>,
    on_open_customize: EventHandler<()>,
) -> Element {
    let mut category = use_signal(|| CatalogCategory::All);
    let mut generation = use_context::<PartsSelectionGeneration>().0;
    let mut preview_activation = use_context::<PartsPreviewActivation>().0;
    let mut assembly_selection = use_context::<PartsAssemblySelection>().0;
    let catalogue = use_catalogue(&snapshot, &scope);

    let active_category = category();
    let search = query().trim().to_lowercase();
    let active_assembly = assembly_selection();
    let apply_to_key = selected_context().as_ref().is_some_and(|ctx| {
        scope.as_ref() == Some(&ctx.scope)
            && matches!(ctx.context, crate::objects::TreeContext::Key { .. })
    });

    let (content, footer) = if let Some(entries) = catalogue.entries {
        let listed_entries = catalogue_choices(&entries);
        let selected_id = selected_definition_id(&listed_entries, &search, selected(), &scope);
        let selected_entry = selected_id.as_deref().and_then(|id| {
            listed_entries
                .iter()
                .copied()
                .find(|entry| entry.definition.id == id)
                .cloned()
        });

        let show_assemblies = matches!(
            active_category,
            CatalogCategory::All | CatalogCategory::Assemblies
        );
        let visible_assemblies = if show_assemblies {
            matching_assembly_presets(&search)
        } else {
            Vec::new()
        };

        let matching_entries: Vec<&CatalogEntry> = listed_entries
            .iter()
            .copied()
            .filter(|entry| {
                let kind_cat = entry_category(&entry.definition.kind);
                let cat_ok = active_category == CatalogCategory::All || active_category == kind_cat;
                cat_ok && details_logic::matches_catalog_search(entry, &search)
            })
            .collect();

        let switch_entries: Vec<&CatalogEntry> = matching_entries
            .iter()
            .copied()
            .filter(|e| entry_category(&e.definition.kind) == CatalogCategory::Switches)
            .collect();
        let controller_entries: Vec<&CatalogEntry> = matching_entries
            .iter()
            .copied()
            .filter(|e| entry_category(&e.definition.kind) == CatalogCategory::Controllers)
            .collect();
        let hardware_entries: Vec<&CatalogEntry> = matching_entries
            .iter()
            .copied()
            .filter(|e| entry_category(&e.definition.kind) == CatalogCategory::Hardware)
            .collect();

        let no_matches = visible_assemblies.is_empty()
            && switch_entries.is_empty()
            && controller_entries.is_empty()
            && hardware_entries.is_empty();

        let list = rsx! {
            div { class: "od-catalog-list",
                if !visible_assemblies.is_empty() {
                    div { class: "od-catalog-group", role: "group", aria_label: "Key assemblies",
                        SectionHeading { title: "Key assemblies".to_owned() }
                        for preset in visible_assemblies {
                            {
                                let is_selected = active_assembly == Some(preset.id);
                                let preset_id = preset.id;
                                let definition_id = preset.definition_id.to_owned();
                                let scope = scope.clone();
                                rsx! {
                                    button {
                                        key: "asm-{preset.name}",
                                        r#type: "button",
                                        class: if is_selected { "objects-tree-item is-selected w-full" } else { "objects-tree-item w-full" },
                                        aria_pressed: is_selected,
                                        onclick: move |_| {
                                            assembly_selection.set(Some(preset_id));
                                            selected.set(Some((scope.clone(), definition_id.clone())));
                                            view_generation.set(view_generation() + 1);
                                            generation.with_mut(|value| *value = value.wrapping_add(1));
                                            preview_activation.with_mut(|value| *value = value.wrapping_add(1));
                                        },
                                        span { class: "objects-tree-glyph", {category_glyph(CatalogCategory::Assemblies)} }
                                        span { class: "objects-tree-label", "{preset.name}" }
                                        span { class: "objects-tree-meta", "{preset.spec_label()}" }
                                    }
                                }
                            }
                        }
                    }
                }

                if !switch_entries.is_empty() {
                    div { class: "od-catalog-group", role: "group", aria_label: "Switches",
                        SectionHeading { title: "Switches".to_owned() }
                        for entry in switch_entries {
                            {
                                let is_selected = active_assembly.is_none()
                                    && selected_id.as_deref() == Some(entry.definition.id.as_str());
                                let id = entry.definition.id.clone();
                                let scope = scope.clone();
                                let spec = entry_spec_meta(entry);
                                rsx! {
                                    button {
                                        key: "{entry.definition.id}",
                                        r#type: "button",
                                        class: if is_selected { "objects-tree-item is-selected w-full" } else { "objects-tree-item w-full" },
                                        aria_pressed: is_selected,
                                        onclick: move |_| {
                                            assembly_selection.set(None);
                                            selected.set(Some((scope.clone(), id.clone())));
                                            view_generation.set(view_generation() + 1);
                                            generation.with_mut(|value| *value = value.wrapping_add(1));
                                            preview_activation.with_mut(|value| *value = value.wrapping_add(1));
                                        },
                                        span { class: "objects-tree-glyph", {category_glyph(CatalogCategory::Switches)} }
                                        span { class: "objects-tree-label", "{preferred_label(&entry.definition)}" }
                                        span { class: "objects-tree-meta", "{spec}" }
                                    }
                                }
                            }
                        }
                    }
                }

                if !controller_entries.is_empty() {
                    div { class: "od-catalog-group", role: "group", aria_label: "Controllers",
                        SectionHeading { title: "Controllers".to_owned() }
                        for entry in controller_entries {
                            {
                                let is_selected = active_assembly.is_none()
                                    && selected_id.as_deref() == Some(entry.definition.id.as_str());
                                let id = entry.definition.id.clone();
                                let scope = scope.clone();
                                let spec = entry_spec_meta(entry);
                                rsx! {
                                    button {
                                        key: "{entry.definition.id}",
                                        r#type: "button",
                                        class: if is_selected { "objects-tree-item is-selected w-full" } else { "objects-tree-item w-full" },
                                        aria_pressed: is_selected,
                                        onclick: move |_| {
                                            assembly_selection.set(None);
                                            selected.set(Some((scope.clone(), id.clone())));
                                            view_generation.set(view_generation() + 1);
                                            generation.with_mut(|value| *value = value.wrapping_add(1));
                                            preview_activation.with_mut(|value| *value = value.wrapping_add(1));
                                        },
                                        span { class: "objects-tree-glyph", {category_glyph(CatalogCategory::Controllers)} }
                                        span { class: "objects-tree-label", "{preferred_label(&entry.definition)}" }
                                        span { class: "objects-tree-meta", "{spec}" }
                                    }
                                }
                            }
                        }
                    }
                }

                if !hardware_entries.is_empty() {
                    div { class: "od-catalog-group", role: "group", aria_label: "Hardware",
                        SectionHeading { title: "Hardware".to_owned() }
                        for entry in hardware_entries {
                            {
                                let is_selected = active_assembly.is_none()
                                    && selected_id.as_deref() == Some(entry.definition.id.as_str());
                                let id = entry.definition.id.clone();
                                let scope = scope.clone();
                                let spec = entry_spec_meta(entry);
                                rsx! {
                                    button {
                                        key: "{entry.definition.id}",
                                        r#type: "button",
                                        class: if is_selected { "objects-tree-item is-selected w-full" } else { "objects-tree-item w-full" },
                                        aria_pressed: is_selected,
                                        onclick: move |_| {
                                            assembly_selection.set(None);
                                            selected.set(Some((scope.clone(), id.clone())));
                                            view_generation.set(view_generation() + 1);
                                            generation.with_mut(|value| *value = value.wrapping_add(1));
                                            preview_activation.with_mut(|value| *value = value.wrapping_add(1));
                                        },
                                        span { class: "objects-tree-glyph", {category_glyph(CatalogCategory::Hardware)} }
                                        span { class: "objects-tree-label", "{preferred_label(&entry.definition)}" }
                                        span { class: "objects-tree-meta", "{spec}" }
                                    }
                                }
                            }
                        }
                    }
                }

                if no_matches {
                    p { class: "od-hint", role: "status", "No parts match this search or filter." }
                }
            }
        };

        let error = placement_error.map(|message| {
            rsx! { Alert { variant: AlertVariant::Destructive, "{message}" } }
        });
        let sticky = if let Some(preset_id) = active_assembly {
            let info = assembly_editor::preset_info(preset_id);
            rsx! {
                StickyActionFooter {
                    title: info.name.to_owned(),
                    badge: "Assembly",
                    badge_tone: StatusBadgeTone::Neutral,
                    subtitle: format!("{} · {}", info.composition_label(), info.cutout_label()),
                    options: error,
                    Button {
                        variant: ButtonVariant::Default,
                        button_type: "button",
                        class: TOUCH_CLS,
                        disabled: placement_busy,
                        onclick: move |_| on_place_assembly.call(crate::objects::MatrixPlacementSource::Preset(preset_id)),
                        "+ Place key assembly"
                    }
                    button {
                        r#type: "button",
                        class: "od-footer-link",
                        onclick: move |_| on_open_customize.call(()),
                        "Customize…"
                    }
                }
            }
        } else if let Some(entry) = selected_entry {
            let def = &entry.definition;
            let title = preferred_label(def).to_owned();
            let badge = details_logic::category_label(def);
            let subtitle = entry_footer_subtitle(&entry);
            let is_controller = matches!(def.kind, PartKind::Controller);
            let definition_id = def.id.clone();
            let kind = def.kind.clone();
            let can_apply_to_key = matrix_input_available(def);
            let place_controller = controller_placement_enabled && is_controller;
            let apply_unavailable = apply_to_key && !can_apply_to_key && !place_controller;
            let footer_options = (error.is_some() || place_controller || apply_unavailable).then(|| {
                rsx! {
                    if place_controller {
                        {placement_layout_select(&snapshot, &scope, layout_target)}
                    }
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
                            button_type: "button",
                            class: TOUCH_CLS,
                            disabled: placement_busy,
                            onclick: move |_| on_place_controller.call(definition_id.clone()),
                            if placement_busy { "Preparing controller…" } else { "+ Place controller" }
                        }
                    } else {
                        Button {
                            variant: ButtonVariant::Default,
                            button_type: "button",
                            class: TOUCH_CLS,
                            disabled: placement_busy || apply_unavailable,
                            onclick: move |_| on_place_component.call(
                                crate::part_placement::ComponentPlacementAction::PartsInspector {
                                    definition_id: definition_id.clone(),
                                    kind: kind.clone(),
                                }
                            ),
                            if apply_to_key { "Apply to selected key" } else { "+ Place on board" }
                        }
                    }
                    button {
                        r#type: "button",
                        class: "od-footer-link",
                        onclick: move |_| on_open_customize.call(()),
                        "Customize…"
                    }
                }
            }
        } else {
            rsx! {}
        };

        (list, sticky)
    } else {
        (
            catalogue_status(
                catalogue.error,
                "Component catalogue",
                "Loading component catalogue…",
            ),
            rsx! {},
        )
    };

    rsx! {
        section { class: "od-catalog-pane", "aria-label": "Parts catalog",
            crate::parts_view_generation::PartsViewGenerationOwner {
                workspace,
                view_generation,
            }
            SectionHeading { title: "Parts catalog".to_owned() }
            InputGroup { class: "max-[960px]:h-control-touch [@media(pointer:coarse)]:h-control-touch",
                span { class: "pointer-events-none flex items-center pl-2.5 text-muted-foreground", "aria-hidden": "true",
                    svg { class: "size-3.5 fill-none stroke-current stroke-[1.7]", view_box: "0 0 24 24", stroke_linecap: "round", stroke_linejoin: "round",
                        circle { cx: "11", cy: "11", r: "7" }
                        path { d: "m20 20-3.5-3.5" }
                    }
                }
                InputGroupInput {
                    id: format!("parts-library-search-{}", dioxus::core::current_scope_id().0),
                    class: "max-[960px]:h-control-touch [@media(pointer:coarse)]:h-control-touch",
                    r#type: InputType::Search,
                    aria_label: "Search footprints",
                    placeholder: "Search assemblies and parts",
                    value: query(),
                    oninput: move |event: FormEvent| {
                        query.set(event.value());
                        view_generation.set(view_generation() + 1);
                        generation.with_mut(|value| *value = value.wrapping_add(1));
                    },
                }
            }
            ChoiceRow::<CatalogCategory> {
                aria_label: "Filter parts".to_owned(),
                value: active_category,
                options: vec![
                    (CatalogCategory::All, "All".to_owned()),
                    (CatalogCategory::Assemblies, "Assemblies".to_owned()),
                    (CatalogCategory::Switches, "Switches".to_owned()),
                    (CatalogCategory::Controllers, "Controllers".to_owned()),
                    (CatalogCategory::Hardware, "Hardware".to_owned()),
                ],
                on_select: move |next| category.set(next),
            }
            {content}
            {footer}
        }
    }
}

/// Focused setup picker; uses the same catalogue and source-backed preview as Parts.
#[component]
pub fn ControllerSetupPicker(
    snapshot: AcceptedSnapshot,
    scope: Option<Scope>,
    mut selected: PartsSelection,
    on_place: EventHandler<String>,
    busy: bool,
    enabled: bool,
    error: Option<String>,
) -> Element {
    let catalogue = use_catalogue(&snapshot, &scope);
    let mut generation = use_context::<PartsSelectionGeneration>().0;
    let mut activation = use_context::<PartsPreviewActivation>().0;
    let mut assembly = use_context::<PartsAssemblySelection>().0;
    let mut search = use_signal(String::new);
    let loaded = catalogue.entries.is_some();
    let entries = catalogue.entries.unwrap_or_default();
    let controllers = catalogue_choices(&entries)
        .into_iter()
        .filter(|entry| entry.definition.kind == boardstudio_model::model::PartKind::Controller)
        .collect::<Vec<_>>();
    let selection = selected().filter(|(owner, _)| owner == &scope);
    let needle = search().trim().to_lowercase();
    let matches = controllers
        .iter()
        .copied()
        .filter(|entry| {
            preferred_label(&entry.definition)
                .to_lowercase()
                .contains(&needle)
        })
        .collect::<Vec<_>>();
    let chosen = matches
        .iter()
        .copied()
        .find(|entry| {
            selection
                .as_ref()
                .is_some_and(|(_, id)| id == &entry.definition.id)
        })
        .or_else(|| matches.first().copied());
    let chosen_id = chosen.map(|entry| entry.definition.id.clone());
    let position = matches
        .iter()
        .position(|entry| Some(&entry.definition.id) == chosen_id.as_ref())
        .unwrap_or(0);
    let previous = (!matches.is_empty()).then(|| {
        matches[(position + matches.len() - 1) % matches.len()]
            .definition
            .id
            .clone()
    });
    let next = (!matches.is_empty()).then(|| {
        matches[(position + 1) % matches.len()]
            .definition
            .id
            .clone()
    });
    let owner = scope.clone();
    let choose = EventHandler::new(move |id: String| {
        selected.set(Some((owner.clone(), id)));
        assembly.set(None);
        generation.with_mut(|value| *value = value.wrapping_add(1));
        activation.with_mut(|value| *value = value.wrapping_add(1));
    });
    use_effect(use_reactive((&loaded, &needle, &chosen_id), move |_| {
        let _ = document::eval(
            r#"
            const rail = document.querySelector('[role="group"][aria-label="Controllers"]');
            const card = rail?.querySelector('[aria-pressed="true"]');
            if (rail && card) rail.scrollTo({left: card.offsetLeft - rail.offsetLeft - (rail.clientWidth - card.offsetWidth) / 2,
                behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'instant' : 'smooth'});
        "#,
        );
    }));
    let navigation_disabled = matches.len() < 2;
    rsx! {
        section { class: "grid grid-cols-1 gap-3 min-w-0", aria_label: "Controller selection", aria_roledescription: "carousel",
            TextField {
                id: format!("parts-controller-search-{}", dioxus::core::current_scope_id().0),
                label: "Search controllers", plain_label: true, aria_label: "Search controllers",
                class: "", control_class: "max-[960px]:h-control-touch [@media(pointer:coarse)]:h-control-touch",
                aria_invalid: None, r#type: InputType::Search, placeholder: "Find a controller…", value: search(),
                oninput: move |event: FormEvent| search.set(event.value()),
            }
            div { class: "flex items-center gap-1 text-muted-foreground text-xs [&>span]:flex-1 [&>span]:tabular-nums [&_svg]:size-5 [&_svg]:fill-none [&_svg]:stroke-current [&_svg]:stroke-[1.5]",
                span { role: "status", aria_live: "polite", if matches.is_empty() { "0 controllers" } else { "{position + 1} of {matches.len()}" } }
                Tooltip {
                    TooltipTrigger { as: move |attributes| { let previous = previous.clone(); rsx! {
                        Button { attributes, variant: ButtonVariant::Secondary, size: ButtonSize::IconSm,
                            class: "max-[960px]:h-control-touch max-[960px]:min-w-control-touch [@media(pointer:coarse)]:h-control-touch [@media(pointer:coarse)]:min-w-control-touch",
                            aria_label: "Previous controller", disabled: navigation_disabled,
                            onclick: move |_| { if let Some(id) = previous.clone() { choose.call(id); } },
                            boardstudio_web_ui_shared::ui::icons::ChevronDown { class: "rotate-90" }
                        }
                    } } }
                    TooltipContent { "Previous controller" }
                }
                Tooltip {
                    TooltipTrigger { as: move |attributes| { let next = next.clone(); rsx! {
                        Button { attributes, variant: ButtonVariant::Secondary, size: ButtonSize::IconSm,
                            class: "max-[960px]:h-control-touch max-[960px]:min-w-control-touch [@media(pointer:coarse)]:h-control-touch [@media(pointer:coarse)]:min-w-control-touch",
                            aria_label: "Next controller", disabled: navigation_disabled,
                            onclick: move |_| { if let Some(id) = next.clone() { choose.call(id); } },
                            boardstudio_web_ui_shared::ui::icons::ChevronDown { class: "-rotate-90" }
                        }
                    } } }
                    TooltipContent { "Next controller" }
                }
            }
            div { class: "relative flex flex-nowrap overflow-x-auto snap-x snap-mandatory [scrollbar-width:thin] pt-1 pb-3", role: "group", aria_label: "Controllers",
                for entry in &controllers {
                    {
                        let id = entry.definition.id.clone();
                        let active = chosen_id.as_ref() == Some(&id);
                        let matching = preferred_label(&entry.definition).to_lowercase().contains(&needle);
                        rsx! { Button {
                            key: "{id}", class: "flex h-auto flex-[0_0_192px] flex-col items-stretch gap-2.5 max-w-[192px] min-w-0 mr-2 p-3 rounded-xl border border-border bg-secondary text-center snap-center overflow-hidden transition-all motion-reduce:transition-none data-[match=false]:basis-0 data-[match=false]:max-w-0 data-[match=false]:px-0 data-[match=false]:mr-0 data-[match=false]:opacity-0 data-[match=false]:invisible aria-pressed:border-primary aria-pressed:bg-selected aria-pressed:text-selected-foreground [&_strong]:block [&_strong]:min-w-[168px] [&_strong]:truncate [&_strong]:text-xs [&_strong]:font-semibold [&_strong]:leading-[1.4]", variant: ButtonVariant::Ghost, aria_pressed: active,
                            attributes: {
                                let mut attributes = vec![Attribute::new("data-match", matching, None, false)];
                                if !matching { attributes.push(Attribute::new("aria-hidden", "true", None, false)); }
                                attributes
                            },
                            disabled: !matching,
                            onclick: move |_| choose.call(id.clone()),
                            preview::ControllerFootprintThumbnail { definition: entry.definition.clone() }
                            strong { "{preferred_label(&entry.definition)}" }
                        } }
                    }
                }
            }
            if let Some(entry) = chosen {
                {
                    let id = entry.definition.id.clone();
                    rsx! { Button {
                        class: TOUCH_CLS,
                        disabled: busy || !enabled, onclick: move |_| { choose.call(id.clone()); on_place.call(id.clone()); },
                        if busy { "Preparing controller…" } else { "Place controller" }
                    } }
                }
            } else {
                if !loaded {
                    if let Some(error) = catalogue.error { Alert { variant: AlertVariant::Destructive, "{error}" } }
                    else { div { role: "status", Spinner {} "Loading controllers…" } }
                } else { div { role: "status", Callout { "No controllers match this search." } } }
            }
            if let Some(error) = error { Alert { variant: AlertVariant::Destructive, "{error}" } }
        }
    }
}
