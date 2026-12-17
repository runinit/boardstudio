use super::*;
use boardstudio_model::model::PartKind;
use boardstudio_web_catalogue::catalogue::{CatalogCategory, catalog_category};
use boardstudio_web_ui_model::{PtrRc, Workspace};
use boardstudio_web_ui_shared::inspector_fields::{TOUCH_CLS, TextField};
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, ChoiceStyle, SectionHeading, StatusBadgeTone, StickyActionFooter,
};

#[path = "library_panels/catalog.rs"]
mod catalog;
#[path = "library_panels/footer.rs"]
mod footer;
#[path = "library_panels/quick_options.rs"]
mod quick_options;
use boardstudio_web_ui_model::handoffs::PartsPlacementHandoff;
use catalog::{CatalogFilter, CatalogRows, catalog_list, category_sprites};
use footer::{CatalogFooter, placement_counts};

/// Selection signals the catalog rows and sticky footer write when the user
/// picks an entry, a key assembly preset, or an assembly option.
#[derive(Clone, Copy)]
struct CatalogSelection {
    selected: PartsSelection,
    view_generation: Signal<u64>,
    generation: Signal<u64>,
    preview_activation: Signal<u64>,
    assembly_selection: Signal<Option<assembly_editor::MatrixPresetId>>,
    assembly_orientation: Signal<assembly_editor::SwitchOrientation>,
}

impl CatalogSelection {
    /// Selects a definition (with its key assembly preset, if any) and restarts its preview.
    fn select(
        mut self,
        preset: Option<assembly_editor::MatrixPresetId>,
        scope: Option<Scope>,
        definition_id: String,
    ) {
        self.assembly_selection.set(preset);
        self.selected.set(Some((scope, definition_id)));
        self.view_generation.set((self.view_generation)() + 1);
        self.bump_preview();
    }

    fn bump_preview(mut self) {
        self.generation
            .with_mut(|value| *value = value.wrapping_add(1));
        self.preview_activation
            .with_mut(|value| *value = value.wrapping_add(1));
    }
}

// A workspace transition invalidates the create action mounted here: the
// effect subscribes to workspace only. Reading the generation through
// `peek` avoids subscribing to the signal this transition deliberately
// advances.
fn use_parts_view_generation(workspace: Signal<Workspace>, mut view_generation: Signal<u64>) {
    use_effect(use_reactive((&workspace(),), move |_| {
        let next_generation = (*view_generation.peek()).saturating_add(1);
        view_generation.set(next_generation);
    }));
}

/// Dedicated `Parts > Catalog` tab: search, category filter, flat groups, and sticky placement footer.
#[component]
pub fn PartsLibraryPanel(
    snapshot: AcceptedSnapshot,
    scope: Option<Scope>,
    workspace: Signal<Workspace>,
    mut query: PartsQuery,
    selected: PartsSelection,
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
    let parts_state = use_context::<PartsWorkspaceState>();
    let selection = CatalogSelection {
        selected,
        view_generation,
        generation: parts_state.selection_generation(),
        preview_activation: parts_state.preview_activation(),
        assembly_selection: parts_state.assembly_selection(),
        assembly_orientation: parts_state.assembly_orientation(),
    };
    let mut generation = selection.generation;
    let catalogue = use_catalogue(&snapshot, &scope);
    use_parts_view_generation(workspace, view_generation);

    let active_category = category();
    let search = query().trim().to_lowercase();
    let active_assembly = (selection.assembly_selection)();
    let apply_to_key = selected_context().as_ref().is_some_and(|ctx| {
        scope.as_ref() == Some(&ctx.scope)
            && matches!(ctx.context, crate::objects::TreeContext::Key { .. })
    });

    // Destination handoff: folded every render so catalog browsing keeps the
    // board/half, source matrix and explicit override the user came with.
    let handoff_cell = use_hook(|| Rc::new(RefCell::new(None::<PartsPlacementHandoff>)));
    let handoff = scope.as_ref().map(|scope| {
        let next = PartsPlacementHandoff::observe(
            handoff_cell.borrow().as_ref(),
            scope,
            selected_context().as_ref(),
            layout_target().as_deref(),
        );
        *handoff_cell.borrow_mut() = Some(next.clone());
        next
    });
    let on_override_destination = use_callback({
        let handoff_cell = handoff_cell.clone();
        move |layout_id: Option<String>| {
            if let Some(handoff) = handoff_cell.borrow_mut().as_mut() {
                handoff.override_destination(layout_id.clone());
            }
            let mut layout_target = layout_target;
            layout_target.set(layout_id);
        }
    });
    let on_return_to_layout = use_callback({
        let handoff_cell = handoff_cell.clone();
        let document = snapshot.document.clone();
        let scope = scope.clone();
        move |()| {
            let target = handoff_cell
                .borrow()
                .as_ref()
                .and_then(PartsPlacementHandoff::return_target)
                .filter(|target| footer::return_target_exists(&document, &target.context))
                .map(|target| crate::objects::ScopedTreeContext {
                    scope: scope.clone().unwrap_or_else(|| target.scope.clone()),
                    context: target.context.clone(),
                });
            let mut selected_context = selected_context;
            if target.is_some() && *selected_context.peek() != target {
                selected_context.set(target);
            }
            let mut workspace = workspace;
            workspace.set(Workspace::Layout);
        }
    });
    let profile_editor = crate::parts_mechanical_profile::use_profile_editor_target();
    let entries = catalogue.entries.map(PtrRc);
    let catalog_rows = use_memo(use_reactive(
        (&entries, &active_category, &search),
        |(entries, active_category, search)| {
            Some(CatalogRows::build(&entries?, active_category, &search))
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
        move |id: Rc<str>| selection.select(None, scope.clone(), id.to_string())
    });
    let on_select_assembly = use_callback({
        let scope = scope.clone();
        move |preset_id: assembly_editor::MatrixPresetId| {
            let definition_id = assembly_editor::preset_info(preset_id).definition_id;
            selection.select(Some(preset_id), scope.clone(), definition_id.to_owned());
        }
    });
    let placement_counts = use_memo(use_reactive((&snapshot.token, &scope), {
        let document = snapshot.document.clone();
        move |(_, scope)| placement_counts(&document, &scope)
    }));
    let quick_options_pending = use_signal(|| false);
    let catalog_rows = catalog_rows.read();
    let (content, footer) = if let Some(rows) = catalog_rows.as_ref() {
        let selection_value = selected();
        let selected_id = selection_value
            .as_ref()
            .filter(|(selected_scope, id)| selected_scope == &scope && rows.by_id.contains_key(id))
            .map(|(_, id)| id)
            .or(rows.default_id.as_ref());
        let selected_entry = selected_id.and_then(|id| rows.by_id.get(id));
        let list = catalog_list(
            rows,
            selected_id,
            active_assembly,
            row_limit,
            &sprite_prefix,
            on_select_entry,
            on_select_assembly,
        );

        let placement_counts_ref = placement_counts.read();
        let (placed_by_def, placed_total) = &*placement_counts_ref;
        let sticky = CatalogFooter {
            snapshot: &snapshot,
            scope: &scope,
            layout_target,
            handoff: handoff.as_ref(),
            quick_options_pending,
            on_override_destination,
            on_return_to_layout,
            profile_editor,
            selection,
            placed_by_def,
            placed_total: *placed_total,
            apply_to_key,
            controller_placement_enabled,
            placement_busy,
            placement_error: placement_error.as_deref(),
            on_place_controller,
            on_place_component,
            on_place_assembly,
            on_open_customize,
        }
        .render(active_assembly, selected_entry);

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
            {category_sprites(&sprite_prefix)}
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
    let parts_state = use_context::<PartsWorkspaceState>();
    let mut generation = parts_state.selection_generation();
    let mut activation = parts_state.preview_activation();
    let mut assembly = parts_state.assembly_selection();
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

#[cfg(test)]
mod tests {
    use boardstudio_web_ui_model::Workspace;
    use dioxus::prelude::*;
    use std::{cell::Cell, rc::Rc, time::Duration};

    type Probe = Rc<Cell<Option<(Signal<Workspace>, Signal<u64>)>>>;

    /// Mounts the production workspace-change hook [`super::use_parts_view_generation`].
    #[component]
    fn GenerationProbe(workspace: Signal<Workspace>, view_generation: Signal<u64>) -> Element {
        super::use_parts_view_generation(workspace, view_generation);
        rsx! {}
    }

    fn host() -> Element {
        let probe = use_context::<Probe>();
        let workspace = use_signal(|| Workspace::Parts);
        let generation = use_signal(|| 0_u64);
        probe.set(Some((workspace, generation)));
        rsx! {
            GenerationProbe { workspace, view_generation: generation }
        }
    }

    async fn settle(dom: &mut VirtualDom) {
        for _ in 0..30 {
            if tokio::time::timeout(Duration::from_millis(10), dom.wait_for_work())
                .await
                .is_err()
            {
                break;
            }
            dom.render_immediate_to_vec();
        }
    }

    #[tokio::test]
    async fn mounted_workspace_generation_advances_once_without_self_subscribing() {
        let probe = Probe::default();
        let mut dom = VirtualDom::new(host);
        dom.provide_root_context(probe.clone());
        dom.rebuild_in_place();

        let (mut workspace, generation) = probe.get().unwrap();
        for (next, expected, message) in [
            (None, 1, "initial workspace owner is observed once"),
            (None, 1, "generation writes do not rerun the effect"),
            (
                Some(Workspace::Layout),
                2,
                "one workspace transition advances once",
            ),
            (None, 2, "settled workspace does not advance again"),
            (
                Some(Workspace::Parts),
                3,
                "returning to Parts is another transition",
            ),
            (None, 3, "settled return does not advance again"),
        ] {
            if let Some(next) = next {
                workspace.set(next);
            }
            settle(&mut dom).await;
            assert_eq!(*generation.peek(), expected, "{message}");
        }
    }
}
