//! Per-key keycap spec resolution: settings inheritance, mount inference,
//! validation and profile geometry.
use super::edits::color_valid;
use super::{binding_legend, finding};
use crate::model::*;
use std::collections::BTreeMap;

/// Board-level inputs shared by every key resolved on one board.
pub(super) struct SpecContext<'a> {
    pub doc: &'a ProjectDoc,
    pub board: &'a Board,
    pub config: &'a KeycapConfiguration,
    pub defaults: &'a KeycapBoardSettings,
    pub bindings: Option<&'a BTreeMap<String, String>>,
}

struct ProfileGeometry {
    pub height: f64,
    pub tilt: f64,
    pub dish_depth: f64,
    pub spherical: bool,
}

/// Resolved per-key choices checked by [`settings_error`].
struct KeyChoice<'a> {
    profile: KeycapProfile,
    mount: KeycapMount,
    inferred: Option<KeycapMount>,
    row: u8,
    size: Vec2,
    color: &'a str,
    legend: &'a str,
}

fn mount_for_family(family: MechanicalSwitchFamily) -> Option<KeycapMount> {
    match family {
        MechanicalSwitchFamily::ChocV1 => Some(KeycapMount::ChocV1),
        MechanicalSwitchFamily::ChocV2 => Some(KeycapMount::ChocV2),
        MechanicalSwitchFamily::Mx => Some(KeycapMount::Mx),
        MechanicalSwitchFamily::GateronLowProfile => None,
    }
}

fn catalog_mount(part: &Part, definition: &PartDefinition) -> Option<KeycapMount> {
    crate::mechanical::generator_switch_family(definition, part.generator_parameters.as_ref())
        .and_then(mount_for_family)
}

/// Resolves one part's keycap. `Ok(None)` skips the part silently; `Err`
/// carries the single finding that rejects it.
pub(super) fn resolve_key_spec(
    ctx: &SpecContext<'_>,
    part: &Part,
) -> Result<Option<KeycapSpec>, Finding> {
    let SpecContext {
        doc,
        board,
        config,
        defaults,
        bindings,
    } = *ctx;
    let Some(def) = doc.definitions.iter().find(|d| d.id == part.definition_id) else {
        return Ok(None);
    };
    let matrix = doc.matrices.iter().find(|m| m.part_ids.contains(&part.id));
    let settings = matrix
        .and_then(|m| config.matrices.get(&m.id))
        .cloned()
        .unwrap_or_default();
    let key = config.keys.get(&part.id).cloned().unwrap_or_default();
    let Some(profile) = key.profile.or(settings.profile) else {
        return Ok(None);
    };
    if def.kind != PartKind::Switch && matrix.is_none() && !config.keys.contains_key(&part.id) {
        return Ok(None);
    }
    let family = def
        .mechanical_profile
        .as_ref()
        .and_then(|p| p.switch_family)
        .or_else(|| {
            doc.mechanical
                .as_ref()
                .and_then(|config| config.profiles.iter().find(|p| p.definition_id == def.id))
                .and_then(|p| p.switch_family)
        });
    let inferred = match family {
        Some(family) => mount_for_family(family),
        None => catalog_mount(part, def),
    };
    if def.kind != PartKind::Switch && inferred.is_none() {
        return Err(finding(
            format!("keycaps/{}/unsupported-input", part.id),
            format!(
                "{}: saved keycap settings are retained, but this input has no verified keycap mount. Choose a suitable knob or qualify its fit before generating a keycap.",
                part.reference
            ),
            vec![part.id.clone()],
            Severity::Warning,
        ));
    }
    let Some(mount) = key.mount.or(settings.mount).or(inferred) else {
        return Err(finding(
            format!("keycaps/{}/socket", part.id),
            "Choose a keycap socket or assign the switch a fit family".into(),
            vec![part.id.clone()],
            Severity::Error,
        ));
    };
    let row = key.row.unwrap_or(
        settings
            .first_row
            .saturating_add(row_from_part_id(&part.id))
            .min(5),
    );
    let size = boardstudio_model::keycaps::keycap_display_size(part, Some(def), key.units);
    let typed = doc
        .keymap
        .as_ref()
        .and_then(|map| map.layers.first())
        .and_then(|layer| layer.bindings.get(&part.id));
    let binding = bindings.and_then(|b| b.get(&part.id)).map(String::as_str);
    let role = boardstudio_model::keycaps::classify_key_role(typed, binding);
    let colors = boardstudio_model::keycaps::resolve_keycap_colors(
        &defaults.color,
        &defaults.legend_color,
        key.color.as_deref(),
        role,
    );
    let legend = key_legend(key.legend.clone(), typed, binding);
    let choice = KeyChoice {
        profile,
        mount,
        inferred,
        row,
        size,
        color: &colors.cap,
        legend: &legend,
    };
    if let Some(message) = settings_error(&choice, &key, &settings) {
        return Err(finding(
            format!("keycaps/{}/settings", part.id),
            message.into(),
            vec![part.id.clone()],
            Severity::Error,
        ));
    }
    let ProfileGeometry {
        height,
        tilt,
        dish_depth,
        spherical,
    } = profile_geometry(profile, row);
    let (socket_depth, base, travel) = mount_metrics(mount);
    if height - dish_depth - settings.wall_thickness < socket_depth + 0.2 {
        return Err(finding(
            format!("keycaps/{}/roof", part.id),
            "Keycap roof is too low for the socket; reduce wall thickness".into(),
            vec![part.id.clone()],
            Severity::Error,
        ));
    }
    Ok(Some(KeycapSpec {
        id: part.id.clone(),
        reference: part.reference.clone(),
        profile,
        mount,
        row,
        size,
        top_size: Vec2 {
            x: size.x - 5.0,
            y: size.y - 5.0,
        },
        height,
        tilt,
        dish_depth,
        spherical,
        wall_thickness: settings.wall_thickness,
        // Ticket 12: keycaps render half-frame parts at their evaluated
        // board pose, keeping upright orientation on North-facing switches.
        pose: {
            let mut pose = crate::matrix::layout::evaluated_part_pose(doc, part);
            pose.rotation -= crate::matrix::evaluation::part_orientation_offset(doc, &part.id);
            pose
        },
        side: part.side.clone(),
        z: if part.side == Side::Front {
            board.thickness + base
        } else {
            -base
        },
        travel,
        legend,
        color: colors.cap,
        legend_color: colors.legend,
    }))
}

/// Zero-based matrix row parsed from an `r{row}c{col}` id segment, capped at 4.
fn row_from_part_id(id: &str) -> u8 {
    id.split('/')
        .find_map(|s| {
            s.strip_prefix('r')
                .and_then(|s| s.split('c').next())
                .and_then(|s| s.parse::<u32>().ok())
        })
        .unwrap_or(0)
        .min(4) as u8
}

/// An explicit legend wins; otherwise the first keymap layer's typed binding,
/// then the hardware binding string.
fn key_legend(
    explicit: Option<String>,
    typed: Option<&KeyBinding>,
    binding: Option<&str>,
) -> String {
    explicit.unwrap_or_else(|| {
        if let Some(typed) = typed {
            return match typed {
                KeyBinding::KeyPress { keycode } | KeyBinding::StickyKey { keycode } => {
                    binding_legend(&format!("&kp {keycode}"))
                }
                KeyBinding::ModTap { tap, .. } | KeyBinding::LayerTap { tap, .. } => {
                    binding_legend(&format!("&kp {tap}"))
                }
                _ => String::new(),
            };
        }
        binding.map(binding_legend).unwrap_or_default()
    })
}

/// The first failing settings check, in user-facing priority order.
fn settings_error(
    choice: &KeyChoice<'_>,
    key: &KeycapKeySettings,
    settings: &KeycapMatrixSettings,
) -> Option<&'static str> {
    let KeyChoice {
        profile,
        mount,
        inferred,
        row,
        size,
        color,
        legend,
    } = *choice;
    if inferred.is_some_and(|inferred| mount != inferred) {
        Some("Keycap socket does not match the switch family")
    } else if !(1..=5).contains(&row) || !(1..=5).contains(&settings.first_row) {
        Some("Keycap row must be 1–5")
    } else if !settings.wall_thickness.is_finite()
        || !(0.8..=2.0).contains(&settings.wall_thickness)
    {
        Some("Keycap wall thickness must be 0.8–2 mm")
    } else if key
        .units
        .is_some_and(|u| !u.x.is_finite() || !u.y.is_finite() || u.x <= 0.0 || u.y <= 0.0)
        || !size.x.is_finite()
        || !size.y.is_finite()
        || !(12.0..=150.0).contains(&size.x)
        || !(12.0..=150.0).contains(&size.y)
    {
        Some("Keycap dimensions must be 12–150 mm")
    } else if !color_valid(color) {
        Some("Keycap color must be #RRGGBB")
    } else if legend.chars().count() > 12 || legend.chars().any(|c| c.is_control()) {
        Some("Keycap legends must contain at most 12 printable characters")
    } else if profile == KeycapProfile::Choc
        && !matches!(mount, KeycapMount::ChocV1 | KeycapMount::ChocV2)
    {
        Some("The low Choc profile requires a Choc switch")
    } else {
        None
    }
}

fn profile_geometry(profile: KeycapProfile, row: u8) -> ProfileGeometry {
    let sculpt = f64::from(row.abs_diff(3));
    let row_angle = f64::from(row) - 3.0;
    let (height, tilt, dish_depth, spherical) = match profile {
        KeycapProfile::Cherry => (8.0 + sculpt * 0.7, row_angle * 3.0, 0.55, false),
        KeycapProfile::Oem => (10.0 + sculpt * 0.8, row_angle * 4.0, 0.65, false),
        KeycapProfile::Dcs => (8.5 + sculpt * 0.6, row_angle * 3.5, 0.6, false),
        KeycapProfile::Dsa => (7.5, 0.0, 0.65, true),
        KeycapProfile::Sa => (12.0 + sculpt, row_angle * 4.0, 0.7, true),
        KeycapProfile::HiPro => (13.0 + sculpt, row_angle * 4.0, 0.7, true),
        KeycapProfile::G20 => (6.5, 0.0, 0.0, false),
        KeycapProfile::Choc => (4.2, 0.0, 0.4, true),
    };
    ProfileGeometry {
        height,
        tilt,
        dish_depth,
        spherical,
    }
}

/// `(socket_depth, base, travel)` for a stem mount.
fn mount_metrics(mount: KeycapMount) -> (f64, f64, f64) {
    let socket_depth = if matches!(mount, KeycapMount::ChocV1 | KeycapMount::ChocV2) {
        2.3
    } else {
        3.6
    };
    let (base, travel) = match mount {
        KeycapMount::Mx => (8.4, 4.0),
        KeycapMount::ChocV1 => (4.0, 3.0),
        KeycapMount::ChocV2 => (5.0, 3.0),
        KeycapMount::Alps => (8.0, 3.5),
    };
    (socket_depth, base, travel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn north_facing_preset_key_keeps_upright_keycap_pose() {
        let matrix: Matrix = serde_json::from_value(serde_json::json!({
            "id": "left-main",
            "rows": 1,
            "columns": 1,
            "pitch": { "x": 19.05, "y": 19.05 },
            "origin": { "x": 0.0, "y": 0.0 },
            "rotation": 15.0,
            "definitionId": "switch_mx",
            "partIds": ["matrix/left-main/r0c0"],
            "boardId": "b1",
            "cells": [{
                "deleted": false,
                "row": 0,
                "column": 0,
                "enabled": true,
                "rotation": 180.0,
                "variant": "preset/mx-hotswap-rgb/north"
            }]
        }))
        .unwrap();
        let part: Part = serde_json::from_value(serde_json::json!({
            "id": "matrix/left-main/r0c0",
            "definitionId": "switch_mx",
            "reference": "SW1",
            "pose": { "at": { "x": 0.0, "y": 0.0 }, "rotation": 195.0 },
            "side": "front"
        }))
        .unwrap();
        let def: PartDefinition = serde_json::from_value(serde_json::json!({
            "id": "switch_mx",
            "name": "MX Switch",
            "kind": "switch",
            "courtyard": [],
            "pads": []
        }))
        .unwrap();
        let board: Board = serde_json::from_value(serde_json::json!({
            "id": "b1",
            "name": "Board",
            "thickness": 1.6,
            "outlineIds": [],
            "partIds": ["matrix/left-main/r0c0"],
            "netIds": [],
            "traces": [],
            "vias": []
        }))
        .unwrap();
        let mut doc = ProjectDoc::empty("test", "Test");
        doc.definitions.push(def);
        doc.matrices.push(matrix);
        doc.parts.push(part.clone());
        doc.boards.push(board.clone());
        let config: KeycapConfiguration = serde_json::from_value(serde_json::json!({
            "matrices": {
                "left-main": { "profile": "cherry", "mount": "mx" }
            }
        }))
        .unwrap();
        let defaults = KeycapBoardSettings::default();
        let ctx = SpecContext {
            doc: &doc,
            board: &board,
            config: &config,
            defaults: &defaults,
            bindings: None,
        };
        let spec = resolve_key_spec(&ctx, &part).unwrap().unwrap();
        assert!(
            (spec.pose.rotation - 15.0).abs() < 1e-6,
            "keycap should stay at layout angle 15°, got {}",
            spec.pose.rotation
        );
    }
}
