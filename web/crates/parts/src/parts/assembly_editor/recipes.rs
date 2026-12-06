//! Pure saved-assembly and matrix-preset recipes: preset construction,
//! member validation, preview recipes and matrix/board placement snapshots.
//! No editor state lives here; the editor commits these through
//! `Runtime::commit`.
use super::super::catalogue::CatalogEntry;
use boardstudio_model::model::{
    AssemblyDefinition, Asset, Part, PartDefinition, PartOutline, Pose2, ProjectDoc, Side, Vec2,
};
use boardstudio_web_ui_model::assembly_recipes::{
    apply_member_overrides, member_definition, model_only_definition,
};
pub use boardstudio_web_ui_model::assembly_recipes::{matrix_with_assembly, validate_members};

pub(super) fn assembly_preview_recipe(
    assembly: &AssemblyDefinition,
    definitions: &[PartDefinition],
    assets: &[Asset],
) -> Vec<crate::parts_preview::PartsPreviewRecipeMember> {
    assembly
        .members
        .iter()
        .map(|member| {
            let mut definition = member
                .definition_id
                .as_deref()
                .and_then(|id| definitions.iter().find(|definition| definition.id == id))
                .cloned()
                .unwrap_or_else(|| model_only_definition(member));
            apply_member_overrides(&mut definition, member);
            crate::parts_preview::PartsPreviewRecipeMember {
                id: member.id.clone(),
                definition,
                assets: assets.to_vec(),
                at: member.pose.at,
                rotation: member.pose.rotation,
                side: member.side.clone(),
                generator_parameters: member.parameters.clone().unwrap_or_default(),
            }
        })
        .collect()
}

pub use boardstudio_web_ui_model::handoffs::{MatrixPresetId, SwitchOrientation};

#[derive(Clone, Copy)]
pub struct Preset {
    pub id: MatrixPresetId,
    pub name: &'static str,
    pub definition_id: &'static str,
    pub family: &'static str,
    pub hotswap: bool,
    pub led: bool,
}

impl Preset {
    pub fn spec_label(self) -> &'static str {
        match (self.family, self.led) {
            ("mx", true) => "MX · RGB · 14.0 mm",
            ("mx", false) => "MX · 14.0 mm",
            (_, true) => "Choc · RGB · 13.8 mm",
            (_, false) => "Choc · 13.8 mm",
        }
    }

    pub const fn composition_label(self) -> &'static str {
        match (self.hotswap, self.led) {
            (true, true) => "Switch + hotswap + diode + RGB",
            (true, false) => "Switch + hotswap + diode",
            (false, true) => "Switch + diode + RGB",
            (false, false) => "Switch + diode",
        }
    }

    pub fn cutout_label(self) -> &'static str {
        match self.family {
            "mx" => "14.0 × 14.0 mm",
            _ => "13.8 × 13.8 mm",
        }
    }

    pub fn mount_label(self) -> &'static str {
        match self.family {
            "mx" => "MX",
            _ => "Choc V1",
        }
    }

    pub const fn with_hotswap(self, hotswap: bool) -> MatrixPresetId {
        MatrixPresetId::from_flags(!matches!(self.family.as_bytes(), b"mx"), hotswap, self.led)
    }
}

pub fn preset_info(id: MatrixPresetId) -> Preset {
    *preset(id)
}

pub const PRESETS: [Preset; 8] = [
    Preset {
        id: MatrixPresetId::MxSolder,
        name: "MX Solder",
        definition_id: "generator:ceoloide/switch_mx",
        family: "mx",
        hotswap: false,
        led: false,
    },
    Preset {
        id: MatrixPresetId::MxHotswap,
        name: "MX Hotswap",
        definition_id: "generator:ceoloide/switch_mx",
        family: "mx",
        hotswap: true,
        led: false,
    },
    Preset {
        id: MatrixPresetId::ChocSolder,
        name: "Choc V1 Solder",
        definition_id: "generator:ceoloide/switch_choc_v1_v2",
        family: "choc",
        hotswap: false,
        led: false,
    },
    Preset {
        id: MatrixPresetId::ChocHotswap,
        name: "Choc V1 Hotswap",
        definition_id: "generator:ceoloide/switch_choc_v1_v2",
        family: "choc",
        hotswap: true,
        led: false,
    },
    Preset {
        id: MatrixPresetId::MxRgb,
        name: "MX RGB",
        definition_id: "generator:ceoloide/switch_mx",
        family: "mx",
        hotswap: false,
        led: true,
    },
    Preset {
        id: MatrixPresetId::ChocRgb,
        name: "Choc V1 RGB",
        definition_id: "generator:ceoloide/switch_choc_v1_v2",
        family: "choc",
        hotswap: false,
        led: true,
    },
    Preset {
        id: MatrixPresetId::MxHotswapRgb,
        name: "MX Hotswap RGB",
        definition_id: "generator:ceoloide/switch_mx",
        family: "mx",
        hotswap: true,
        led: true,
    },
    Preset {
        id: MatrixPresetId::ChocHotswapRgb,
        name: "Choc V1 Hotswap RGB",
        definition_id: "generator:ceoloide/switch_choc_v1_v2",
        family: "choc",
        hotswap: true,
        led: true,
    },
];

pub fn name(id: MatrixPresetId) -> &'static str {
    preset(id).name
}

fn preset(id: MatrixPresetId) -> &'static Preset {
    let index = match id {
        MatrixPresetId::MxSolder => 0,
        MatrixPresetId::MxHotswap => 1,
        MatrixPresetId::ChocSolder => 2,
        MatrixPresetId::ChocHotswap => 3,
        MatrixPresetId::MxRgb => 4,
        MatrixPresetId::ChocRgb => 5,
        MatrixPresetId::MxHotswapRgb => 6,
        MatrixPresetId::ChocHotswapRgb => 7,
    };
    &PRESETS[index]
}

// `preset` indexes `PRESETS` by position; reordering the array fails the build.
const _: () = assert!(
    matches!(PRESETS[0].id, MatrixPresetId::MxSolder)
        && matches!(PRESETS[1].id, MatrixPresetId::MxHotswap)
        && matches!(PRESETS[2].id, MatrixPresetId::ChocSolder)
        && matches!(PRESETS[3].id, MatrixPresetId::ChocHotswap)
        && matches!(PRESETS[4].id, MatrixPresetId::MxRgb)
        && matches!(PRESETS[5].id, MatrixPresetId::ChocRgb)
        && matches!(PRESETS[6].id, MatrixPresetId::MxHotswapRgb)
        && matches!(PRESETS[7].id, MatrixPresetId::ChocHotswapRgb)
);

pub async fn resolve(
    id: MatrixPresetId,
    entries: &[CatalogEntry],
    reversible: bool,
    orientation: SwitchOrientation,
    preview_definition: Option<PartDefinition>,
) -> Result<Vec<crate::parts_preview::PartsPreviewRecipeMember>, String> {
    let preset = preset(id);
    let mut members = recipe_members(
        preset,
        &|source| {
            entries
                .iter()
                .find(|entry| {
                    entry
                        .definition
                        .generator
                        .as_ref()
                        .is_some_and(|generator| generator.source == source)
                })
                .map(|entry| (*entry.definition).clone())
        },
        reversible,
        orientation,
        preview_definition,
    )?;
    for member in &mut members {
        if let Some(generator) = member.definition.generator.as_mut() {
            generator
                .parameters
                .extend(member.generator_parameters.clone());
        }
        member.definition =
            super::super::catalogue::normalize_generator_definition(member.definition.clone())
                .await?;
    }
    Ok(members)
}

/// Resolve the library recipe used to start a customizable assembly. It uses
/// the same preset member construction as preview, but the reference creates a
/// single-sided assembly from library definitions even in reversible layouts.
pub fn customization_recipe(
    id: MatrixPresetId,
    definitions: &[PartDefinition],
    orientation: SwitchOrientation,
) -> Result<Vec<crate::parts_preview::PartsPreviewRecipeMember>, String> {
    recipe_members(
        preset(id),
        &|source| {
            definitions
                .iter()
                .find(|definition| {
                    definition
                        .generator
                        .as_ref()
                        .is_some_and(|generator| generator.source == source)
                })
                .cloned()
        },
        false,
        orientation,
        None,
    )
}

fn recipe_members(
    preset: &Preset,
    find_definition: &dyn Fn(&str) -> Option<PartDefinition>,
    reversible: bool,
    orientation: SwitchOrientation,
    preview_definition: Option<PartDefinition>,
) -> Result<Vec<crate::parts_preview::PartsPreviewRecipeMember>, String> {
    let main_source = preset
        .definition_id
        .strip_prefix("generator:")
        .unwrap_or(preset.definition_id);
    let main = find_definition(main_source)
        .ok_or_else(|| format!("Missing switch footprint: {main_source}"))?;
    let main = preview_definition
        .filter(|definition| definition.id == main.id)
        .unwrap_or(main);
    let mut members = vec![member(
        "switch",
        &main,
        Vec2 { x: 0.0, y: 0.0 },
        0.0,
        Side::Front,
        switch_parameters(preset, reversible),
    )];
    if let Some(diode) = find_definition("ceoloide/diode_tht_sod123") {
        members.push(member(
            "diode",
            &diode,
            Vec2 { x: 7.4, y: -1.5 },
            90.0,
            Side::Back,
            fixed_parameters(&[
                ("side", serde_json::json!("B")),
                ("reversible", serde_json::json!(reversible)),
                ("include_tht", serde_json::json!(false)),
            ]),
        ));
    }
    if preset.led {
        let led = find_definition("ceoloide/led_sk6812mini-e")
            .ok_or_else(|| "Missing SK6812 MINI-E footprint".to_owned())?;
        members.push(member(
            "led",
            &led,
            Vec2 {
                x: 0.0,
                y: if preset.family == "choc" { -4.7 } else { -4.75 },
            },
            180.0,
            Side::Back,
            fixed_parameters(&[
                ("side", serde_json::json!("B")),
                ("reverse_mount", serde_json::json!(true)),
                ("reversible", serde_json::json!(reversible)),
            ]),
        ));
    }
    for member in &mut members {
        if orientation == SwitchOrientation::North {
            member.at.x = -member.at.x;
            member.at.y = -member.at.y;
            member.rotation = (member.rotation + 180.0) % 360.0;
        }
    }
    Ok(members)
}

fn fixed_parameters(
    values: &[(&str, serde_json::Value)],
) -> std::collections::BTreeMap<String, serde_json::Value> {
    values
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn switch_parameters(
    preset: &Preset,
    reversible: bool,
) -> std::collections::BTreeMap<String, serde_json::Value> {
    let mut parameters = fixed_parameters(&[
        ("hotswap", serde_json::json!(preset.hotswap)),
        ("solder", serde_json::json!(!preset.hotswap)),
        ("reversible", serde_json::json!(reversible)),
        ("side", serde_json::json!("B")),
        ("include_keycap", serde_json::json!(true)),
    ]);
    if preset.family == "choc" {
        parameters.extend(fixed_parameters(&[
            ("choc_v1_support", serde_json::json!(true)),
            ("choc_v2_support", serde_json::json!(false)),
            ("include_choc_v1_led_cutout_marks", serde_json::json!(true)),
        ]));
    }
    parameters
}

fn member(
    id: &str,
    definition: &PartDefinition,
    at: Vec2,
    rotation: f64,
    side: Side,
    generator_parameters: std::collections::BTreeMap<String, serde_json::Value>,
) -> crate::parts_preview::PartsPreviewRecipeMember {
    crate::parts_preview::PartsPreviewRecipeMember {
        id: id.to_owned(),
        definition: definition.clone(),
        assets: Vec::new(),
        at,
        rotation,
        side,
        generator_parameters,
    }
}

/// Snapshot each member's definition so later recipe edits cannot change a placement.
pub(super) fn assembly_placement(
    document: &ProjectDoc,
    assembly: &AssemblyDefinition,
    source_definitions: &[PartDefinition],
    draft_assets: &[Asset],
    origin: Vec2,
    placement_id: &str,
) -> Result<(Vec<PartDefinition>, Vec<Part>), String> {
    if assembly.members.is_empty() {
        return Err("Add at least one component before placing this assembly.".into());
    }
    validate_members(assembly, document, draft_assets)?;
    let mut definitions = Vec::with_capacity(assembly.members.len());
    let mut parts = Vec::with_capacity(assembly.members.len());
    for member in &assembly.members {
        let mut definition = member_definition(member, document, source_definitions, draft_assets)?;
        definition.id = format!("{placement_id}/definition/{}", member.id);
        let visual_only = member.definition_id.is_none();
        parts.push(Part {
            keycap: None,
            outline: visual_only.then_some(PartOutline {
                excluded: true,
                ..Default::default()
            }),
            id: format!("{placement_id}/{}", member.id),
            definition_id: definition.id.clone(),
            reference: format!("{} {}", assembly.name, member.id),
            pose: Pose2 {
                at: Vec2 {
                    x: origin.x + member.pose.at.x,
                    y: origin.y + member.pose.at.y,
                },
                rotation: member.pose.rotation,
            },
            side: member.side.clone(),
            anchor: None,
            locked: None,
            properties: Some(std::collections::BTreeMap::from([(
                "visualOnly".into(),
                serde_json::Value::Bool(visual_only),
            )])),
            generator_parameters: None,
        });
        definitions.push(definition);
    }
    Ok((definitions, parts))
}
