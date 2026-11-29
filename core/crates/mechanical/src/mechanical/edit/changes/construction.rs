//! Case-body construction, battery, process and profile-engagement changes.
use super::*;
use crate::mechanical::material_is_valid;

/// Applies one change in this domain, or `None` when another domain owns it.
pub(super) fn try_apply(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    document: &ProjectDoc,
    board_id: &str,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::SetBatteryEnabled(enabled) => {
            if document
                .hardware
                .as_ref()
                .is_some_and(|hardware| hardware.transport == HardwareTransport::Wireless)
            {
                return Err(
                    "Wireless battery envelopes are managed by the wireless configuration.".into(),
                );
            }
            if *enabled {
                if configuration.battery.is_some() {
                    return Err("A battery envelope is already configured.".into());
                }
                configuration.battery = Some(MechanicalBattery {
                    cable_width: Some(2.0),
                    size: Vec3 {
                        x: 30.0,
                        y: 20.0,
                        z: 6.0,
                    },
                    at: Vec2 { x: 0.0, y: 0.0 },
                    cable_exit: Vec2 { x: 0.0, y: 0.0 },
                });
            } else {
                if configuration.battery.is_none() {
                    return Err("There is no battery envelope to remove.".into());
                }
                configuration.battery = None;
            }
        }
        MechanicalChange::SetMethod(method) => configuration.method = method.clone(),
        MechanicalChange::SetBottomStyle(style) => {
            configuration.bottom_style = Some(style.clone());
        }
        MechanicalChange::SetMiddleFrame(enabled) => {
            configuration.middle_frame = Some(*enabled);
        }
        MechanicalChange::SetIntegratedPlateFrame(enabled) => {
            configuration.integrated_plate_frame = *enabled;
        }
        MechanicalChange::SetArchitecture(architecture) => {
            if let Some(arch) = architecture {
                validate_architecture(arch)?;
            }
            configuration.architecture = architecture.clone();
        }
        MechanicalChange::SetAttachments(attachments) => {
            validate_attachments(attachments)?;
            configuration.attachments = attachments.clone();
        }
        MechanicalChange::SetExteriorProfile(profile) => {
            validate_exterior_profile(profile)?;
            configuration.exterior_profile = profile.clone();
        }
        MechanicalChange::SetDimension { field, value } => {
            if matches!(
                *field,
                MechanicalDimension::GasketSupportLength | MechanicalDimension::GasketSupportWidth
            ) {
                return Err(
                    "Gasket support dimensions require a current support selection.".into(),
                );
            }
            if matches!(
                *field,
                MechanicalDimension::OpeningBottomZ
                    | MechanicalDimension::OpeningHeight
                    | MechanicalDimension::OpeningPointX
                    | MechanicalDimension::OpeningPointY
            ) {
                return Err(
                    "Opening dimensions require a current access opening selection.".into(),
                );
            }
            validate_dimension(*field, *value)?;
            set_dimension(configuration, *field, *value)?;
        }
        MechanicalChange::AddProcessOverride { part_id } => {
            if !is_process_target(part_id) {
                return Err("The selected Case part is no longer available.".into());
            }
            if configuration
                .part_processes
                .iter()
                .flatten()
                .any(|process| process.part_id == *part_id)
            {
                return Err("A process override already exists for this part.".into());
            }
            let thickness = process_default_thickness(configuration, part_id);
            let method = if part_id.ends_with("foam") {
                PlateMethod::CutSheet
            } else {
                configuration.method.clone()
            };
            configuration
                .part_processes
                .get_or_insert_with(Vec::new)
                .push(crate::mechanical::default_layer_process(
                    part_id, method, thickness,
                ));
            changed.push(part_id.clone());
        }
        MechanicalChange::RemoveProcessOverride { part_id } => {
            let processes = configuration.part_processes.as_mut().ok_or_else(|| {
                "The selected process override is no longer available.".to_owned()
            })?;
            let previous_len = processes.len();
            processes.retain(|process| process.part_id != *part_id);
            if processes.len() == previous_len {
                return Err("The selected process override is no longer available.".into());
            }
            changed.push(part_id.clone());
        }
        MechanicalChange::SetProcessMethod { part_id, method } => {
            if !is_process_target(part_id) || part_id.ends_with("foam") {
                return Err("The selected process method is not available.".into());
            }
            if part_id == "plate" {
                configuration.method = method.clone();
            } else {
                let process = process_mut(configuration, part_id)?;
                let previous_method = process.method.clone();
                process.method = method.clone();
                if previous_method != *method
                    && !material_is_valid(part_id, method, &process.material)
                {
                    process.material = crate::mechanical::default_material(part_id, method).into();
                }
            }
            changed.push(part_id.clone());
        }
        MechanicalChange::SetProcessMaterial { part_id, material } => {
            let process = process_mut(configuration, part_id)?;
            if !material_is_valid(part_id, &process.method, material) {
                return Err("The selected material is not available for this process.".into());
            }
            process.material = material.clone();
            let selected = ManufacturingProcessProfile::from_material(&process.method, material);
            let default = ManufacturingProcessProfile::from_material(
                &process.method,
                crate::mechanical::default_material(part_id, &process.method),
            );
            if process.profile.is_some() || selected != default {
                process.profile = selected;
            }
            changed.push(part_id.clone());
        }
        MechanicalChange::SetManufacturingPreset { part_id, profile } => {
            if !is_process_target(part_id) || part_id.ends_with("foam") {
                return Err(
                    "The selected manufacturing preset is not available for this part.".into(),
                );
            }
            let method = profile.method();
            let thickness = process_default_thickness(configuration, part_id);
            let processes = configuration.part_processes.get_or_insert_with(Vec::new);
            let existing = processes.iter().find(|process| process.part_id == *part_id);
            let thickness = existing.map_or(thickness, |process| process.thickness);
            let material = existing
                .filter(|process| {
                    ManufacturingProcessProfile::from_material(&method, &process.material)
                        == Some(*profile)
                })
                .map_or_else(
                    || profile.material_options()[0].into(),
                    |process| process.material.clone(),
                );
            upsert_item(
                processes,
                MechanicalPartProcess {
                    part_id: part_id.clone(),
                    method: method.clone(),
                    material,
                    thickness,
                    constraints_version: crate::mechanical::dfm::JLC_VERSION.into(),
                    profile: Some(*profile),
                },
                |process| &process.part_id,
            );
            if part_id == "plate" {
                configuration.method = method;
            }
            changed.push(part_id.clone());
        }
        MechanicalChange::SetAutoPortEnabled { part_id, enabled } => {
            if !crate::mechanical::auto_port_candidates(document, board_id)
                .any(|(part, _)| part.id == *part_id)
            {
                return Err("The selected automatic port is no longer available.".into());
            }
            let disabled = &mut configuration.disabled_auto_ports;
            if *enabled {
                disabled.retain(|id| id != part_id);
            } else if !disabled.contains(part_id) {
                disabled.push(part_id.clone());
                disabled.sort();
            }
        }
        MechanicalChange::SetProcessThickness { part_id, thickness } => {
            if !is_process_target(part_id) {
                return Err("The selected Case part is no longer available.".into());
            }
            if !crate::mechanical::rules::has_configurable_process_thickness(part_id) {
                return Err(
                    "This part's thickness is derived from the resolved assembly envelope.".into(),
                );
            }
            let min = if part_id.ends_with("foam") { 0.0 } else { 0.1 };
            if !thickness.is_finite() || *thickness < min {
                return Err(if min == 0.0 {
                    "Foam thickness must be finite and nonnegative.".into()
                } else {
                    "Finished thickness must be at least 0.1 mm.".into()
                });
            }
            match part_id.as_str() {
                "plate" => configuration.plate_thickness = *thickness,
                "plate-foam" => configuration.plate_foam_thickness = *thickness,
                "bottom-foam" => configuration.bottom_foam_thickness = *thickness,
                "bottom" => configuration.bottom_thickness = *thickness,
                _ => process_mut(configuration, part_id)?.thickness = *thickness,
            }
            changed.push(part_id.clone());
        }
        MechanicalChange::SetStabilizerKind(stabilizer) => {
            if !stabilizer_target_exists(document, configuration, board_id, &stabilizer.part_id) {
                return Err("The selected wide key no longer needs a stabilizer.".into());
            }
            let values = configuration.stabilizers.get_or_insert_with(Vec::new);
            upsert_item(values, stabilizer.clone(), |entry| &entry.part_id);
            changed.push(stabilizer.part_id.clone());
        }
        _ => return Ok(None),
    };
    Ok(Some(()))
}

fn require_finite_nonnegative(value: f64, label: &str) -> Result<(), String> {
    if !value.is_finite() || value < 0.0 {
        return Err(format!("{label} must be finite and nonnegative."));
    }
    Ok(())
}

fn require_finite_positive(value: f64, label: &str) -> Result<(), String> {
    if !value.is_finite() || value <= 0.0 {
        return Err(format!("{label} must be finite and positive."));
    }
    Ok(())
}

fn require_finite_vec2(value: Vec2, label: &str) -> Result<(), String> {
    if !value.x.is_finite() || !value.y.is_finite() {
        return Err(format!("{label} coordinates must be finite."));
    }
    Ok(())
}

fn validate_two_piece(spec: &TwoPieceSpec) -> Result<(), String> {
    require_finite_nonnegative(spec.bezel_top_height, "Bezel top height")?;
    require_finite_nonnegative(spec.bezel_margin, "Bezel margin")?;
    if let Some(z) = spec.parting_seam_z
        && !z.is_finite()
    {
        return Err("Parting seam Z must be finite.".into());
    }
    if let Some(lip) = &spec.lip {
        require_finite_positive(lip.width, "Alignment lip width")?;
        require_finite_positive(lip.height, "Alignment lip height")?;
        require_finite_nonnegative(lip.radial_clearance, "Alignment lip radial clearance")?;
        require_finite_nonnegative(lip.vertical_clearance, "Alignment lip vertical clearance")?;
    }
    if let Some(blocker) = &spec.blocker {
        require_finite_nonnegative(blocker.gap_mm, "Blocker gap")?;
        for region in &blocker.blocked_regions {
            if region.len() < 3 {
                return Err("Blocker regions must have at least 3 vertices.".into());
            }
            for point in region {
                require_finite_vec2(*point, "Blocker region")?;
            }
        }
    }
    Ok(())
}

fn validate_architecture(architecture: &EnclosureArchitecture) -> Result<(), String> {
    match architecture {
        EnclosureArchitecture::Tray | EnclosureArchitecture::Rigid { .. } => Ok(()),
        EnclosureArchitecture::TopMount { two_piece }
        | EnclosureArchitecture::BottomMount { two_piece }
        | EnclosureArchitecture::IntegratedPlate { two_piece }
        | EnclosureArchitecture::TwoPiece { spec: two_piece } => validate_two_piece(two_piece),
        EnclosureArchitecture::Gasket { two_piece, .. } => {
            if let Some(spec) = two_piece {
                validate_two_piece(spec)?;
            }
            Ok(())
        }
        EnclosureArchitecture::Sandwich { layers } => {
            if layers.is_empty() {
                return Err("Sandwich architecture requires at least one stack layer.".into());
            }
            let mut ids = std::collections::BTreeSet::new();
            for layer in layers {
                if layer.id.trim().is_empty() {
                    return Err("Sandwich stack layer id must not be empty.".into());
                }
                if !ids.insert(layer.id.as_str()) {
                    return Err(format!("Duplicate sandwich stack layer id {:?}.", layer.id));
                }
                require_finite_positive(layer.thickness, "Sandwich stack layer thickness")?;
                if let Some(inset) = layer.inset {
                    require_finite_nonnegative(inset, "Sandwich stack layer inset")?;
                }
            }
            Ok(())
        }
    }
}

fn validate_attachments(attachments: &ModularAttachments) -> Result<(), String> {
    let mut weight_ids = std::collections::BTreeSet::new();
    for weight in &attachments.weights {
        if weight.id.trim().is_empty() || !weight_ids.insert(weight.id.as_str()) {
            return Err("Weight bay ids must be non-empty and unique.".into());
        }
        require_finite_positive(weight.width, "Weight width")?;
        require_finite_positive(weight.depth, "Weight depth")?;
        require_finite_positive(weight.thickness, "Weight thickness")?;
        require_finite_vec2(weight.offset, "Weight offset")?;
    }
    let mut badge_ids = std::collections::BTreeSet::new();
    for badge in &attachments.badges {
        if badge.id.trim().is_empty() || !badge_ids.insert(badge.id.as_str()) {
            return Err("Badge ids must be non-empty and unique.".into());
        }
        require_finite_positive(badge.width, "Badge width")?;
        require_finite_positive(badge.height, "Badge height")?;
        require_finite_positive(badge.thickness, "Badge thickness")?;
        require_finite_vec2(badge.offset, "Badge offset")?;
    }
    if let Some(db) = &attachments.daughterboard {
        if db.id.trim().is_empty() {
            return Err("Daughterboard id must not be empty.".into());
        }
        require_finite_positive(db.width, "Daughterboard width")?;
        require_finite_positive(db.depth, "Daughterboard depth")?;
        require_finite_positive(db.thickness, "Daughterboard thickness")?;
        require_finite_vec2(db.offset, "Daughterboard offset")?;
    }
    let mut insert_ids = std::collections::BTreeSet::new();
    for insert in &attachments.port_inserts {
        if insert.id.trim().is_empty() || !insert_ids.insert(insert.id.as_str()) {
            return Err("Port insert ids must be non-empty and unique.".into());
        }
        if insert.port_id.trim().is_empty() {
            return Err("Port insert port_id must not be empty.".into());
        }
        require_finite_positive(insert.width, "Port insert width")?;
        require_finite_positive(insert.height, "Port insert height")?;
        require_finite_positive(insert.depth, "Port insert depth")?;
    }
    let mut panel_ids = std::collections::BTreeSet::new();
    for panel in &attachments.side_panels {
        if panel.id.trim().is_empty() || !panel_ids.insert(panel.id.as_str()) {
            return Err("Side panel ids must be non-empty and unique.".into());
        }
        require_finite_positive(panel.thickness, "Side panel thickness")?;
        require_finite_nonnegative(panel.inset, "Side panel inset")?;
    }
    Ok(())
}

fn validate_exterior_profile(profile: &ExteriorProfileSpec) -> Result<(), String> {
    if !profile.typing_angle_deg.is_finite()
        || profile.typing_angle_deg < 0.0
        || profile.typing_angle_deg > 25.0
    {
        return Err("Typing angle must be between 0 and 25 degrees.".into());
    }
    if let Some(chin) = profile.front_chin_height_mm {
        require_finite_positive(chin, "Front chin height")?;
    }
    require_finite_nonnegative(profile.top_chamfer_mm, "Top chamfer")?;
    require_finite_nonnegative(profile.bottom_chamfer_mm, "Bottom chamfer")?;
    if let Some(lip) = &profile.cherry_lip {
        require_finite_positive(lip.height_mm, "Cherry lip height")?;
        require_finite_positive(lip.depth_mm, "Cherry lip depth")?;
        if !lip.angle_deg.is_finite() || lip.angle_deg <= 0.0 || lip.angle_deg >= 90.0 {
            return Err("Cherry lip angle must be strictly between 0 and 90 degrees.".into());
        }
    }
    Ok(())
}
