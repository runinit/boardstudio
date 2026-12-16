//! Pure projections for Case assembly layer controls.

use boardstudio_model::model::{
    BodyRole, PcbModel, SocketHardwareOwner, decode_socket_spec, parametric_socket_spec_from_path,
};
use boardstudio_web_runtime::model_delivery::ModelDeliveryRows;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayerAvailability {
    Available,
    Pending,
    Unavailable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseAssemblyLayer {
    pub id: String,
    pub label: String,
    pub availability: LayerAvailability,
}

pub fn standard_assembly_layers(
    generated: impl IntoIterator<Item = (String, String)>,
) -> Vec<CaseAssemblyLayer> {
    let mut layers = [
        ("PCB", "PCB"),
        ("Copper", "Copper"),
        ("Mask", "Mask openings"),
        ("Silkscreen", "Silkscreen"),
        ("Models", "Models"),
        ("Keycaps", "Keycaps"),
    ]
    .into_iter()
    .map(|(id, label)| CaseAssemblyLayer {
        id: id.to_owned(),
        label: label.to_owned(),
        availability: LayerAvailability::Available,
    })
    .collect::<Vec<_>>();
    for (id, label) in generated {
        if id != "pcb" && !layers.iter().any(|layer| layer.id == id) {
            let label = if label.is_empty() { id.clone() } else { label };
            layers.push(CaseAssemblyLayer {
                id,
                label,
                availability: LayerAvailability::Available,
            });
        }
    }
    layers
}

/// Keep configured mechanical stack entries visible even when the current CAD
/// result has no corresponding body. Only generated bodies can be toggled.
pub fn assembly_layers_with_stack(
    generated: impl IntoIterator<Item = (String, String)>,
    configured_stack_ids: impl IntoIterator<Item = String>,
) -> Vec<CaseAssemblyLayer> {
    assembly_layers_with_descriptors(
        generated,
        configured_stack_ids.into_iter().map(|id| (id.clone(), id)),
    )
}

/// Keep configured mechanical parts visible even when the current CAD result
/// has no corresponding body, preferring Core-provided descriptor labels.
pub fn assembly_layers_with_descriptors(
    generated: impl IntoIterator<Item = (String, String)>,
    configured: impl IntoIterator<Item = (String, String)>,
) -> Vec<CaseAssemblyLayer> {
    let mut layers = standard_assembly_layers(generated);

    for (id, label) in configured {
        if id == "pcb" || layers.iter().any(|layer| layer.id == id) {
            continue;
        }
        let label = if label.is_empty() { id.clone() } else { label };
        layers.push(CaseAssemblyLayer {
            id,
            label,
            availability: LayerAvailability::Unavailable("Not generated".to_owned()),
        });
    }
    layers
}

/// Distinct default 3D material color for each Case `BodyRole`.
pub fn body_role_color(role: BodyRole) -> &'static str {
    match role {
        BodyRole::Plate => "#6b7b8c",
        BodyRole::TopCase => "#c8cfd6",
        BodyRole::BottomCase => "#9aa4b0",
        BodyRole::MidLayer => "#7d8a97",
        BodyRole::Weight => "#c9a24d",
        BodyRole::SidePanel => "#8b96a3",
        BodyRole::Badge => "#d4af5a",
        BodyRole::PortInsert => "#5c6773",
        BodyRole::Foam => "#3e444c",
        BodyRole::GasketElement => "#d9822b",
        BodyRole::Spacer => "#a8b2bd",
    }
}

pub(crate) fn case_display_selection_id(id: &str, selectable_layers: &[String]) -> Option<String> {
    let id = match id {
        "PCB" => "pcb",
        "Gaskets" => "gaskets",
        id => id,
    };
    selectable_layers
        .iter()
        .any(|selectable| selectable == id)
        .then(|| id.to_owned())
}

pub type CaseComponentLayer = CaseAssemblyLayer;

/// Explosion groups for delivered socket rows, keyed by preview model ID.
///
/// `parts` maps each preview model ID to its board Part
/// (`case_preview::preview_model_part_ids`, which disambiguates mirrored
/// halves sharing a reference by placement). Parametric socket rows with a
/// known part map to a group: PCB strips to `pcb`, MCU pins/carriers to
/// `mcu:<part_id>` so each half's hardware travels with its owning MCU.
/// A part with any emitted socket row is explicitly socketed (legacy,
/// `Direct` and disabled mounts emit no rows), so its rendered source
/// controller models join the same `mcu:<part_id>` group as their mating
/// pins/carriers and separate from the PCB during explosion — including
/// pin-less `DirectSolder` mates, where only PCB rows exist. Foreign and
/// unmapped rows keep no group, preserving their PCB-riding behavior.
pub fn socket_model_explosion_groups(
    models: &[PcbModel],
    parts: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    // Housing and pin spans are footprint-local. A negative housing base
    // or pin start means the assembly is on the opposite face of the PCB.
    // Ignore solder tails, which always extend through the support board.
    let mut socketed = BTreeMap::<&str, bool>::new();
    let mut groups = BTreeMap::new();
    for model in models {
        let Some(part_id) = parts.get(&model.id) else {
            continue;
        };
        let Some(spec) =
            parametric_socket_spec_from_path(&model.path).and_then(|s| decode_socket_spec(s).ok())
        else {
            continue;
        };
        let reversed = socketed.entry(part_id).or_default();
        match spec.owner {
            SocketHardwareOwner::Pcb => {
                *reversed |= spec.quad_spans.iter().any(|(base, _)| *base < -1e-6);
                groups.insert(model.id.clone(), spec.owner.explosion_id(part_id));
            }
            SocketHardwareOwner::Mcu => {
                *reversed |= spec.pin_span.is_some_and(|(start, _)| start < -1e-6);
            }
        }
    }
    for model in models {
        let Some(part_id) = parts.get(&model.id) else {
            continue;
        };
        if let Some(reversed) = socketed.get(part_id.as_str()) {
            groups.entry(model.id.clone()).or_insert_with(|| {
                if *reversed {
                    format!("mcu-reversed:{part_id}")
                } else {
                    SocketHardwareOwner::Mcu.explosion_id(part_id)
                }
            });
        }
    }
    groups
}

/// Socket-aware component layers: parametric rows label with their ownership
/// side and contact count (`U1 · Socket strip ×12 (PCB)`) instead of the raw
/// spec filename. Preview order is preserved exactly like
/// `physical_component_layers`; corrupt specs keep their fallback label.
pub fn socket_component_layers(
    models: &[PcbModel],
    delivery: Option<&ModelDeliveryRows>,
) -> Vec<CaseComponentLayer> {
    let mut rows = physical_component_layers(models, delivery);
    for (row, model) in rows.iter_mut().zip(models.iter()) {
        let Some(spec) = parametric_socket_spec_from_path(&model.path) else {
            continue;
        };
        let Ok(decoded) = decode_socket_spec(spec) else {
            continue;
        };
        let side = match decoded.owner {
            SocketHardwareOwner::Pcb => "PCB",
            SocketHardwareOwner::Mcu => "MCU",
        };
        let kind = match decoded.owner {
            SocketHardwareOwner::Pcb => "Socket strip",
            SocketHardwareOwner::Mcu => "Pins",
        };
        row.label = format!(
            "{} · {kind} ×{} ({side})",
            model.reference,
            decoded.contacts.len(),
        );
    }
    rows
}

/// Project the accepted preview rows into layer controls without changing their
/// order or substituting references/asset paths for renderer model IDs.
pub fn physical_component_layers(
    models: &[PcbModel],
    delivery: Option<&ModelDeliveryRows>,
) -> Vec<CaseComponentLayer> {
    models
        .iter()
        .map(|model| {
            let availability = match delivery {
                Some(rows) if rows.delivered.iter().any(|row| row.id == model.id) => {
                    LayerAvailability::Available
                }
                Some(rows) if rows.pending.iter().any(|id| id == &model.id) => {
                    LayerAvailability::Pending
                }
                Some(_) => LayerAvailability::Unavailable("Model is not available".to_owned()),
                None => LayerAvailability::Pending,
            };
            let filename = model.path.rsplit('/').next().unwrap_or(&model.path);
            CaseComponentLayer {
                id: model.id.clone(),
                label: format!("{} · {filename}", model.reference),
                availability,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use boardstudio_model::model::{Pose2, Side, Vec2, Vec3};
    use boardstudio_web_runtime::model_delivery::{DeliveredModel, ValidatedMesh};
    use std::rc::Rc;

    fn model(id: &str, reference: &str, path: &str) -> PcbModel {
        PcbModel {
            id: id.into(),
            reference: reference.into(),
            path: path.into(),
            pose: Pose2 {
                at: Vec2 { x: 1.0, y: 2.0 },
                rotation: 0.25,
            },
            side: Side::Front,
            offset: Vec3::default(),
            rotation: Vec3::default(),
            scale: Vec3 {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
        }
    }

    #[test]
    fn physical_rows_keep_preview_order_and_exact_model_id_join() {
        let preview_models = vec![
            model("mesh-id-switch", "SW1", "models/switch.step"),
            model("mesh-id-diode", "D1", "models/diode.step"),
        ];
        let delivered = ModelDeliveryRows {
            delivered: vec![DeliveredModel {
                id: "mesh-id-diode".into(),
                mesh: Rc::new(ValidatedMesh {
                    positions: Rc::from([0.0_f32; 9]),
                    normals: Rc::from([0.0_f32; 9]),
                    colors: None,
                    step_bounds: None,
                    vendor_step: None,
                }),
                matrix: None,
            }],
            pending: vec!["mesh-id-switch".into()],
            failures: Vec::new(),
        };

        let rows = physical_component_layers(&preview_models, Some(&delivered));

        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["mesh-id-switch", "mesh-id-diode"]
        );
        assert_eq!(rows[0].label, "SW1 · switch.step");
        assert_eq!(rows[0].availability, LayerAvailability::Pending);
        assert_eq!(rows[1].label, "D1 · diode.step");
        assert_eq!(rows[1].availability, LayerAvailability::Available);
    }

    #[test]
    fn missing_delivery_never_marks_a_preview_model_available() {
        let models = [model("mesh-id", "SW1", "assets/switch.step")];
        let rows = physical_component_layers(&models, None);
        assert_eq!(rows[0].availability, LayerAvailability::Pending);
    }

    use super::*;

    #[test]
    fn assembly_controls_keep_distinct_visibility_ids_and_generated_rows() {
        let layers = standard_assembly_layers([
            ("pcb".into(), "legacy PCB alias".into()),
            ("plate:lower".into(), "Plate".into()),
        ]);
        assert_eq!(layers.len(), 7);
        assert_eq!(layers[0].id, "PCB");
        assert_eq!(layers[1].id, "Copper");
        assert_eq!(layers[2].label, "Mask openings");
        assert_eq!(layers.last().unwrap().id, "plate:lower");
    }

    #[test]
    fn configured_stack_keeps_unmeshed_battery_unavailable_and_generated_plate_available() {
        let layers = assembly_layers_with_stack(
            [("plate".into(), "Plate body".into())],
            ["battery".into(), "plate".into()],
        );

        let battery = layers.iter().find(|layer| layer.id == "battery").unwrap();
        assert_eq!(battery.label, "battery");
        assert_eq!(
            battery.availability,
            LayerAvailability::Unavailable("Not generated".into())
        );
        let plate = layers.iter().find(|layer| layer.id == "plate").unwrap();
        assert_eq!(plate.label, "Plate body");
        assert_eq!(plate.availability, LayerAvailability::Available);
    }

    #[test]
    fn assembly_layers_with_descriptors_prefers_core_labels_and_role_colors_are_distinct() {
        let layers = assembly_layers_with_descriptors(
            [("plate".into(), "Plate".into())],
            [
                ("plate".into(), "Plate".into()),
                ("brass-weight".into(), "Rear Brass Weight".into()),
                ("mid".into(), "".into()),
            ],
        );
        let weight = layers.iter().find(|l| l.id == "brass-weight").unwrap();
        assert_eq!(weight.label, "Rear Brass Weight");
        assert_eq!(
            weight.availability,
            LayerAvailability::Unavailable("Not generated".into())
        );
        let mid = layers.iter().find(|l| l.id == "mid").unwrap();
        assert_eq!(mid.label, "mid");

        let roles = [
            BodyRole::Plate,
            BodyRole::TopCase,
            BodyRole::BottomCase,
            BodyRole::MidLayer,
            BodyRole::Weight,
            BodyRole::SidePanel,
            BodyRole::Badge,
            BodyRole::PortInsert,
            BodyRole::Foam,
            BodyRole::GasketElement,
            BodyRole::Spacer,
        ];
        let colors: std::collections::BTreeSet<&str> =
            roles.into_iter().map(body_role_color).collect();
        assert_eq!(colors.len(), 11);
    }

    #[test]
    fn socket_rows_label_ownership_and_explode_with_their_side() {
        use boardstudio_model::model::{
            DecodedSocketSpec, FEMALE_CONTACT_MM, McuPinPreset, SocketHardwareOwner, Vec2,
        };
        let axis_quad = |min: Vec2, max: Vec2| {
            vec![
                min,
                Vec2 { x: max.x, y: min.y },
                max,
                Vec2 { x: min.x, y: max.y },
            ]
        };
        let quad_spec = |contacts: &[Vec2], quad: Vec<Vec2>, span: (f64, f64)| {
            DecodedSocketSpec {
                owner: SocketHardwareOwner::Pcb,
                pin_style: None,
                quads: vec![quad],
                quad_spans: vec![span],
                contacts: contacts.to_vec(),
                contact_size_mm: FEMALE_CONTACT_MM,
                pin_span: Some((-2.6, 1.0)),
            }
            .encode_spec()
            .expect("pcb socket spec encodes")
        };
        let pin_spec = |contacts: &[Vec2], pin_span: (f64, f64)| {
            DecodedSocketSpec {
                owner: SocketHardwareOwner::Mcu,
                pin_style: Some(McuPinPreset::MachinedRoundPin),
                quads: Vec::new(),
                quad_spans: Vec::new(),
                contacts: contacts.to_vec(),
                contact_size_mm: 0.0,
                pin_span: Some(pin_span),
            }
            .encode_spec()
            .expect("mcu socket spec encodes")
        };
        let contacts = vec![Vec2 { x: -7.62, y: 12.7 }, Vec2 { x: -7.62, y: 10.16 }];
        let quad = axis_quad(Vec2 { x: -8.89, y: 8.89 }, Vec2 { x: -6.35, y: 13.97 });
        let pcb_spec = quad_spec(&contacts, quad, (0.0, 1.8));
        let mcu_spec = pin_spec(&contacts, (0.0, 5.0));
        let models = vec![
            model(
                "U1:0",
                "U1",
                &format!("${{KIPRJMOD}}/models/parametric/{pcb_spec}.stl"),
            ),
            model("U1:1", "U1", &format!("models/parametric/{mcu_spec}.stl")),
            model("SW1:2", "SW1", "models/switch.step"),
        ];
        let parts = BTreeMap::from([
            ("U1:0".into(), "left/U1".into()),
            ("U1:1".into(), "left/U1".into()),
            ("SW1:2".into(), "left/SW1".into()),
        ]);
        let groups = socket_model_explosion_groups(&models, &parts);
        assert_eq!(groups["U1:0"], "pcb");
        assert_eq!(groups["U1:1"], "mcu:left/U1");
        assert!(!groups.contains_key("SW1:2"));

        let rows = socket_component_layers(&models, None);
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["U1:0", "U1:1", "SW1:2"]
        );
        assert_eq!(rows[0].label, "U1 · Socket strip ×2 (PCB)");
        assert_eq!(rows[1].label, "U1 · Pins ×2 (MCU)");
        assert_eq!(rows[2].label, "SW1 · switch.step");
    }

    #[test]
    fn socket_groups_join_source_controllers_with_their_pins_and_leave_decoys_ungrouped() {
        use boardstudio_model::model::{
            DecodedSocketSpec, FEMALE_CONTACT_MM, McuPinPreset, SocketHardwareOwner, Vec2,
        };
        let axis_quad = |min: Vec2, max: Vec2| {
            vec![
                min,
                Vec2 { x: max.x, y: min.y },
                max,
                Vec2 { x: min.x, y: max.y },
            ]
        };
        let quad_spec = |contacts: &[Vec2], quad: Vec<Vec2>, span: (f64, f64)| {
            DecodedSocketSpec {
                owner: SocketHardwareOwner::Pcb,
                pin_style: None,
                quads: vec![quad],
                quad_spans: vec![span],
                contacts: contacts.to_vec(),
                contact_size_mm: FEMALE_CONTACT_MM,
                pin_span: Some((-2.6, 1.0)),
            }
            .encode_spec()
            .expect("pcb socket spec encodes")
        };
        let pin_spec = |contacts: &[Vec2], pin_span: (f64, f64)| {
            DecodedSocketSpec {
                owner: SocketHardwareOwner::Mcu,
                pin_style: Some(McuPinPreset::MachinedRoundPin),
                quads: Vec::new(),
                quad_spans: Vec::new(),
                contacts: contacts.to_vec(),
                contact_size_mm: 0.0,
                pin_span: Some(pin_span),
            }
            .encode_spec()
            .expect("mcu socket spec encodes")
        };
        use std::collections::BTreeMap;
        let contacts = vec![Vec2 { x: -7.62, y: 12.7 }, Vec2 { x: -7.62, y: 10.16 }];
        let quad = axis_quad(Vec2 { x: -8.89, y: 8.89 }, Vec2 { x: -6.35, y: 13.97 });
        let pcb_spec = quad_spec(&contacts, quad, (0.0, 1.8));
        let mcu_spec = pin_spec(&contacts, (0.0, 5.0));
        let pcb_path = format!("${{KIPRJMOD}}/models/parametric/{pcb_spec}.stl");
        let mcu_path = format!("models/parametric/{mcu_spec}.stl");
        // Mirrored halves share the spec (shared mesh buffers on delivery)
        // but map to distinct parts; the B-side rows share their half's part.
        let mut back_mcu = model("mirror-U1:1", "U1", &mcu_path);
        back_mcu.side = Side::Back;
        let mut back_source = model("mirror-U1:source", "U1", "models/mcu.step");
        back_source.side = Side::Back;
        let models = vec![
            model("U1:0", "U1", &pcb_path),
            model("U1:1", "U1", &mcu_path),
            model("mirror-U1:0", "U1", &pcb_path),
            back_mcu,
            model("U1:source", "U1", "models/mcu.step"),
            back_source,
            // Pin-less mate (DirectSolder): only PCB rows exist, yet the
            // controller still separates with its (absent) pins.
            model("U2:0", "U2", &pcb_path),
            model("U2:source", "U2", "models/mcu2.step"),
            // Decoys: a legacy/direct source with no socket rows, and rows
            // the part mapping could not place.
            model("SW1:source", "SW1", "models/switch.step"),
            model("U1:stray", "U1", &mcu_path),
            model("ghost:source", "U9", "models/mcu.step"),
        ];
        let parts = BTreeMap::from([
            ("U1:0".to_owned(), "left/U1".to_owned()),
            ("U1:1".to_owned(), "left/U1".to_owned()),
            ("mirror-U1:0".to_owned(), "mirror/left/U1".to_owned()),
            ("mirror-U1:1".to_owned(), "mirror/left/U1".to_owned()),
            ("U1:source".to_owned(), "left/U1".to_owned()),
            ("mirror-U1:source".to_owned(), "mirror/left/U1".to_owned()),
            ("U2:0".to_owned(), "left/U2".to_owned()),
            ("U2:source".to_owned(), "left/U2".to_owned()),
            ("SW1:source".to_owned(), "left/SW1".to_owned()),
        ]);
        let groups = socket_model_explosion_groups(&models, &parts);
        let mut reversed = models.clone();
        let spec = pin_spec(&contacts, (-6.6, -1.6));
        reversed[1].path = format!("models/parametric/{spec}.stl");
        let reversed = socket_model_explosion_groups(&reversed, &parts);
        assert_eq!(reversed["U1:source"], "mcu-reversed:left/U1");
        assert_eq!(reversed["U1:1"], reversed["U1:source"]);
        assert_eq!(reversed["U1:0"], "pcb");
        assert_eq!(reversed["mirror-U1:source"], "mcu:mirror/left/U1");
        assert_eq!(
            groups,
            BTreeMap::from([
                ("U1:0".to_owned(), "pcb".to_owned()),
                ("U1:1".to_owned(), "mcu:left/U1".to_owned()),
                ("mirror-U1:0".to_owned(), "pcb".to_owned()),
                ("mirror-U1:1".to_owned(), "mcu:mirror/left/U1".to_owned()),
                ("U1:source".to_owned(), "mcu:left/U1".to_owned()),
                (
                    "mirror-U1:source".to_owned(),
                    "mcu:mirror/left/U1".to_owned()
                ),
                ("U2:0".to_owned(), "pcb".to_owned()),
                ("U2:source".to_owned(), "mcu:left/U2".to_owned()),
            ]),
            "PCB rows ride pcb; MCU rows and their socketed source controllers \
             ride their mapped part across halves and sides, even pin-less"
        );
        for decoy in ["SW1:source", "U1:stray", "ghost:source"] {
            assert!(
                !groups.contains_key(decoy),
                "{decoy} keeps no group and rides the PCB as before"
            );
        }
    }

    #[test]
    fn display_selection_normalizes_pcb_and_only_exposes_supported_layers() {
        let selectable = vec!["pcb".to_owned(), "plate".to_owned()];
        assert_eq!(
            case_display_selection_id("PCB", &selectable),
            Some("pcb".into())
        );
        assert_eq!(
            case_display_selection_id("plate", &selectable),
            Some("plate".into())
        );
        assert_eq!(case_display_selection_id("Copper", &selectable), None);
    }
}
