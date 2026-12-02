use super::*;
use boardstudio_model::model::{BATTERY_PRESETS, Vec3};

#[component]
pub(super) fn DiagnosticsSection(
    findings: Rc<[Finding]>,
    quick_fixes: Rc<[DfmQuickFix]>,
    unsaved_pcb_holes: bool,
    hole_loaded: bool,
    editable: bool,
    send: Sender,
    on_show_finding: EventHandler<String>,
) -> Element {
    let (dfm_findings, other_findings): (Vec<_>, Vec<_>) = findings
        .iter()
        .cloned()
        .partition(|finding| finding.id.starts_with("mechanical:dfm:"));
    rsx! {
        section { class: "od-panel-section", "aria-label": "Mechanical diagnostics",
            if findings.is_empty() {
                DisclosureCard {
                    title: "Mechanical diagnostics".to_owned(),
                    Callout { "No current mechanical findings." }
                }
            } else {
                SectionHeading {
                    title: "Mechanical diagnostics".to_owned(),
                    badge: findings.len().to_string(),
                }
                {finding_list(&other_findings, on_show_finding, false)}
                if unsaved_pcb_holes {
                    Button { variant: ButtonVariant::Secondary, disabled: !editable || !hole_loaded,
                        onclick: move |_| send.send(MechanicalSettingsPatch::InitializeClosures), "Save mounting holes to PCB" }
                }
                if !dfm_findings.is_empty() {
                    ManufacturingFindings { findings: dfm_findings, quick_fixes: quick_fixes, editable, send, on_show_finding }
                }
            }
        }
    }
}

#[component]
pub(super) fn ConstructionSection(
    config: Rc<MechanicalConfiguration>,
    source: Source,
    owner: ScopedOwner,
    resolution_settled: bool,
    show_secondary: bool,
    hole: Option<Rc<PartDefinition>>,
    extract_profile: Option<MechanicalProfileExtractionPort>,
    banner: Element,
    editable: bool,
    send: Sender,
) -> Element {
    rsx! {
        section { class: "od-panel-section", "aria-label": "Construction",
            SectionHeading { title: "Construction".to_owned() }
            {banner}
            if source.mechanical_state == MechanicalState::Auto {
                Callout { "Auto-generated defaults · edits save to project" }
            }
            Fields { editable,
                SelectField::<PlateMethod> { label: "Plate method", value: config.method.clone(), options: method_options(), on_commit: move |v| send.send(MechanicalSettingsPatch::SetMethod(v)) }
                SelectField::<MechanicalMount> { label: "Mount style", value: config.mount.clone(), options: mount_options(), on_commit: move |v| send.send(MechanicalSettingsPatch::SetMount(v)) }
                SelectField::<MechanicalBottomStyle> { label: "Bottom construction", value: config.bottom_style.clone().unwrap_or(MechanicalBottomStyle::Shell), disabled: config.mount == MechanicalMount::Gasket,
                    options: vec![(MechanicalBottomStyle::Shell, "Tray shell".into()), (MechanicalBottomStyle::Sheet, "Flat sheet".into())],
                    on_commit: move |v| send.send(MechanicalSettingsPatch::SetBottomStyle(v)) }
                if config.bottom_style == Some(MechanicalBottomStyle::Sheet) {
                    ToggleField { label: "Add middle frame", checked: config.middle_frame.unwrap_or(false), on_commit: move |v| send.send(MechanicalSettingsPatch::SetMiddleFrame(v)) }
                }
                ToggleField { label: "Integrate plate frame into case", checked: config.integrated_plate_frame,
                    disabled_reason: (config.mount == MechanicalMount::Gasket).then(|| "Not available for a gasket mount.".to_owned()),
                    on_commit: move |v| send.send(MechanicalSettingsPatch::SetIntegratedPlateFrame(v)) }
                architecture::ArchitectureSection { architecture: config.architecture.clone(), tray_profile: config.tray_profile, tray_rim_height: config.tray_rim_height, send, hydrated: show_secondary }
            }
            DisclosureCard {
                title: "Linked halves".to_owned(),
                default_open: false,
                finding_key: "pair".to_owned(),
                LinkedHalvesBody { owner: owner.clone(), ready: resolution_settled, hole, editable, send }
            }
            DisclosureCard {
                title: "Switch fit profiles".to_owned(),
                default_open: false,
                finding_key: "profile".to_owned(),
                LazyProfileSection { owner, config: config.clone(), extract: extract_profile, editable, send }
            }
            if show_secondary {
                attachments::AttachmentsSection {
                    attachments: config.attachments.clone(),
                    port_options: attachment_port_options(
                        &source.auto_ports,
                        config.attachments.daughterboard.as_ref().map(|spec| spec.id.as_str()),
                    ),
                    editable,
                    send,
                }
                exterior_profile::ExteriorProfileSection {
                    profile: config.exterior_profile.clone(),
                    editable,
                    send,
                }
                if !source.part_mounting.is_empty() {
                    part_mounting::PartMountingSection {
                        rows: source.part_mounting.clone(),
                        editable,
                        send,
                    }
                }
            }

        }
    }
}

#[component]
fn LazyProfileSection(
    owner: ScopedOwner,
    config: Rc<MechanicalConfiguration>,
    extract: Option<MechanicalProfileExtractionPort>,
    editable: bool,
    send: Sender,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let store = use_app_store();
    let (profiles, targets) = use_memo(use_reactive((&owner, &config), move |(owner, config)| {
        let Some(accepted) = runtime
            .with_model(|model| model.accepted.clone())
            .filter(|accepted| owner.is_current(runtime.scope().as_ref(), Some(accepted), None))
        else {
            return (
                Rc::<[MechanicalProfileChoice]>::from([]),
                Rc::<[MechanicalProfileTargetChoice]>::from([]),
            );
        };
        let resolved = store.resolved_document_or(&accepted);
        let profiles = captured_case_inputs_cached(&accepted, &owner.scope)
            .ok()
            .map_or_else(Vec::new, |captured| profile_choices(&captured.0, &config));
        let targets = profile_targets(&resolved, &owner.scope.board_id, Some(&config));
        (Rc::from(profiles), Rc::from(targets))
    }))();
    rsx! {
        ProfileSection {
            profiles,
            targets,
            extract,
            plate_thickness: config.plate_thickness,
            plate_to_pcb: config.plate_to_pcb,
            editable,
            send,
        }
    }
}

#[component]
pub(super) fn LazyManufacturingSection(
    owner: ScopedOwner,
    config: Rc<MechanicalConfiguration>,
    assembly: Option<Rc<MechanicalAssembly>>,
    editable: bool,
    send: Sender,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let store = use_app_store();
    let (targets, stabilizers) = use_memo(use_reactive(
        (&owner, &config, &assembly),
        move |(owner, config, assembly)| {
            let Some(accepted) =
                runtime
                    .with_model(|model| model.accepted.clone())
                    .filter(|accepted| {
                        owner.is_current(runtime.scope().as_ref(), Some(accepted), None)
                    })
            else {
                return (
                    Rc::<[MechanicalProcessTarget]>::from([]),
                    Rc::<[MechanicalStabilizerFit]>::from([]),
                );
            };
            let resolved = store.resolved_document_or(&accepted);
            let targets = process_targets(&config, assembly.as_deref());
            let stabilizers = stabilizer_fits(&resolved, &config);
            (Rc::from(targets), Rc::from(stabilizers))
        },
    ))();
    rsx! {
        ManufacturingSection { targets, stabilizers, editable, send }
    }
}

#[component]
fn LinkedHalvesBody(
    owner: ScopedOwner,
    ready: bool,
    hole: Option<Rc<PartDefinition>>,
    editable: bool,
    send: Sender,
) -> Element {
    let runtime = use_app_store().runtime();
    let pair_owner = (ready && owner.scope.instance_id.is_some()).then_some(owner.clone());
    let features = use_memo(use_reactive((&pair_owner,), {
        let runtime = runtime.clone();
        move |(owner,)| {
            let owner = owner?;
            let accepted = runtime.model().accepted?;
            if !owner.is_current(runtime.scope().as_ref(), Some(&accepted), None) {
                return None;
            }
            let projection = pair_projection_cached(&accepted, &owner.scope)?;
            Some(Rc::<[MechanicalPairFeatureRow]>::from(projection.features))
        }
    }))();
    let link_owner = pair_owner.filter(|_| features.is_none());
    let links = use_memo(use_reactive((&link_owner, &hole), move |(owner, hole)| {
        let owner = owner?;
        let accepted = runtime.model().accepted?;
        if !owner.is_current(runtime.scope().as_ref(), Some(&accepted), None) {
            return None;
        }
        let options = Rc::<[MechanicalPairLinkOption]>::from(pair_link_options_cached(
            &accepted,
            &owner.scope,
            hole.as_deref(),
        ));
        let port = MechanicalPairProjectionPort(Rc::new(move |change| {
            link_preview(
                &accepted.document,
                &accepted.scene.board_contours,
                change,
                hole.as_deref(),
            )
        }));
        Some((options, port))
    }))();
    let scope = &owner.scope;
    rsx! {
        if let Some(rows) = features.clone().filter(|rows| !rows.is_empty()) {
            PairRowControls { key: "{scope.session_epoch.0}:{scope.board_id}:{scope.instance_id:?}", features: rows, editable, send }
        } else if let Some((options, port)) = links.clone().filter(|(options, _)| !options.is_empty()) {
            PairLinkControls { key: "{scope.session_epoch.0}:{scope.board_id}:{scope.instance_id:?}", options, editable, port: Some(port), snapshot: owner.token.0, send }
        } else if scope.instance_id.is_none() || features.is_some() || links.is_some() {
            p { class: "od-hint", "This half has no mirror pair or link candidates." }
        } else {
            p { role: "status", "Loading linked halves." }
        }
    }
}

#[component]
pub(super) fn DimensionsSection(
    config: Rc<MechanicalConfiguration>,
    editable: bool,
    send: Sender,
) -> Element {
    rsx! {
        section { class: "od-panel-section", "aria-label": "Dimensions & clearances",
            SectionHeading { title: "Dimensions & clearances".to_owned() }
            Fields { editable,
                div { class: "od-field-row",
                    {dimension("Plate thickness", MechanicalDimension::PlateThickness, config.plate_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::PlateThickness, value }))}
                    {dimension("Wall thickness", MechanicalDimension::WallThickness, config.wall_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::WallThickness, value }))}
                }
                div { class: "od-field-row",
                    {dimension("Clearance", MechanicalDimension::Clearance, config.clearance, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::Clearance, value }))}
                    {dimension("Bottom thickness", MechanicalDimension::BottomThickness, config.bottom_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::BottomThickness, value }))}
                }
                DisclosureCard {
                    title: "Foam, PCB & opening allowances".to_owned(),
                    default_open: false,
                    FoamAllowancesBody { config: config.clone(), send }
                }
            }
        }
    }
}

#[component]
pub(super) fn OpeningsHardwareSection(
    config: Rc<MechanicalConfiguration>,
    auto_ports: Rc<[AutoPortRow]>,
    mechanical_state: MechanicalState,
    hole_loaded: bool,
    closure_init_available: bool,
    suggested: Rc<[Mount]>,
    suggested_suspension_mounts: Rc<[Mount]>,
    gasket_supports: Rc<[MechanicalGasketSupportRow]>,
    fit_parts: Rc<[MechanicalFitPart]>,
    fit_parts_resolved: bool,
    hardware_mounts: Rc<[MechanicalMountChoice]>,
    on_select_layer: EventHandler<String>,
    wireless_battery: Option<String>,
    editable: bool,
    send: Sender,
) -> Element {
    let openings = config.openings.as_deref().unwrap_or_default();
    rsx! {
        section { class: "od-panel-section", "aria-label": "Openings & hardware",
            SectionHeading { title: "Openings & hardware".to_owned() }
            DisclosureCard {
                title: "Battery".to_owned(),
                badge: config.battery.is_some().then(|| "Enabled".to_owned()),
                default_open: false,
                finding_key: "battery".to_owned(),
                BatteryBody { config: config.clone(), wireless_battery, editable, send }
            }
            DisclosureCard {
                title: "Case openings".to_owned(),
                badge: (!openings.is_empty()).then(|| openings.len().to_string()),
                default_open: false,
                finding_key: "opening".to_owned(),
                CaseOpeningsBody { config: config.clone(), auto_ports, editable, send }
            }
            if config.mount != MechanicalMount::Gasket {
                MountSection {
                    collection: MechanicalMountCollection::Suspension,
                    label: "Suspension mounts",
                    mounts: if config.mounts.is_empty()
                        && mechanical_state == MechanicalState::Auto
                    {
                        suggested_suspension_mounts.to_vec()
                    } else {
                        config.mounts.clone()
                    },
                    allow_add: true,
                    editable,
                    send,
                }
            }
            if closure_init_available {
                Button { variant: ButtonVariant::Secondary, disabled: !editable || !hole_loaded,
                    onclick: move |_| send.send(MechanicalSettingsPatch::InitializeClosures), "Save automatic closure locations" }
            }
            MountSection { collection: MechanicalMountCollection::Closure, label: "Closure screws", mounts: config.closure_mounts.clone().unwrap_or_default(), allow_add: config.internal_gasket.is_none(), editable, send }
            DisclosureCard {
                title: "Suggested mount locations".to_owned(),
                badge: (!suggested.is_empty()).then(|| suggested.len().to_string()),
                default_open: false,
                SuggestedMountsBody { suggested, internal_gasket: config.internal_gasket.is_some(), editable, send }
            }
            if config.mount == MechanicalMount::Gasket && config.internal_gasket.is_some() {
                DisclosureCard {
                    title: "Gasket supports".to_owned(),
                    badge: gasket_supports.len().to_string(),
                    default_open: false,
                    GasketSupportsBody { gasket_supports, on_select_layer, editable, send }
                }
            }
            if let Some(internal) = config.internal_gasket.as_ref() {
                ClosureHardwareSection { hardware: internal.hardware.clone(), editable, send }
            }
            HardwareAndFitsSection {
                configuration: config.clone(),
                fit_parts: fit_parts,
                fit_parts_resolved: fit_parts_resolved,
                hardware_mounts: hardware_mounts,
                editable,
                send,
            }
        }
    }
}

#[component]
fn FoamAllowancesBody(config: Rc<MechanicalConfiguration>, send: Sender) -> Element {
    let plate_gap = config.plate_to_pcb;
    let plate_foam_on = config.plate_foam_thickness > 0.0;
    let bottom_foam_on = config.bottom_foam_thickness > 0.0;
    rsx! {
        {
            let is_sandwich = matches!(
                config.architecture,
                Some(boardstudio_model::model::EnclosureArchitecture::Sandwich { .. })
            );
            let is_plateless = matches!(
                config.architecture,
                Some(boardstudio_model::model::EnclosureArchitecture::Gasket {
                    plate_mode: boardstudio_model::model::PlateMode::Plateless,
                    ..
                })
            );
            let plate_foam_disabled_reason = if is_sandwich {
                Some("Foam layers are not generated for stacked sandwich cases.".to_owned())
            } else if is_plateless {
                Some("Plate foam is omitted in plateless builds.".to_owned())
            } else {
                None
            };
            let bottom_foam_disabled_reason = is_sandwich
                .then(|| "Foam layers are not generated for stacked sandwich cases.".to_owned());
            rsx! {
                ToggleField {
                    label: "Plate foam",
                    checked: plate_foam_on && plate_foam_disabled_reason.is_none(),
                    disabled_reason: plate_foam_disabled_reason.clone(),
                    on_commit: move |enabled| send.send(plate_foam_toggle_patch(enabled, plate_gap))
                }
                if plate_foam_on && plate_foam_disabled_reason.is_none() {
                    {dimension("Plate foam thickness", MechanicalDimension::PlateFoamThickness, config.plate_foam_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::PlateFoamThickness, value }))}
                }
                ToggleField {
                    label: "Bottom foam",
                    checked: bottom_foam_on && bottom_foam_disabled_reason.is_none(),
                    disabled_reason: bottom_foam_disabled_reason.clone(),
                    on_commit: move |enabled| send.send(bottom_foam_toggle_patch(enabled))
                }
                if bottom_foam_on && bottom_foam_disabled_reason.is_none() {
                    {dimension("Bottom foam thickness", MechanicalDimension::BottomFoamThickness, config.bottom_foam_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::BottomFoamThickness, value }))}
                }
            }
        }
        div { class: "od-field-row",
            {dimension("PCB thickness", MechanicalDimension::PcbThickness, config.pcb_thickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::PcbThickness, value }))}
            {dimension("Opening allowance", MechanicalDimension::OpeningAllowance, config.opening_allowance.unwrap_or(0.0), move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::OpeningAllowance, value }))}
        }
    }
}

/// Custom first, then each preset as "503450 · 1000 mAh (5.0 × 34 × 50 mm)".
fn battery_size_options() -> Vec<(Option<String>, String)> {
    std::iter::once((None, "Custom".to_owned()))
        .chain(BATTERY_PRESETS.iter().map(|preset| {
            let Vec3 { x, y, z } = preset.size;
            (
                Some(preset.id.to_owned()),
                format!(
                    "{} · {} mAh ({z:.1} × {y} × {x} mm)",
                    preset.id, preset.capacity_mah
                ),
            )
        }))
        .collect()
}

#[component]
fn BatteryBody(
    config: Rc<MechanicalConfiguration>,
    wireless_battery: Option<String>,
    editable: bool,
    send: Sender,
) -> Element {
    rsx! {
        Fields { editable,
            ToggleField { label: "Include a battery envelope", checked: config.battery.is_some(), disabled_reason: wireless_battery, on_commit: move |v| send.send(MechanicalSettingsPatch::SetBatteryEnabled(v)) }
            if let Some(battery) = config.battery.clone() {
                SelectField::<Option<String>> { label: "Battery size", value: battery.preset.clone(), options: battery_size_options(),
                    on_commit: move |v| send.send(MechanicalSettingsPatch::SetBatteryPreset(v)) }
                Button { variant: ButtonVariant::Secondary, onclick: move |_| send.send(MechanicalSettingsPatch::AutoPlaceBattery), "Auto-place" }
                for (label, field, value) in [
                    ("Width", MechanicalDimension::BatteryWidth, battery.size.x),
                    ("Depth", MechanicalDimension::BatteryDepth, battery.size.y),
                    ("Height", MechanicalDimension::BatteryHeight, battery.size.z),
                    ("Cable width", MechanicalDimension::BatteryCableWidth, battery.cable_width.unwrap_or(2.0)),
                    ("Position X", MechanicalDimension::BatteryPositionX, battery.at.x),
                    ("Position Y", MechanicalDimension::BatteryPositionY, battery.at.y),
                    ("Cable exit X", MechanicalDimension::BatteryCableExitX, battery.cable_exit.x),
                    ("Cable exit Y", MechanicalDimension::BatteryCableExitY, battery.cable_exit.y),
                ] {
                    {dimension(label, field, value, move |value| send.send(MechanicalSettingsPatch::SetDimension { field, value }))}
                }
            }
        }
    }
}

#[component]
fn CaseOpeningsBody(
    config: Rc<MechanicalConfiguration>,
    auto_ports: Rc<[AutoPortRow]>,
    editable: bool,
    send: Sender,
) -> Element {
    let openings = config.openings.as_deref().unwrap_or_default();
    rsx! {
        Fields { editable,
            if !auto_ports.is_empty() {
                h4 { "Automatic port openings" }
                p { class: "od-hint", "Enabled openings are generated where the port can reach the case wall with clearance." }
                for port in auto_ports.iter().cloned() {
                    ToggleField { key: "{port.part_id}", label: port.label, checked: port.enabled,
                        on_commit: move |enabled| send.send(MechanicalSettingsPatch::SetAutoPortEnabled { part_id: port.part_id.clone(), enabled }) }
                }
            }
            Button { variant: ButtonVariant::Secondary, onclick: move |_| send.send(MechanicalSettingsPatch::AddOpening), "Add volume" }
            for (index, opening) in openings.iter().enumerate() {
                fieldset { key: "{opening.id}", class: "grid gap-2 rounded-md border border-border p-2.5",
                    legend { "Volume {index + 1}" }
                    for (label, field, value) in [("Bottom Z", MechanicalDimension::OpeningBottomZ, opening.z), ("Height", MechanicalDimension::OpeningHeight, opening.height)] {
                        {dimension(label, field, value, { let id = opening.id.clone(); move |value| send.send(MechanicalSettingsPatch::SetOpeningDimension { opening_id: id.clone(), vertex_id: None, field, value }) })}
                    }
                    for (point, vertex) in opening.vertices.iter().cloned().enumerate() {
                        div { key: "{vertex.id}", class: "grid gap-1",
                            span { "Vertex {point + 1}" }
                            for (label, field, value) in [("X", MechanicalDimension::OpeningPointX, vertex.point.x), ("Y", MechanicalDimension::OpeningPointY, vertex.point.y)] {
                                {dimension(label, field, value, { let (id, vertex_id) = (opening.id.clone(), vertex.id.clone()); move |value| send.send(MechanicalSettingsPatch::SetOpeningDimension { opening_id: id.clone(), vertex_id: Some(vertex_id.clone()), field, value }) })}
                            }
                            Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, disabled: opening.vertices.len() <= 3, aria_label: "Remove access opening {index + 1} vertex {point + 1}",
                                onclick: { let (id, vertex_id) = (opening.id.clone(), vertex.id.clone()); move |_| send.send(MechanicalSettingsPatch::RemoveOpeningVertex { opening_id: id.clone(), vertex_id: vertex_id.clone() }) }, "Remove vertex" }
                        }
                    }
                    if opening.vertices.len() < 3 { Alert { variant: AlertVariant::Destructive, "An opening footprint needs at least three vertices." } }
                    Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Add vertex to volume {index + 1}",
                        onclick: { let id = opening.id.clone(); move |_| send.send(MechanicalSettingsPatch::AddOpeningVertex { opening_id: id.clone() }) }, "Add vertex" }
                    Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Remove volume {index + 1}",
                        onclick: { let id = opening.id.clone(); move |_| send.send(MechanicalSettingsPatch::RemoveOpening { opening_id: id.clone() }) }, "Remove" }
                }
            }
        }
    }
}

#[component]
fn SuggestedMountsBody(
    suggested: Rc<[Mount]>,
    internal_gasket: bool,
    editable: bool,
    send: Sender,
) -> Element {
    rsx! {
        Fields { editable,
            if suggested.is_empty() {
                p { class: "od-hint", "Resolve the current geometry to see clearance-tested mounting locations." }
            } else {
                for (index, mount) in suggested.iter().enumerate() { span { key: "{mount.id}", class: "text-xs tabular-nums", "{index + 1}: X {mount.at.x:.1}, Y {mount.at.y:.1} mm" } }
                if internal_gasket {
                    Button { variant: ButtonVariant::Secondary, onclick: { let mounts = suggested.to_vec(); move |_| send.send(MechanicalSettingsPatch::AdoptClosurePositions(mounts.clone())) }, "Adopt closure positions" }
                } else {
                    Button { variant: ButtonVariant::Secondary, onclick: { let mounts = suggested.to_vec(); move |_| send.send(MechanicalSettingsPatch::SetMountCollection { collection: MechanicalMountCollection::Suspension, mounts: mounts.clone() }) }, "Adopt suggested mounts" }
                    Button { variant: ButtonVariant::Secondary, onclick: { let mounts = suggested.to_vec(); move |_| send.send(MechanicalSettingsPatch::AddSuggestedClosureMounts(mounts.clone())) }, "Add suggested closure screws" }
                }
            }
        }
    }
}

#[component]
fn GasketSupportsBody(
    gasket_supports: Rc<[MechanicalGasketSupportRow]>,
    on_select_layer: EventHandler<String>,
    editable: bool,
    send: Sender,
) -> Element {
    rsx! {
        Fields { editable,
            Button { variant: ButtonVariant::Secondary, onclick: move |_| send.send(MechanicalSettingsPatch::ResetGasketPlacement), "Reset gasket placement" }
            p { class: "od-hint", "Reset releases manually positioned supports. Closure positions stay fixed." }
            for (index, support) in gasket_supports.iter().enumerate() {
                Button { key: "{support.id}", variant: ButtonVariant::Ghost, class: "justify-start",
                    onclick: { let layer = format!("gasket:{}:lower", support.id); move |_| on_select_layer.call(layer.clone()) }, "Gasket {index + 1}" }
            }
        }
    }
}

#[component]
pub(super) fn ManufacturingFindings(
    findings: Vec<Finding>,
    quick_fixes: Rc<[DfmQuickFix]>,
    editable: bool,
    send: Sender,
    on_show_finding: EventHandler<String>,
) -> Element {
    rsx! {
        InspectorSection { title: "Manufacturing DFM", default_open: true, badge: findings.len().to_string(),
            for finding in findings {
                div { key: "{finding.id}", class: "grid gap-1",
                    FindingCard {
                        title: format!("{:?}", finding.severity),
                        message: finding.message.clone(),
                        is_error: finding.severity == Severity::Error,
                    }
                    for fix in dfm_quick_fixes_for_finding(&quick_fixes, &finding.id) {
                        Button { variant: ButtonVariant::Secondary, size: ButtonSize::Sm, disabled: !editable,
                            onclick: { let (field, value) = (fix.field, fix.value); move |_| send.send(MechanicalSettingsPatch::SetDimension { field, value }) },
                            "{fix.label}" }
                    }
                    Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm,
                        onclick: move |_| on_show_finding.call(finding.id.clone()), "Show affected layer" }
                }
            }
        }
    }
}

#[component]
fn MountSection(
    collection: MechanicalMountCollection,
    label: &'static str,
    mounts: Vec<Mount>,
    allow_add: bool,
    editable: bool,
    send: Sender,
) -> Element {
    rsx! {
        InspectorSection { title: label, default_open: false, badge: mounts.len().to_string(),
            Fields { editable,
                if mounts.is_empty() { Callout { "No {label.to_lowercase()} configured." } }
                for (index, mount) in mounts.into_iter().enumerate() {
                    fieldset { key: "{mount.id}", class: "grid gap-2 rounded-md border border-border p-2.5",
                        legend { "{mount_label(&mount.kind)} {index + 1}" }
                        SelectField::<MountKind> { label: "Mount type", value: mount.kind.clone(),
                            options: vec![(MountKind::Hole, "Hole".into()), (MountKind::Boss, "Boss".into())],
                            on_commit: { let id = mount.id.clone(); move |kind| send.send(MechanicalSettingsPatch::SetMountKind { collection, mount_id: id.clone(), kind }) } }
                        for (label, field, value, show) in [
                            ("Position X", MechanicalDimension::MountPositionX, mount.at.x, true),
                            ("Position Y", MechanicalDimension::MountPositionY, mount.at.y, true),
                            ("Hole diameter", MechanicalDimension::MountHoleDiameter, mount.hole_diameter, true),
                            ("Boss diameter", MechanicalDimension::MountBossDiameter, mount.boss_diameter.unwrap_or(5.0), true),
                            ("Boss height", MechanicalDimension::MountBossHeight, mount.height.unwrap_or(5.0), mount.kind == MountKind::Boss),
                        ] {
                            if show { {dimension(label, field, value, { let id = mount.id.clone(); move |value| send.send(MechanicalSettingsPatch::SetMountDimension { collection, mount_id: id.clone(), field, value }) })} }
                        }
                        Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Remove mount {index + 1}",
                            onclick: { let id = mount.id.clone(); move |_| send.send(MechanicalSettingsPatch::RemoveMount { collection, mount_id: id.clone() }) }, "Remove" }
                    }
                }
                if allow_add { Button { variant: ButtonVariant::Secondary, onclick: move |_| send.send(MechanicalSettingsPatch::AddMount { collection }), "Add {label.trim_end_matches('s').to_lowercase()}" } }
            }
        }
    }
}
