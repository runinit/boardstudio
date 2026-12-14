use super::visual_cards::{
    CaseSectionDiagram, CaseSectionPreview, VisualChoice, VisualChoicePicker,
};
use super::*;
use crate::mechanical_rules::{BATTERY_ANGLE, COORDINATE, POSITIVE, SIZE, dimension_range};
use crate::parametric_preview::CaseParametricPreviewController;
use boardstudio_core_mechanical::mechanical::change::{
    BatteryChange, GasketSupportChange, MountChange, OpeningChange, PartMountingChange,
};
use boardstudio_model::model::{
    BATTERY_PRESETS, BatteryPlacement, CaseClosureSpec, ClosureMount, EnclosureArchitecture, Vec3,
};
use boardstudio_web_runtime::MechanicalPreviewPatch;

type SizeAxis = fn(&mut Vec3) -> &mut f64;
const SIZE_X: SizeAxis = |size| &mut size.x;
const SIZE_Y: SizeAxis = |size| &mut size.y;
const SIZE_Z: SizeAxis = |size| &mut size.z;

/// Hardware Placement review panel; bound to the scoped placement-draft controller in Pass XD.
#[path = "hardware_placement.rs"]
#[allow(
    dead_code,
    reason = "bound to the scoped placement-draft controller in Pass XD"
)]
pub(crate) mod hardware_placement;

#[component]
pub(crate) fn DiagnosticsSection(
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
                PanelAccordion {
                    title: "Mechanical diagnostics".to_owned(),
                    default_open: false,
                    lazy: true,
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
    banner: Element,
    show_secondary: bool,
    editable: bool,
    send: Sender,
) -> Element {
    let summary = architecture::construction_summary(&config);
    rsx! {
        {banner}
        PanelAccordion {
            title: "Construction".to_owned(),
            summary,
            default_open: true,
            if source.mechanical_state == MechanicalState::Auto {
                p { class: "od-hint", "Automatic defaults. Any edit saves them to the project." }
            }
            Fields { editable,
                architecture::ConstructionEditor {
                    config: config.clone(),
                    send,
                    compact: false,
                    hydrated: show_secondary,
                    editable,
                    mounts: source.part_mounting.clone(),
                    switch_access_mm: source.switch_access_mm,
                }
            }
            if source.mechanical_state == MechanicalState::Authored {
                ResetToDefaultsAction { editable, send }
            }
        }
    }
}

/// Top-of-panel recipe card: cross-section, construction name, the key
/// sub-choice (gasket carrier/style or process), and the resolved case height.
#[component]
pub(super) fn CaseBuildSummary(
    config: Rc<MechanicalConfiguration>,
    case_height: Option<f64>,
) -> Element {
    let process = super::visual_cards::visual_choice_label(&PROCESS_CARDS, &config.method)
        .unwrap_or("Default process");
    let detail = match &config.architecture {
        EnclosureArchitecture::Gasket { carrier, style, .. } => {
            format!(
                "{} · {process}",
                super::gasket::gasket_summary(*carrier, *style)
            )
        }
        _ => process.to_owned(),
    };
    let extra = case_height.map(|height| {
        if let Some(limit) = config
            .exterior_profile
            .max_height_mm
            .filter(|limit| limit.is_finite() && *limit > 0.0)
        {
            if boardstudio_core_mechanical::mechanical::battery_fit::exceeds_height_limit(
                height, limit,
            ) {
                let h = crate::placement_types::format_mm_with_violation_precision(
                    height, height, limit,
                );
                let l = crate::placement_types::format_mm_with_violation_precision(
                    limit, height, limit,
                );
                format!("Case height {h} mm · max {l} mm")
            } else {
                let l = super::exterior_profile::format_cap_summary_mm(limit);
                format!("Case height {height:.1} mm · max {l} mm")
            }
        } else {
            format!("Case height {height:.1} mm")
        }
    });
    rsx! {
        section { class: "od-panel-section case-build-summary", aria_label: "Case build summary",
            CaseSectionPreview {
                diagram: architecture::construction_diagram(&config),
                title: architecture::construction_summary(&config),
                detail,
                extra,
            }
        }
    }
}

/// One undoable reset of the active scope's case settings to automatic defaults.
/// Rendered outside `Fields` and independent of preview state, so a blocked or
/// failing case can always be returned to its defaults.
#[component]
pub(super) fn ResetToDefaultsAction(editable: bool, send: Sender) -> Element {
    rsx! {
        div { class: "case-reset-row",
            Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, disabled: !editable,
                onclick: move |_| send.send(MechanicalSettingsPatch::ResetToDefaults), "Reset case to defaults" }
            p { class: "od-hint", "Undo restores your settings." }
        }
    }
}

const PROCESS_CARDS: [VisualChoice<PlateMethod>; 4] = [
    VisualChoice::new(
        PlateMethod::Printed,
        "3D printed",
        "FDM / SLA / MJF polymer",
        CaseSectionDiagram::ProcessPrinted,
    ),
    VisualChoice::new(
        PlateMethod::Cnc,
        "CNC machined",
        "Milled metal or plastic",
        CaseSectionDiagram::ProcessCnc,
    ),
    VisualChoice::new(
        PlateMethod::CutSheet,
        "Cut sheet",
        "Laser or waterjet sheet",
        CaseSectionDiagram::CutSheet,
    ),
    VisualChoice::new(
        PlateMethod::PcbFr4,
        "PCB FR-4",
        "Stacked FR-4 boards",
        CaseSectionDiagram::Fr4,
    ),
];

#[component]
pub(super) fn ProcessManufacturingSection(
    owner: ScopedOwner,
    config: Rc<MechanicalConfiguration>,
    assembly: Option<Rc<MechanicalAssembly>>,
    editable: bool,
    send: Sender,
) -> Element {
    let summary =
        super::visual_cards::visual_choice_label(&PROCESS_CARDS, &config.method).map(str::to_owned);
    let options = PROCESS_CARDS.to_vec();
    rsx! {
        PanelAccordion { title: "Process & manufacturing".to_owned(), summary, default_open: false, lazy: true,
            Fields { editable,
                VisualChoicePicker::<PlateMethod> {
                    label: "Manufacturing process",
                    selected: Some(config.method.clone()),
                    options,
                    on_select: move |method| send.send(MechanicalSettingsPatch::SetMethod(method)),
                }
            }
            SubSection {
                title: "Per-part overrides & JLCPCB presets".to_owned(),
                LazyManufacturingSection { owner, config, assembly, editable, send }
            }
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
pub(super) fn DimensionsSection(
    config: Rc<MechanicalConfiguration>,
    editable: bool,
    send: Sender,
) -> Element {
    let preview = try_use_context::<CaseParametricPreviewController>();
    rsx! {
        PanelAccordion {
            title: "Dimensions & clearances".to_owned(),
            summary: format!("Plate {:.1} · Wall {:.1}", config.plate_thickness, config.wall_thickness),
            default_open: false,
            Fields { editable,
                div { class: "od-field-row",
                    {parametric_slider("Plate thickness", "mm", dimension_range(MechanicalDimension::PlateThickness), config.plate_thickness, MechanicalPreviewPatch::PlateThickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::PlateThickness, value }), preview)}
                    {parametric_slider("Wall thickness", "mm", dimension_range(MechanicalDimension::WallThickness), config.wall_thickness, MechanicalPreviewPatch::WallThickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::WallThickness, value }), preview)}
                }
                div { class: "od-field-row",
                    {parametric_slider("Clearance", "mm", dimension_range(MechanicalDimension::Clearance), config.clearance, MechanicalPreviewPatch::Clearance, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::Clearance, value }), preview)}
                    {parametric_slider("Bottom thickness", "mm", dimension_range(MechanicalDimension::BottomThickness), config.bottom_thickness, MechanicalPreviewPatch::BottomThickness, move |value| send.send(MechanicalSettingsPatch::SetDimension { field: MechanicalDimension::BottomThickness, value }), preview)}
                }
                SubSection { title: "Foam, PCB & opening allowances".to_owned(),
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
    suggested: Rc<[ClosureMount]>,
    suggested_suspension_mounts: Rc<[Mount]>,
    gasket_supports: Rc<[MechanicalGasketSupportRow]>,
    fit_parts: Rc<[MechanicalFitPart]>,
    fit_parts_resolved: bool,
    hardware_mounts: Rc<[MountChoice]>,
    part_mounting: Rc<[part_mounting::PartMountingRow]>,
    on_select_layer: EventHandler<String>,
    wireless_battery: Option<String>,
    editable: bool,
    send: Sender,
) -> Element {
    let openings = config.openings.as_deref().unwrap_or_default();
    let is_gasket = config.architecture.is_gasket();
    let closure = match &config.architecture {
        EnclosureArchitecture::Gasket { closure, .. } => Some(closure),
        _ => None,
    };
    let is_magnets = matches!(closure, Some(CaseClosureSpec::Magnets { .. }));
    let is_magnetic_rails = matches!(closure, Some(CaseClosureSpec::MagneticRails { .. }));
    let closure_label = if is_magnets {
        "Magnet pockets"
    } else {
        "Closure screws"
    };
    let closure_count = config.active_closure_mounts().count();
    let summary = match (config.battery.is_some(), closure_count) {
        (battery, 0) => format!("Battery {}", if battery { "on" } else { "off" }),
        (battery, n) => format!(
            "Battery {} · {n} {}",
            if battery { "on" } else { "off" },
            if is_magnets { "magnets" } else { "screws" }
        ),
    };
    rsx! {
        PanelAccordion { title: "Openings, battery & hardware".to_owned(), summary, default_open: false,
            SubSection {
                title: "Battery".to_owned(),
                badge: config.battery.is_some().then(|| "Enabled".to_owned()),
                finding_key: "battery".to_owned(),
                BatteryBody { config: config.clone(), mounts: part_mounting.clone(), wireless_battery, editable, send }
            }
            SubSection {
                title: "Case openings".to_owned(),
                badge: (!openings.is_empty()).then(|| openings.len().to_string()),
                finding_key: "opening".to_owned(),
                CaseOpeningsBody { config: config.clone(), auto_ports, editable, send }
            }
            part_mounting::ui::PartMountingSection { rows: part_mounting, send }
            if !config.architecture.is_gasket() {
                MountSection {
                    collection: MountCollection::Suspension,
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
            if !is_magnetic_rails {
                MountSection {
                    collection: MountCollection::Closure,
                    label: closure_label,
                    mounts: config
                        .active_closure_mounts()
                        .map(|entry| entry.mount.clone())
                        .collect(),
                    allow_add: !is_gasket,
                    magnet_pockets: is_magnets,
                    editable,
                    send,
                }
            }
            SubSection {
                title: "Suggested mount locations".to_owned(),
                badge: (!suggested.is_empty()).then(|| suggested.len().to_string()),
                SuggestedMountsBody { suggested, is_gasket, editable, send }
            }
            if is_gasket {
                SubSection {
                    title: "Gasket supports".to_owned(),
                    badge: gasket_supports.len().to_string(),
                    GasketSupportsBody { gasket_supports, on_select_layer, editable, send }
                }
            }
            // Screw hardware is live whenever the gasket uses screw closures
            // (ADR-0043): the closure spec carries the hardware directly, so
            // gasket projects created via `SetArchitecture` show these controls.
            if let EnclosureArchitecture::Gasket {
                closure: CaseClosureSpec::Screws { hardware, .. },
                ..
            } = &config.architecture
            {
                ClosureHardwareSection { architecture: config.architecture.clone(), hardware: (**hardware).clone(), editable, send }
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
                boardstudio_model::model::EnclosureArchitecture::Sandwich { .. }
            );
            let is_plateless = matches!(
                config.architecture,
                boardstudio_model::model::EnclosureArchitecture::Gasket {
                    plate_mode: boardstudio_model::model::PlateMode::Plateless,
                    ..
                }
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

pub(super) fn battery_placement_options(
    mounts: &[part_mounting::PartMountingRow],
) -> Vec<(BatteryPlacement, String)> {
    std::iter::once((BatteryPlacement::Manual, "Manual".to_owned()))
        .chain(mounts.iter().filter(|row| row.is_controller).map(|row| {
            (
                BatteryPlacement::UnderController {
                    part_id: row.part_id.clone(),
                },
                format!("Under {}", row.label),
            )
        }))
        .collect()
}

#[component]
fn BatteryBody(
    config: Rc<MechanicalConfiguration>,
    mounts: Rc<[part_mounting::PartMountingRow]>,
    wireless_battery: Option<String>,
    editable: bool,
    send: Sender,
) -> Element {
    let preview = try_use_context::<CaseParametricPreviewController>();
    let has_tilt = config.exterior_profile.typing_angle_deg > 0.0
        || config.exterior_profile.tenting_angle_deg != 0.0;
    rsx! {
        Fields { editable,
            ToggleField { label: "Include a battery envelope", checked: config.battery.is_some(), disabled_reason: wireless_battery, on_commit: move |v| send.send(MechanicalSettingsPatch::Battery(BatteryChange::SetEnabled(v))) }
            if let Some(battery) = config.battery.clone() {
                SelectField::<Option<String>> { label: "Battery size", value: battery.preset.clone(), options: battery_size_options(),
                    on_commit: move |v| send.send(MechanicalSettingsPatch::Battery(BatteryChange::SetPreset(v))) }
                Button { variant: ButtonVariant::Secondary, onclick: move |_| send.send(MechanicalSettingsPatch::Battery(BatteryChange::AutoPlace)), "Auto-place" }
                if matches!(&battery.placement, BatteryPlacement::UnderController { .. }) {
                    p { class: "od-hint", "Auto-place proposes a position. Check the fit findings for switches and gasket supports before accepting it." }
                }
                SelectField::<BatteryPlacement> {
                    label: "Placement",
                    value: battery.placement.clone(),
                    options: battery_placement_options(&mounts),
                    placeholder: "Controller unavailable",
                    on_commit: move |placement| send.send(MechanicalSettingsPatch::Battery(BatteryChange::SetPlacementMode(placement))),
                }
                for (label, axis) in [("Width", SIZE_X), ("Depth", SIZE_Y), ("Height", SIZE_Z)] {
                    {number(label, "mm", SIZE, *axis(&mut battery.size.clone()), { let size = battery.size; move |value| {
                        let mut next = size;
                        *axis(&mut next) = value;
                        send.send(MechanicalSettingsPatch::Battery(BatteryChange::SetSize(next)))
                    } })}
                }
                {number("Cable width", "mm", SIZE, battery.cable_width.unwrap_or(2.0), move |value| send.send(MechanicalSettingsPatch::Battery(BatteryChange::SetCableWidth(value))))}
                for (label, point, is_exit, axis) in [
                    ("Position X", battery.at, false, AXIS_X),
                    ("Position Y", battery.at, false, AXIS_Y),
                    ("Cable exit X", battery.cable_exit, true, AXIS_X),
                    ("Cable exit Y", battery.cable_exit, true, AXIS_Y),
                ] {
                    {number(label, "mm", COORDINATE, *axis(&mut point.clone()), move |value| {
                        let at = with_axis(point, axis, value);
                        send.send(MechanicalSettingsPatch::Battery(if is_exit { BatteryChange::SetCableExit(at) } else { BatteryChange::SetPosition(at) }))
                    })}
                }
                {parametric_slider("Angle", "°", BATTERY_ANGLE, battery.angle_deg, MechanicalPreviewPatch::BatteryAngleDeg, move |value| send.send(MechanicalSettingsPatch::Battery(BatteryChange::SetAngle(value))), preview)}
                if has_tilt {
                    ToggleField {
                        label: "Recess into sloped underside",
                        checked: battery.recess_in_wedge,
                        on_commit: move |v| send.send(MechanicalSettingsPatch::Battery(BatteryChange::SetRecessInWedge(v))),
                    }
                    if battery.recess_in_wedge {
                        ToggleField {
                            label: "Follow underside slope",
                            checked: battery.follow_underside,
                            on_commit: move |v| send.send(MechanicalSettingsPatch::Battery(BatteryChange::SetFollowUnderside(v))),
                        }
                    }
                } else {
                    {
                        let supports_floor = boardstudio_core_mechanical::mechanical::battery_fit::supports_flat_floor_pocket(&config);
                        if supports_floor || battery.recess_in_floor {
                            let target_floor = boardstudio_core_mechanical::mechanical::battery_fit::flat_floor_pocket_target_floor_mm(&config);
                            let slab = boardstudio_core_mechanical::mechanical::battery_fit::flat_floor_slab_thickness_mm(&config);
                            let max_gain = boardstudio_core_mechanical::mechanical::battery_fit::flat_floor_pocket_gain_mm(&config);
                            let hint = if !supports_floor {
                                "This bottom architecture cannot carry an interior floor pocket; turn this off or switch to a solid bottom."
                                    .to_owned()
                            } else if max_gain > 1e-3 {
                                format!(
                                    "Carves a local interior pocket down to {target_floor:.1} mm remaining solid floor (up to {max_gain:.1} mm thinner case, flat outer bottom)."
                                )
                            } else {
                                format!(
                                    "Bottom floor thickness ({slab:.1} mm) is already at or below the {target_floor:.1} mm target pocket floor; increase Bottom thickness to reclaim height."
                                )
                            };
                            rsx! {
                                ToggleField {
                                    label: "Recess into flat bottom floor",
                                    checked: battery.recess_in_floor,
                                    on_commit: move |v| send.send(MechanicalSettingsPatch::Battery(BatteryChange::SetRecessInFloor(v))),
                                }
                                p { class: "od-hint", "{hint}" }
                            }
                        } else {
                            rsx! {}
                        }
                    }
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
                        on_commit: move |enabled| send.send(MechanicalSettingsPatch::PartMounting(PartMountingChange::SetAutoPortEnabled { part_id: port.part_id.clone(), enabled })) }
                }
            }
            Button { variant: ButtonVariant::Secondary, onclick: move |_| send.send(MechanicalSettingsPatch::Opening(OpeningChange::Add)), "Add volume" }
            for (index, opening) in openings.iter().enumerate() {
                ItemCard { key: "{opening.id}", title: format!("Volume {}", index + 1),
                    {number("Bottom Z", "mm", COORDINATE, opening.z, { let id = opening.id.clone(); move |z| send.send(MechanicalSettingsPatch::Opening(OpeningChange::SetBottomZ { opening_id: id.clone(), z })) })}
                    {number("Height", "mm", SIZE, opening.height, { let id = opening.id.clone(); move |height| send.send(MechanicalSettingsPatch::Opening(OpeningChange::SetHeight { opening_id: id.clone(), height })) })}
                    for (point, vertex) in opening.vertices.iter().cloned().enumerate() {
                        div { key: "{vertex.id}", class: "grid gap-1",
                            span { "Vertex {point + 1}" }
                            for (label, axis) in [("X", AXIS_X), ("Y", AXIS_Y)] {
                                {number(label, "mm", COORDINATE, *axis(&mut vertex.point.clone()), { let (id, vertex_id, point) = (opening.id.clone(), vertex.id.clone(), vertex.point); move |value| send.send(MechanicalSettingsPatch::Opening(OpeningChange::SetVertexPosition { opening_id: id.clone(), vertex_id: vertex_id.clone(), at: with_axis(point, axis, value) })) })}
                            }
                            Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, disabled: opening.vertices.len() <= 3, aria_label: "Remove access opening {index + 1} vertex {point + 1}",
                                onclick: { let (id, vertex_id) = (opening.id.clone(), vertex.id.clone()); move |_| send.send(MechanicalSettingsPatch::Opening(OpeningChange::RemoveVertex { opening_id: id.clone(), vertex_id: vertex_id.clone() })) }, "Remove vertex" }
                        }
                    }
                    if opening.vertices.len() < 3 { Alert { variant: AlertVariant::Destructive, "An opening footprint needs at least three vertices." } }
                    Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Add vertex to volume {index + 1}",
                        onclick: { let id = opening.id.clone(); move |_| send.send(MechanicalSettingsPatch::Opening(OpeningChange::AddVertex { opening_id: id.clone() })) }, "Add vertex" }
                    Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Remove volume {index + 1}",
                        onclick: { let id = opening.id.clone(); move |_| send.send(MechanicalSettingsPatch::Opening(OpeningChange::Remove { opening_id: id.clone() })) }, "Remove" }
                }
            }
        }
    }
}

#[component]
fn SuggestedMountsBody(
    suggested: Rc<[ClosureMount]>,
    is_gasket: bool,
    editable: bool,
    send: Sender,
) -> Element {
    rsx! {
        Fields { editable,
            if suggested.is_empty() {
                p { class: "od-hint", "Resolve the current geometry to see clearance-tested mounting locations." }
            } else {
                for (index, mount) in suggested.iter().enumerate() { span { key: "{mount.mount.id}", class: "text-xs tabular-nums", "{index + 1}: X {mount.mount.at.x:.1}, Y {mount.mount.at.y:.1} mm" } }
                if is_gasket {
                    Button { variant: ButtonVariant::Secondary, onclick: { let mounts = suggested.to_vec(); move |_| send.send(MechanicalSettingsPatch::Mount(MountChange::AdoptClosurePositions(mounts.clone()))) }, "Adopt closure positions" }
                } else {
                    Button { variant: ButtonVariant::Secondary, onclick: { let mounts = suggested.to_vec(); move |_| send.send(MechanicalSettingsPatch::Mount(MountChange::SetSuspensionMounts(mounts.iter().map(|mount| mount.mount.clone()).collect()))) }, "Adopt suggested mounts" }
                    Button { variant: ButtonVariant::Secondary, onclick: { let mounts = suggested.to_vec(); move |_| send.send(MechanicalSettingsPatch::Mount(MountChange::AddSuggestedClosures(mounts.clone()))) }, "Add suggested closure screws" }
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
            Button { variant: ButtonVariant::Secondary, onclick: move |_| send.send(MechanicalSettingsPatch::GasketSupport(GasketSupportChange::Reset)), "Reset gasket placement" }
            p { class: "od-hint", "Reset releases manually positioned supports. Closure positions stay fixed." }
            for (index, support) in gasket_supports.iter().enumerate() {
                Button { key: "{support.id}", variant: ButtonVariant::Ghost, class: "justify-start",
                    onclick: { let layer = gasket_lower_layer(&support.id); move |_| on_select_layer.call(layer.clone()) }, "Gasket {index + 1}" }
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
        PanelAccordion { title: "Manufacturing DFM", default_open: true, badge: findings.len().to_string(),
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
    collection: MountCollection,
    label: &'static str,
    mounts: Vec<Mount>,
    allow_add: bool,
    #[props(default)] magnet_pockets: bool,
    editable: bool,
    send: Sender,
) -> Element {
    let finding_key = match collection {
        MountCollection::Closure => "closure",
        MountCollection::Suspension => "suspension",
    }
    .to_owned();
    let has_multiple = mounts.len() > 1;
    rsx! {
        SubSection { title: label.to_owned(), badge: mounts.len().to_string(), finding_key,
            Fields { editable,
                if mounts.is_empty() { Callout { "No {label.to_lowercase()} configured." } }
                for (index, mount) in mounts.into_iter().enumerate() {
                    ItemCard {
                        key: "{mount.id}",
                        title: if magnet_pockets {
                            format!("Magnet pocket {}", index + 1)
                        } else {
                            format!("{} {}", mount_label(&mount.kind), index + 1)
                        },
                        if !magnet_pockets {
                            SelectField::<MountKind> { label: "Mount type", value: mount.kind.clone(),
                                options: vec![(MountKind::Hole, "Hole".into()), (MountKind::Boss, "Boss".into())],
                                on_commit: { let id = mount.id.clone(); move |kind| send.send(MechanicalSettingsPatch::Mount(MountChange::SetKind { collection, mount_id: id.clone(), kind })) } }
                        }
                        for (label, axis) in [("Position X", AXIS_X), ("Position Y", AXIS_Y)] {
                            {number(label, "mm", COORDINATE, *axis(&mut mount.at.clone()), { let (id, point) = (mount.id.clone(), mount.at); move |value| send.send(MechanicalSettingsPatch::Mount(MountChange::SetPosition { collection, mount_id: id.clone(), at: with_axis(point, axis, value) })) })}
                        }
                        if !magnet_pockets {
                            {number("Hole diameter", "mm", POSITIVE, mount.hole_diameter, { let id = mount.id.clone(); move |value| send.send(MechanicalSettingsPatch::Mount(MountChange::SetHoleDiameter { collection, mount_id: id.clone(), value })) })}
                            {number("Boss diameter", "mm", POSITIVE, mount.boss_diameter.unwrap_or(5.0), { let id = mount.id.clone(); move |value| send.send(MechanicalSettingsPatch::Mount(MountChange::SetBossDiameter { collection, mount_id: id.clone(), value })) })}
                        }
                        if !magnet_pockets && mount.kind == MountKind::Boss {
                            {number("Boss height", "mm", POSITIVE, mount.height.unwrap_or(5.0), { let id = mount.id.clone(); move |value| send.send(MechanicalSettingsPatch::Mount(MountChange::SetBossHeight { collection, mount_id: id.clone(), value })) })}
                        }
                        Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, aria_label: "Remove mount {index + 1}",
                            onclick: { let id = mount.id.clone(); move |_| send.send(MechanicalSettingsPatch::Mount(MountChange::Remove { collection, mount_id: id.clone() })) }, "Remove" }
                    }
                }
                div { class: "flex flex-wrap gap-2",
                    if allow_add { Button { variant: ButtonVariant::Secondary, onclick: move |_| send.send(MechanicalSettingsPatch::Mount(MountChange::Add { collection })), "Add {label.trim_end_matches('s').to_lowercase()}" } }
                    if has_multiple { Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, onclick: move |_| send.send(MechanicalSettingsPatch::Mount(match collection {
                        MountCollection::Suspension => MountChange::SetSuspensionMounts(Vec::new()),
                        MountCollection::Closure => MountChange::SetClosureMounts(Vec::new()),
                    })), "Clear all" } }
                }
            }
        }
    }
}
