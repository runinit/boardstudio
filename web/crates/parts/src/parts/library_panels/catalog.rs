//! Catalog filter model, grouped rows, and the row list with its category glyph sprites.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CatalogFilter {
    All,
    Assemblies,
    Category(CatalogCategory),
}

type CatalogRow = (Rc<str>, Rc<str>, Rc<str>);

/// Filtered catalog projection: lookup by id, default selection, visible
/// assembly presets, and per-category rows in `CatalogCategory::ALL` order.
#[derive(PartialEq)]
pub(super) struct CatalogRows {
    pub(super) by_id: std::collections::HashMap<String, CatalogEntry>,
    pub(super) default_id: Option<String>,
    pub(super) assemblies: Vec<assembly_editor::MatrixPresetId>,
    groups: Vec<(CatalogCategory, &'static str, Vec<CatalogRow>)>,
}

impl CatalogRows {
    pub(super) fn build(
        entries: &[CatalogEntry],
        active_category: CatalogFilter,
        search: &str,
    ) -> Self {
        let listed = catalogue_choices(entries);
        let default_id = selected_definition_id(&listed, search, None, &None);
        let assemblies = if matches!(
            active_category,
            CatalogFilter::All | CatalogFilter::Assemblies
        ) {
            matching_assembly_presets(search)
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
                && details_logic::matches_catalog_search(entry, search)
                && let Some((_, _, rows)) = groups.iter_mut().find(|(kind, _, _)| *kind == category)
            {
                rows.push((
                    Rc::<str>::from(entry.definition.id.as_str()),
                    Rc::<str>::from(preferred_label(&entry.definition)),
                    Rc::<str>::from(entry_spec_meta(entry)),
                ));
            }
        }
        Self {
            by_id,
            default_id,
            assemblies,
            groups,
        }
    }

    fn no_matches(&self) -> bool {
        self.assemblies.is_empty() && self.groups.iter().all(|(_, _, rows)| rows.is_empty())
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

/// Assembly presets first, then category groups capped at `row_limit` rows in
/// total; a selected entry beyond the cap still renders in its group.
pub(super) fn catalog_list(
    rows: &CatalogRows,
    selected_id: Option<&String>,
    active_assembly: Option<assembly_editor::MatrixPresetId>,
    row_limit: usize,
    sprite_prefix: &Rc<str>,
    on_select_entry: Callback<Rc<str>>,
    on_select_assembly: Callback<assembly_editor::MatrixPresetId>,
) -> Element {
    let mut remaining_rows = row_limit.saturating_sub(rows.assemblies.len());
    rsx! {
        div { class: "od-catalog-list",
            if !rows.assemblies.is_empty() {
                div { class: "od-catalog-group", role: "group", aria_label: "Key assemblies",
                    SectionHeading { title: "Key assemblies".to_owned() }
                    for &preset_id in &rows.assemblies {
                        {
                            let preset = assembly_editor::preset_info(preset_id);
                            let is_selected = active_assembly == Some(preset_id);
                            rsx! {
                                button {
                                    key: "asm-{preset.name}",
                                    r#type: "button",
                                    class: if is_selected { "objects-tree-item is-selected w-full" } else { "objects-tree-item w-full" },
                                    aria_pressed: is_selected,
                                    onclick: move |_| on_select_assembly.call(preset_id),
                                    span { class: "objects-tree-glyph", {category_glyph(sprite_prefix, CatalogFilter::Assemblies)} }
                                    span { class: "objects-tree-label", "{preset.name}" }
                                    span { class: "objects-tree-meta", "{preset.spec_label()}" }
                                }
                            }
                        }
                    }
                }
            }

            for (group_category, label, rows) in rows.groups.iter().filter(|(_, _, rows)| !rows.is_empty()) {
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

            if rows.no_matches() {
                p { class: "od-hint", role: "status", "No parts match this search or filter." }
            }
        }
    }
}

/// Hidden `<symbol>` sprite sheet referenced by every row's category glyph.
pub(super) fn category_sprites(sprite_prefix: &str) -> Element {
    rsx! {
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
    }
}

#[test]
fn catalog_search_only_offers_available_matching_parts() {
    use boardstudio_web_runtime::test_support::TestDoc;
    let template = TestDoc::new("catalog")
        .switch_definition()
        .build()
        .definitions
        .remove(0);
    let entries = [
        ("battery", "Battery connector"),
        ("button", "Reset button"),
        (
            "assembly-keyboard/definition/battery",
            "Battery assembly snapshot",
        ),
        ("retired", "Battery legacy controller"),
    ]
    .map(|(id, name)| {
        let mut definition = template.clone();
        definition.id = id.into();
        definition.name = name.into();
        definition.generator = (id == "retired").then(|| boardstudio_model::model::PartGenerator {
            source: "infused-kim/nice_nano_pretty".into(),
            version: "legacy".into(),
            parameters: Default::default(),
        });
        CatalogEntry {
            definition: Rc::new(definition),
            source: catalogue::CatalogueSource::Project,
        }
    });
    let rows = CatalogRows::build(&entries, CatalogFilter::All, "battery");
    assert_eq!(rows.default_id.as_deref(), Some("battery"));
    assert_eq!(rows.by_id.len(), 2);
    assert!(rows.by_id.contains_key("button"));
    let visible: Vec<&str> = rows
        .groups
        .iter()
        .flat_map(|(_, _, group)| group.iter().map(|(id, _, _)| id.as_ref()))
        .collect();
    assert_eq!(visible, ["battery"]);

    let rows = CatalogRows::build(&entries, CatalogFilter::Assemblies, "hotswap rgb");
    use assembly_editor::MatrixPresetId::{ChocHotswapRgb, MxHotswapRgb};
    assert_eq!(rows.assemblies, [MxHotswapRgb, ChocHotswapRgb]);
    for id in rows.assemblies {
        let preset = assembly_editor::preset_info(id);
        assert!(preset.hotswap && preset.led);
        assert_eq!(preset.with_hotswap(true), id);
    }
}
