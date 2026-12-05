use super::*;
use boardstudio_model::model::PartKind;
use boardstudio_web_catalogue::catalogue::{CatalogCategory, catalog_category};
use boardstudio_web_ui_model::{PtrRc, Workspace};
use boardstudio_web_ui_shared::inspector_fields::{TOUCH_CLS, TextField};
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, SectionHeading, StatusBadgeTone, StickyActionFooter,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CatalogFilter {
    All,
    Assemblies,
    Category(CatalogCategory),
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

fn category_glyph_suffix(kind: CatalogFilter) -> &'static str {
    match kind {
        CatalogFilter::Assemblies => "asm",
        CatalogFilter::Category(category) => match category {
            CatalogCategory::Switches => "sw",
            CatalogCategory::Controllers => "mcu",
            CatalogCategory::Stabilizers => "stab",
            CatalogCategory::Displays => "disp",
            CatalogCategory::Connectors => "conn",
            CatalogCategory::Input => "input",
            CatalogCategory::Led => "led",
            CatalogCategory::Mounting => "mount",
            CatalogCategory::Utility => "util",
        },
        CatalogFilter::All => "util",
    }
}

fn category_glyph(sprite_prefix: &str, kind: CatalogFilter) -> Element {
    let suffix = category_glyph_suffix(kind);
    rsx! {
        svg {
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.7",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            r#use { href: "#{sprite_prefix}-{suffix}" }
        }
    }
}

#[component]
fn CatalogRowItem(
    id: Rc<str>,
    label: Rc<str>,
    spec: Rc<str>,
    sprite_prefix: Rc<str>,
    category: CatalogFilter,
    selected: bool,
    on_select: EventHandler<Rc<str>>,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: if selected { "objects-tree-item is-selected w-full" } else { "objects-tree-item w-full" },
            aria_pressed: selected,
            onclick: move |_| on_select.call(id.clone()),
            span { class: "objects-tree-glyph", {category_glyph(&sprite_prefix, category)} }
            span { class: "objects-tree-label", "{label}" }
            span { class: "objects-tree-meta", "{spec}" }
        }
    }
}

/// Dedicated `Parts > Catalog` tab: search, category filter, flat groups, and sticky placement footer.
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
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:parts_library");
    let mut category = use_signal(|| CatalogFilter::All);
    let mut generation = use_context::<PartsSelectionGeneration>().0;
    let mut preview_activation = use_context::<PartsPreviewActivation>().0;
    let mut assembly_selection = use_context::<PartsAssemblySelection>().0;
    let mut assembly_orientation = use_context::<PartsAssemblyOrientation>().0;
    let catalogue = use_catalogue(&snapshot, &scope);

    let active_category = category();
    let search = query().trim().to_lowercase();
    let active_assembly = assembly_selection();
    let apply_to_key = selected_context().as_ref().is_some_and(|ctx| {
        scope.as_ref() == Some(&ctx.scope)
            && matches!(ctx.context, crate::objects::TreeContext::Key { .. })
    });

    let entries = catalogue.entries.map(PtrRc);
    let catalog_rows = use_memo(use_reactive(
        (&entries, &active_category, &search),
        |(entries, active_category, search)| {
            let entries = entries?;
            let listed = catalogue_choices(&entries);
            let default_id = selected_definition_id(&listed, &search, None, &None);
            let assemblies = if matches!(
                active_category,
                CatalogFilter::All | CatalogFilter::Assemblies
            ) {
                matching_assembly_presets(&search)
                    .into_iter()
                    .map(|preset| preset.id)
                    .collect()
            } else {
                Vec::new()
            };
            let mut groups = CatalogCategory::ALL
                .iter()
                .map(|&cat| (cat, cat.label(), Vec::new()))
                .collect::<Vec<_>>();
            let mut by_id = std::collections::HashMap::new();
            for entry in listed {
                by_id
                    .entry(entry.definition.id.clone())
                    .or_insert_with(|| entry.clone());
                let category = catalog_category(&entry.definition);
                if (active_category == CatalogFilter::All
                    || active_category == CatalogFilter::Category(category))
                    && details_logic::matches_catalog_search(entry, &search)
                    && let Some((_, _, rows)) =
                        groups.iter_mut().find(|(kind, _, _)| *kind == category)
                {
                    rows.push((
                        Rc::<str>::from(entry.definition.id.as_str()),
                        Rc::<str>::from(preferred_label(&entry.definition)),
                        Rc::<str>::from(entry_spec_meta(entry)),
                    ));
                }
            }
            Some((by_id, default_id, assemblies, groups))
        },
    ));
    let scope_id = dioxus::core::current_scope_id().0;
    let sprite_prefix: Rc<str> = use_hook(|| Rc::<str>::from(format!("parts-cat-{scope_id}")));
    #[cfg(target_arch = "wasm32")]
    let mut show_all_rows = use_signal(|| false);
    #[cfg(target_arch = "wasm32")]
    let row_limit = {
        let unfiltered = active_category == CatalogFilter::All && search.is_empty();
        let catalog_available = use_memo(move || catalog_rows.read().is_some());
        use_effect(use_reactive((&unfiltered,), move |(unfiltered,)| {
            if unfiltered && catalog_available() && !*show_all_rows.peek() {
                // Dioxus cancels this task when the catalog panel unmounts.
                spawn(async move {
                    boardstudio_web_runtime::platform::yield_for_paint().await;
                    boardstudio_web_runtime::platform::sleep(30).await;
                    show_all_rows.set(true);
                });
            }
        }));
        if unfiltered && !show_all_rows() {
            16
        } else {
            usize::MAX
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    let row_limit = usize::MAX;

    let on_select_entry = use_callback({
        let scope = scope.clone();
        move |id: Rc<str>| {
            assembly_selection.set(None);
            selected.set(Some((scope.clone(), id.to_string())));
            view_generation.set(view_generation() + 1);
            generation.with_mut(|value| *value = value.wrapping_add(1));
            preview_activation.with_mut(|value| *value = value.wrapping_add(1));
        }
    });
    let placement_counts = use_memo(use_reactive((&snapshot.token, &scope), {
        let document = snapshot.document.clone();
        move |(_, scope)| {
            let board_part_ids: Option<std::collections::HashSet<&str>> =
                scope.as_ref().and_then(|s| {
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
    }));
    let catalog_rows = catalog_rows.read();
    let (content, footer) = if let Some((by_id, default_id, visible_assemblies, groups)) =
        catalog_rows.as_ref()
    {
        let selection = selected();
        let selected_id = selection
            .as_ref()
            .filter(|(selected_scope, id)| selected_scope == &scope && by_id.contains_key(id))
            .map(|(_, id)| id)
            .or(default_id.as_ref());
        let selected_entry = selected_id.and_then(|id| by_id.get(id));
        let no_matches =
            visible_assemblies.is_empty() && groups.iter().all(|(_, _, rows)| rows.is_empty());

        let mut remaining_rows = row_limit.saturating_sub(visible_assemblies.len());
        let list = rsx! {
            div { class: "od-catalog-list",
                if !visible_assemblies.is_empty() {
                    div { class: "od-catalog-group", role: "group", aria_label: "Key assemblies",
                        SectionHeading { title: "Key assemblies".to_owned() }
                        for &preset_id in visible_assemblies {
                            {
                                let preset = assembly_editor::preset_info(preset_id);
                                let is_selected = active_assembly == Some(preset_id);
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
                                        span { class: "objects-tree-glyph", {category_glyph(&sprite_prefix, CatalogFilter::Assemblies)} }
                                        span { class: "objects-tree-label", "{preset.name}" }
                                        span { class: "objects-tree-meta", "{preset.spec_label()}" }
                                    }
                                }
                            }
                        }
                    }
                }

                for (group_category, label, rows) in groups.iter().filter(|(_, _, rows)| !rows.is_empty()) {
                    {
                        let visible = rows.len().min(remaining_rows);
                        remaining_rows -= visible;
                        let selected_extra = selected_id.and_then(|sel| {
                            rows[visible..]
                                .iter()
                                .find(|(id, _, _)| id.as_ref() == sel.as_str())
                        });
                        (visible > 0 || selected_extra.is_some()).then(|| rsx! {
                            div { key: "{label}", class: "od-catalog-group", role: "group", aria_label: "{label}",
                                SectionHeading { title: (*label).to_owned() }
                                for (id, name, spec) in &rows[..visible] {
                                    CatalogRowItem {
                                        key: "{id}",
                                        id: id.clone(),
                                        label: name.clone(),
                                        spec: spec.clone(),
                                        sprite_prefix: sprite_prefix.clone(),
                                        category: CatalogFilter::Category(*group_category),
                                        selected: active_assembly.is_none() && selected_id.map(String::as_str) == Some(id.as_ref()),
                                        on_select: on_select_entry,
                                    }
                                }
                                if let Some((id, name, spec)) = selected_extra {
                                    CatalogRowItem {
                                        key: "{id}",
                                        id: id.clone(),
                                        label: name.clone(),
                                        spec: spec.clone(),
                                        sprite_prefix: sprite_prefix.clone(),
                                        category: CatalogFilter::Category(*group_category),
                                        selected: active_assembly.is_none(),
                                        on_select: on_select_entry,
                                    }
                                }
                            }
                        })
                    }
                }

                if no_matches {
                    p { class: "od-hint", role: "status", "No parts match this search or filter." }
                }
            }
        };

        let placement_counts_ref = placement_counts.read();
        let (placed_by_def, placed_total) = &*placement_counts_ref;
        let placed_total = *placed_total;
        let placed_hint = (placed_total > 0).then(|| {
            let mut ws = workspace;
            let plural = if placed_total == 1 { "" } else { "s" };
            rsx! {
                p { class: "od-catalog-footer-hint",
                    "{placed_total} placement{plural} on the board. "
                    button {
                        r#type: "button",
                        class: "od-footer-link",
                        onclick: move |_| ws.set(Workspace::Layout),
                        "View in Layout"
                    }
                }
            }
        });
        let error = placement_error.map(|message| {
            rsx! { Alert { variant: AlertVariant::Destructive, "{message}" } }
        });
        let sticky = if let Some(preset_id) = active_assembly {
            let info = assembly_editor::preset_info(preset_id);
            let placed_count = placed_by_def.get(info.definition_id).copied().unwrap_or(0);
            let title = footer_title(info.name, placed_count);
            let asm_options = rsx! {
                ChoiceRow::<bool> {
                    aria_label: format!("Mounting mode for {}", info.name),
                    value: info.hotswap,
                    options: vec![
                        (false, "Solder".to_owned()),
                        (true, "Hotswap".to_owned()),
                    ],
                    on_select: move |hotswap| {
                        let next = info.with_hotswap(hotswap);
                        assembly_selection.set(Some(next));
                        generation.with_mut(|v| *v = v.wrapping_add(1));
                        preview_activation.with_mut(|v| *v = v.wrapping_add(1));
                    },
                }
                ChoiceRow::<assembly_editor::SwitchOrientation> {
                    aria_label: "LED orientation".to_owned(),
                    value: assembly_orientation(),
                    options: vec![
                        (assembly_editor::SwitchOrientation::South, "South-facing LED".to_owned()),
                        (assembly_editor::SwitchOrientation::North, "North-facing LED".to_owned()),
                    ],
                    on_select: move |next| {
                        assembly_orientation.set(next);
                        generation.with_mut(|v| *v = v.wrapping_add(1));
                    },
                }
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
                    if let Some(hint) = placed_hint {
                        {hint}
                    }
                }
            }
        } else if let Some(entry) = selected_entry {
            let def = &entry.definition;
            let placed_count = placed_by_def.get(&def.id).copied().unwrap_or(0);
            let title = footer_title(preferred_label(def), placed_count);
            let badge = details_logic::category_label(def);
            let subtitle = entry_footer_subtitle(entry);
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
                    if let Some(hint) = placed_hint {
                        {hint}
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
            svg { class: "pointer-events-none absolute size-0 overflow-hidden", width: "0", height: "0", "aria-hidden": "true",
                defs {
                    symbol { id: "{sprite_prefix}-asm", view_box: "0 0 24 24",
                        path { d: "M12 2 2 7l10 5 10-5-10-5ZM2 17l10 5 10-5M2 12l10 5 10-5" }
                    }
                    symbol { id: "{sprite_prefix}-sw", view_box: "0 0 24 24",
                        path { d: "M5 5h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2ZM7 9h10M7 13h4M15 13h2" }
                    }
                    symbol { id: "{sprite_prefix}-mcu", view_box: "0 0 24 24",
                        path { d: "M8.5 7h7A1.5 1.5 0 0 1 17 8.5v7a1.5 1.5 0 0 1-1.5 1.5h-7A1.5 1.5 0 0 1 7 15.5v-7A1.5 1.5 0 0 1 8.5 7ZM9 3v4M15 3v4M9 17v4M15 17v4M3 9h4M3 15h4M17 9h4M17 15h4" }
                    }
                    symbol { id: "{sprite_prefix}-stab", view_box: "0 0 24 24",
                        path { d: "M4 10h16M6 7v10M18 7v10M9 14h6" }
                    }
                    symbol { id: "{sprite_prefix}-disp", view_box: "0 0 24 24",
                        path { d: "M3 6h18a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1ZM6 10h12v4H6z" }
                    }
                    symbol { id: "{sprite_prefix}-conn", view_box: "0 0 24 24",
                        path { d: "M7 7h10v6a5 5 0 0 1-10 0V7ZM10 3v4M14 3v4M12 18v3" }
                    }
                    symbol { id: "{sprite_prefix}-input", view_box: "0 0 24 24",
                        path { d: "M12 5a7 7 0 1 0 0 14 7 7 0 1 0 0-14ZM12 12l4-2" }
                    }
                    symbol { id: "{sprite_prefix}-led", view_box: "0 0 24 24",
                        path { d: "M9 18h6M10 21h4M12 3a5 5 0 0 0-3 9v2h6v-2a5 5 0 0 0-3-9Z" }
                    }
                    symbol { id: "{sprite_prefix}-mount", view_box: "0 0 24 24",
                        path { d: "M12 4a8 8 0 1 0 0 16 8 8 0 1 0 0-16ZM12 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 1 0 0-5Z" }
                    }
                    symbol { id: "{sprite_prefix}-util", view_box: "0 0 24 24",
                        path { d: "M4 6h16M4 12h16M4 18h10" }
                    }
                }
            }
            crate::parts_view_generation::PartsViewGenerationOwner {
                workspace,
                view_generation,
            }
            SectionHeading { title: "Parts catalog".to_owned() }
            InputGroup { class: "max-[960px]:h-control-touch [@media(pointer:coarse)]:h-control-touch",
                span { class: "pointer-events-none flex items-center pl-2.5 text-muted-foreground", "aria-hidden": "true",
                    boardstudio_web_ui_shared::ui::icons::Search { class: "size-3.5" }
                }
                InputGroupInput {
                    id: format!("parts-library-search-{scope_id}"),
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
            ChoiceRow::<CatalogFilter> {
                aria_label: "Filter parts".to_owned(),
                value: active_category,
                wrap: true,
                options: std::iter::once((CatalogFilter::All, "All".to_owned()))
                    .chain(std::iter::once((
                        CatalogFilter::Assemblies,
                        "Assemblies".to_owned(),
                    )))
                    .chain(
                        CatalogCategory::ALL
                            .iter()
                            .map(|&cat| (CatalogFilter::Category(cat), cat.label().to_owned())),
                    )
                    .collect(),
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
    let choose = use_callback(move |id: String| {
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
