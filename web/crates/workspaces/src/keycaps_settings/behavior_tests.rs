use super::{
    editors::{mount_str, parse_mount, parse_profile, profile_str},
    palette::{build_palette_swatches, decode_custom_palettes, encode_custom_palettes},
    *,
};
use crate::runtime::Runtime;
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_model::{
    keycaps::{COLORWAY_PRESETS, STUDIO_DEFAULT},
    model::{KeycapMount, Vec2},
};
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::dom;
use dioxus::prelude::*;
use dioxus_core::{AttributeValue, Mutation};
use std::{cell::RefCell, rc::Rc};

#[test]
fn profile_and_mount_choices_round_trip_and_unknown_values_clear_the_setting() {
    for profile in [
        KeycapProfile::Cherry,
        KeycapProfile::Oem,
        KeycapProfile::Dcs,
        KeycapProfile::Dsa,
        KeycapProfile::Sa,
        KeycapProfile::HiPro,
        KeycapProfile::G20,
        KeycapProfile::Choc,
    ] {
        let text = profile_str(Some(profile));
        assert_eq!(parse_profile(&text), Some(profile), "{text}");
    }
    for mount in [
        KeycapMount::Mx,
        KeycapMount::ChocV1,
        KeycapMount::ChocV2,
        KeycapMount::Alps,
    ] {
        let text = mount_str(Some(mount));
        assert_eq!(parse_mount(&text), Some(mount), "{text}");
    }
    assert_eq!(profile_str(None), "");
    assert_eq!(mount_str(None), "");
    assert_eq!(parse_profile(""), None);
    assert_eq!(parse_mount("vulcan"), None);
}

#[test]
fn palette_swatches_deduplicate_and_include_cap_and_legend() {
    let botanical = COLORWAY_PRESETS
        .iter()
        .find(|preset| preset.name == "Botanical Teal")
        .expect("botanical preset");
    let swatches = build_palette_swatches(botanical.cap, botanical.legend, &botanical.chips);
    let hexes: Vec<&str> = swatches.iter().map(|(hex, _)| hex.as_str()).collect();
    assert_eq!(
        hexes,
        vec!["#397568", "#599184", "#d8e4df", "#1e2a28", "#f5f7f6"]
    );
}

#[test]
fn custom_palettes_round_trip_and_reject_invalid_entries() {
    let valid = CustomColorwayPalette {
        id: "custom-1".to_owned(),
        name: "Ocean".to_owned(),
        cap: "#112233".to_owned(),
        legend: "#ddeeff".to_owned(),
        chips: [
            "#112233".to_owned(),
            "#224466".to_owned(),
            "#3388aa".to_owned(),
            "#ddeeff".to_owned(),
        ],
    };
    let encoded = encode_custom_palettes(std::slice::from_ref(&valid));
    assert_eq!(decode_custom_palettes(&encoded), vec![valid]);

    let malformed = serde_json::json!([
        { "id": "", "name": "Bad", "cap": "#112233", "legend": "#ffffff", "chips": ["#112233", "#223344", "#334455", "#ffffff"] },
        { "id": "c2", "name": "   ", "cap": "#112233", "legend": "#ffffff", "chips": ["#112233", "#223344", "#334455", "#ffffff"] },
        { "id": "c3", "name": "BadHex", "cap": "red", "legend": "#ffffff", "chips": ["#112233", "#223344", "#334455", "#ffffff"] },
        { "id": "c4", "name": "Upper", "cap": "#AABBCC", "legend": "#DDEEFF", "chips": ["#AABBCC", "#112233", "#445566", "#DDEEFF"] }
    ])
    .to_string();
    let decoded = decode_custom_palettes(&malformed);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].id, "c4");
    assert_eq!(decoded[0].cap, "#aabbcc");
    assert_eq!(decoded[0].legend, "#ddeeff");
}

#[test]
fn controller_persists_custom_palettes_and_preserves_active_swatches_during_single_color_edits() {
    dom::storage_set(CUSTOM_PALETTES_STORAGE_KEY, "[]");

    thread_local! {
        static CTRL: RefCell<Option<ColorwayPaletteController>> = const { RefCell::new(None) };
    }
    fn probe() -> Element {
        let ctrl = use_colorway_palette_controller();
        CTRL.set(Some(ctrl));
        rsx! {}
    }

    let mut dom = VirtualDom::new(probe);
    dom.rebuild_in_place();
    let mut ctrl = CTRL.take().expect("controller");

    // Default board colors match Studio Default.
    let default_settings = KeycapBoardSettings::default();
    let resolved = ctrl.resolve("b1", &default_settings);
    assert_eq!(resolved.name, STUDIO_DEFAULT.name);
    assert!(!resolved.is_custom);

    // Selecting Graphite Lab then tweaking cap color keeps Graphite Lab swatches active.
    let graphite = &COLORWAY_PRESETS[0];
    let graphite_settings = KeycapBoardSettings {
        color: graphite.cap.to_owned(),
        legend_color: graphite.legend.to_owned(),
        ..Default::default()
    };
    let resolved = ctrl.resolve("b1", &graphite_settings);
    assert_eq!(resolved.name, graphite.name);

    let tweaked_cap = KeycapBoardSettings {
        color: "#8e5aa5".to_owned(),
        legend_color: graphite.legend.to_owned(),
        ..Default::default()
    };
    let resolved = ctrl.resolve("b1", &tweaked_cap);
    assert_eq!(resolved.name, graphite.name);
    assert!(resolved.swatches.iter().any(|(hex, _)| hex == "#252a32"));

    // Invalid custom palette is rejected.
    assert!(
        ctrl.add_custom_palette(
            "b1",
            "   ".to_owned(),
            [
                "#111111".to_owned(),
                "#222222".to_owned(),
                "#333333".to_owned(),
                "#eeeeee".to_owned(),
            ],
        )
        .is_none()
    );

    // Valid custom palette is persisted and reloadable.
    let created = ctrl
        .add_custom_palette(
            "b1",
            "Sunset".to_owned(),
            [
                "#ff6b4a".to_owned(),
                "#ffd166".to_owned(),
                "#26547c".to_owned(),
                "#fffcf9".to_owned(),
            ],
        )
        .expect("saved");
    let custom_settings = KeycapBoardSettings {
        color: created.cap.clone(),
        legend_color: created.legend.clone(),
        ..Default::default()
    };
    let resolved = ctrl.resolve("b1", &custom_settings);
    assert_eq!(resolved.name, "Sunset");
    assert!(resolved.is_custom);
    assert_eq!(load_custom_palettes(), vec![created.clone()]);

    ctrl.remove_custom_palette(&created.id);
    assert!(load_custom_palettes().is_empty());
}

fn collect_text_and_attrs(dom: &VirtualDom, edits: &[Mutation]) -> (Vec<String>, Vec<String>) {
    fn walk_template(
        node: &dioxus_core::TemplateNode,
        texts: &mut Vec<String>,
        labels: &mut Vec<String>,
    ) {
        match node {
            dioxus_core::TemplateNode::Text { text } => texts.push((*text).to_owned()),
            dioxus_core::TemplateNode::Element {
                attrs, children, ..
            } => {
                for attr in *attrs {
                    if let dioxus_core::TemplateAttribute::Static {
                        name: "aria-label",
                        value,
                        ..
                    } = attr
                    {
                        labels.push((*value).to_owned());
                    }
                }
                for child in *children {
                    walk_template(child, texts, labels);
                }
            }
            _ => {}
        }
    }
    fn walk_vnode(vnode: &dioxus_core::VNode, texts: &mut Vec<String>, labels: &mut Vec<String>) {
        for root in vnode.template.roots {
            walk_template(root, texts, labels);
        }
        for dyn_node in &vnode.dynamic_nodes {
            if let dioxus_core::DynamicNode::Fragment(children) = dyn_node {
                for child in children {
                    walk_vnode(child, texts, labels);
                }
            }
        }
    }
    let mut texts = Vec::new();
    let mut labels = Vec::new();
    for id in 0..128 {
        if let Some(vnode) = dom.get_scope(ScopeId(id)).and_then(|s| s.try_root_node()) {
            walk_vnode(vnode, &mut texts, &mut labels);
        }
    }
    for edit in edits {
        match edit {
            Mutation::CreateTextNode { value, .. } | Mutation::SetText { value, .. } => {
                texts.push(value.clone())
            }
            Mutation::SetAttribute {
                name: "aria-label",
                value: AttributeValue::Text(value),
                ..
            } => labels.push(value.clone()),
            _ => {}
        }
    }
    (texts, labels)
}

#[test]
fn board_and_selected_key_editors_use_color_swatch_picker_and_offer_add_palette() {
    dom::storage_set(CUSTOM_PALETTES_STORAGE_KEY, "[]");
    let mut doc = ProjectDoc::empty("doc-1", "Test");
    let board_id = "b1".to_owned();
    doc.boards.push(boardstudio_model::model::Board {
        id: board_id.clone(),
        name: "Main".into(),
        outline_ids: vec![],
        part_ids: vec!["k1".into()],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    let runtime = Runtime::new().expect("runtime");
    let _ = runtime.open_project(doc);
    let scope = runtime.scope().expect("scope");
    let token = runtime.model().accepted.expect("accepted").token;

    #[derive(Clone)]
    struct RuntimeProp(Rc<Runtime>);
    impl PartialEq for RuntimeProp {
        fn eq(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.0, &other.0)
        }
    }

    #[component]
    fn Fixture(runtime: RuntimeProp, scope: Scope, token: SnapshotToken) -> Element {
        let workspace = use_signal(|| Workspace::Keycaps);
        let palettes = use_colorway_palette_controller();
        let actions = use_keycaps_settings_actions(
            runtime.0,
            Some(KeycapsEditSource {
                scope: scope.clone(),
                token,
                revision: 0,
            }),
            workspace,
        )
        .expect("actions");
        let settings = KeycapBoardSettings::default();
        let active_palette = palettes.resolve(&scope.board_id, &settings);
        let selected = SelectedKeySettings {
            key: KeycapsKey {
                id: Rc::from("k1"),
                reference: Rc::from("SW1"),
                pose: boardstudio_model::model::Pose2 {
                    at: Vec2 { x: 0.0, y: 0.0 },
                    rotation: 0.0,
                },
                size: Vec2 { x: 18.0, y: 18.0 },
                color: Rc::from("#e8e4dc"),
                legend_color: Rc::from("#202630"),
                legend: Rc::from("A"),
                legend_source: crate::keycaps_scene::LegendSource::Binding,
                binding_label: Rc::from("A"),
                search_text: "sw1 a".into(),
            },
            settings: KeycapKeySettings::default(),
            board_color: settings.color.clone(),
        };
        rsx! {
            KeycapsBoardSettingsEditor {
                settings,
                actions: actions.clone(),
                palettes,
                active_palette: active_palette.clone(),
            }
            KeycapsSettingsEditor {
                selected,
                actions,
                palette_swatches: active_palette.swatches,
            }
        }
    }

    let mut dom = VirtualDom::new_with_props(
        Fixture,
        FixtureProps {
            runtime: RuntimeProp(runtime),
            scope,
            token,
        },
    );
    let edits = dom.rebuild_to_vec().edits;
    let (texts, labels) = collect_text_and_attrs(&dom, &edits);
    assert!(texts.contains(&"+ Add palette".to_owned()));
    assert!(texts.contains(&"Board cap color".to_owned()));
    assert!(texts.contains(&"Legend color".to_owned()));
    assert!(texts.contains(&"Cap color".to_owned()));
    assert!(labels.contains(&"Colorway presets".to_owned()));
    assert!(labels.contains(&"Board keycap color".to_owned()));
    assert!(labels.contains(&"Board legend color".to_owned()));
    assert!(labels.contains(&"Custom board cap color".to_owned()));
    assert!(labels.contains(&"Custom board legend color".to_owned()));
    assert!(labels.contains(&"Keycap color for SW1".to_owned()));
    assert!(labels.contains(&"Custom cap color for SW1".to_owned()));
    assert!(!texts.iter().any(|t| t.starts_with("Pick a key")));
}
