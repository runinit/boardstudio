//! Adjustable Sandwich top-case controls: height above the switch plate,
//! elevation, USB-C headroom, minimum recommended height, and the Fit / Raise
//! / notch assistance.
//!
//! The slider edits the designated upper frame thickness directly (the
//! standard upper bezel, or the topmost open frame above the switch plate in
//! custom multilayer stacks) through whole-struct
//! [`MechanicalSettingsPatch::SetArchitecture`] patches; the plate-anchored
//! stack keeps PCB/plate/bottom/battery elevations fixed. Geometry, USB
//! headroom, minimum height and bolt validation consume Core's canonical
//! [`sandwich_fit_report`](boardstudio_core_mechanical_base::mechanical::datums::sandwich_fit_report)
//! directly; this module keeps only the UI slider conversion, mount
//! aggregation, missing-anchor handling and layer ID presentation.
use super::part_mounting::PartMountingRow;
use boardstudio_core_mechanical_base::mechanical::datums::{
    SandwichUpperGeometry, sandwich_anchor_index, sandwich_set_upper_thickness,
};
use boardstudio_model::model::StackLayerSpec;

/// Edits the upper frame thickness directly (Core validates positivity).
pub(crate) fn sandwich_upper_commit(
    layers: &[StackLayerSpec],
    thickness_mm: f64,
) -> Option<Vec<StackLayerSpec>> {
    sandwich_set_upper_thickness(layers, thickness_mm).ok()
}

/// Converts a `Top case height` slider value (above the switch plate) to the
/// designated upper frame thickness Core previews and commits. The delta rides
/// on the resolved Core geometry, so custom multilayer stacks (where the
/// adjustable frame sits above lids or extra frames) convert exactly like the
/// standard upper bezel. Core rejects non-positive results.
pub(crate) fn sandwich_height_to_thickness(
    upper: &SandwichUpperGeometry,
    height_above_plate_mm: f64,
) -> f64 {
    upper.thickness_mm + (height_above_plate_mm - upper.height_above_plate_mm)
}

/// Worst resolved USB span across mountable parts (lowest bottom, highest
/// top), or `None` when no part carries a swept USB corridor.
pub(crate) fn worst_usb_span(rows: &[PartMountingRow]) -> Option<(f64, f64)> {
    rows.iter()
        .filter_map(|row| row.summary.swept_usb_span_z)
        .filter(|(bottom, top)| bottom.is_finite() && top.is_finite() && top > bottom)
        .reduce(|(low, high), (bottom, top)| (low.min(bottom), high.max(top)))
}

/// Highest mounted-controller envelope top across mountable parts, or `None`
/// when no mount resolves one. Switch/keycap envelopes stay compiler-side and
/// surface as findings; the fit action documents that boundary.
pub(crate) fn highest_controller_top(rows: &[PartMountingRow]) -> Option<f64> {
    rows.iter()
        .filter_map(|row| row.summary.controller_top_z)
        .filter(|top| top.is_finite())
        .reduce(f64::max)
}

/// Whether the stack carries an adjustable upper frame above a finite
/// switch-plate anchor (height-above-plate is undefined without one).
pub(crate) fn sandwich_has_adjustable_upper(
    layers: &[StackLayerSpec],
    plate_bottom: f64,
    plate_top: f64,
    upper: Option<&SandwichUpperGeometry>,
) -> bool {
    upper.is_some_and(|frame| frame.base_z.is_finite() && frame.top_z.is_finite())
        && sandwich_anchor_index(layers).is_some()
        && plate_bottom.is_finite()
        && plate_top.is_finite()
}

pub(crate) mod ui {
    use super::super::controls::parametric_slider_described;
    use super::super::part_mounting::PartMountingRow;
    use super::{
        highest_controller_top, sandwich_has_adjustable_upper, sandwich_height_to_thickness,
        sandwich_upper_commit, worst_usb_span,
    };
    use crate::mechanical_settings::{MechanicalSettingsPatch, Sender};
    use crate::parametric_preview::CaseParametricPreviewController;
    use boardstudio_core_mechanical_base::mechanical::datums::{
        DatumSolveInput, EnclosureDatums, SandwichUsbResolution, sandwich_fit_report,
        sandwich_raise_top_to_fit,
    };
    use boardstudio_model::model::{EnclosureArchitecture, MechanicalConfiguration};
    use boardstudio_web_runtime::MechanicalPreviewPatch;
    use boardstudio_web_ui_shared::inspector_primitives::KeyValueRow;
    use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
    use boardstudio_web_ui_shared::ui::callout::{Callout, CalloutVariant};
    use dioxus::prelude::*;
    use std::rc::Rc;

    /// Dedicated Sandwich top-case controls: height slider plus readouts and
    /// fit/raise/notch assistance. Renders a hint when the stack has no
    /// adjustable upper frame above the switch plate.
    #[component]
    pub(crate) fn SandwichTopSection(
        #[props(default)] switch_access_mm: f64,
        config: Rc<MechanicalConfiguration>,
        mounts: Rc<[PartMountingRow]>,
        send: Sender,
    ) -> Element {
        let preview = try_use_context::<CaseParametricPreviewController>();
        let EnclosureArchitecture::Sandwich { layers } = &config.architecture else {
            return rsx! {};
        };
        let usb_span = worst_usb_span(&mounts);
        let controller_top = highest_controller_top(&mounts);
        // Canonical Core fit: upper geometry, USB headroom, minimum top and
        // bolt span/validation. Anchored stacks elevate from the switch plate,
        // so the nominal floor only feeds below-anchor datums.
        let datums = EnclosureDatums::solve(DatumSolveInput::new(&config, -config.pcb_thickness));
        let plate_bottom = datums.plate_bottom;
        let plate_top = datums.plate_top;
        let fit = sandwich_fit_report(
            layers,
            &datums,
            usb_span,
            switch_access_mm,
            controller_top,
            config.clearance,
            None,
        );
        let Some(upper) = fit.upper.filter(|upper| {
            sandwich_has_adjustable_upper(layers, plate_bottom, plate_top, Some(upper))
        }) else {
            return rsx! {
                p { class: "od-hint", "This Sandwich stack has no adjustable upper frame above the switch plate." }
            };
        };
        let usb_view = fit.usb;
        let min_top = fit.min_recommended_top_z;
        rsx! {
            {parametric_slider_described(
                "Top case height",
                "mm",
                (0.5, Some(30.0), 0.1),
                upper.height_above_plate_mm,
                Some("Measured above the switch plate; edits the upper frame thickness."),
                {
                    let upper = upper.clone();
                    move |height: f64| {
                        MechanicalPreviewPatch::SandwichUpperBezelThicknessMm(
                            sandwich_height_to_thickness(&upper, height),
                        )
                    }
                },
                {
                    let layers = layers.clone();
                    let upper = upper.clone();
                    move |height: f64| {
                        if let Some(next) = sandwich_upper_commit(
                            &layers,
                            sandwich_height_to_thickness(&upper, height),
                        ) {
                            send.send(MechanicalSettingsPatch::SetArchitecture(
                                EnclosureArchitecture::Sandwich { layers: next },
                            ));
                        }
                    }
                },
                preview,
            )}
            KeyValueRow {
                label: "Top case elevation".to_owned(),
                value: format!("{:.2} – {:.2} mm", upper.base_z, upper.top_z),
            }
            KeyValueRow {
                label: "Top case wall thickness".to_owned(),
                value: format!("{:.1} mm", config.wall_thickness),
            }
            if !config.closure_mounts.as_ref().is_some_and(Vec::is_empty) {
                if let Some((low, high)) = fit.bolt_span {
                    KeyValueRow {
                        label: "Through-bolt span".to_owned(),
                        value: format!("{:.2} mm", high - low),
                    }
                }
                if let Err(message) = &fit.bolt_validation {
                    Callout {
                        variant: CalloutVariant::Warning,
                        "{message}"
                    }
                }
            }
            if let Some(SandwichUsbResolution::FitsEnclosed { headroom_mm, .. }) =
                &usb_view
            {
                KeyValueRow {
                    label: "USB-C clearance".to_owned(),
                    value: format!("Enclosed, +{headroom_mm:.2} mm headroom"),
                }
            }
            if let Some(SandwichUsbResolution::RaiseTopCase { raise_delta_mm, .. }) =
                &usb_view
            {
                KeyValueRow {
                    label: "USB-C clearance".to_owned(),
                    value: format!("Needs +{raise_delta_mm:.2} mm for an enclosed roof"),
                }
            }
            if let Some(top) = min_top {
                KeyValueRow {
                    label: "Minimum recommended height".to_owned(),
                    value: format!("{:.2} mm above plate", top - plate_top),
                }
            }
            if let Some(SandwichUsbResolution::RaiseTopCase {
                required_top_z,
                raised_upper_thickness_mm,
                notch_feasible,
                ..
            }) = usb_view
            {
                Callout {
                    variant: CalloutVariant::Warning,
                    "The USB corridor needs a {required_top_z:.2} mm top for an enclosed roof."
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: {
                        let layers = layers.clone();
                        move |_| {
                            if let Some(next) = sandwich_upper_commit(&layers, raised_upper_thickness_mm) {
                                send.send(MechanicalSettingsPatch::SetArchitecture(
                                    EnclosureArchitecture::Sandwich { layers: next },
                                ));
                            }
                        }
                    },
                    "Raise top case to fit"
                }
                if notch_feasible {
                    p { class: "od-hint", "Or keep this height: the opening becomes a top-edge notch." }
                } else {
                    p { class: "od-hint", "The corridor clears the bezel stock, so a top-edge notch cannot release it." }
                }
            }
            {
                let fit_target = min_top.filter(|top| upper.top_z < *top);
                rsx! {
                    Button {
                        variant: ButtonVariant::Secondary,
                        disabled: fit_target.is_none(),
                        onclick: {
                            let layers = layers.clone();
                            let datums = datums.clone();
                            move |_| {
                                if let Some(target) = fit_target
                                    && let Some(next) =
                                        sandwich_raise_top_to_fit(&layers, &datums, target)
                                {
                                    send.send(MechanicalSettingsPatch::SetArchitecture(
                                        EnclosureArchitecture::Sandwich { layers: next },
                                    ));
                                }
                            }
                        },
                        "Fit to components"
                    }
                    p { class: "od-hint", "Raises the upper frame to clear mounted parts and USB. Switch and keycap access still validate automatically." }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{sandwich_height_to_thickness, sandwich_upper_commit};
    use boardstudio_core_mechanical_base::mechanical::datums::{
        DatumSolveInput, EnclosureDatums, sandwich_upper_geometry,
    };
    use boardstudio_model::model::{EnclosureArchitecture, StackLayerKind, StackLayerSpec};

    fn layer(id: &str, kind: StackLayerKind, thickness: f64) -> StackLayerSpec {
        StackLayerSpec {
            id: id.into(),
            name: id.into(),
            kind,
            thickness,
            inset: None,
        }
    }

    fn datums_for(layers: &[StackLayerSpec]) -> EnclosureDatums {
        let mut config = boardstudio_web_runtime::test_support::default_mech_config("board");
        config.plate_to_pcb = 3.5;
        config.plate_thickness = 1.5;
        config.architecture = EnclosureArchitecture::Sandwich {
            layers: layers.to_vec(),
        };
        EnclosureDatums::solve(DatumSolveInput::new(&config, -8.0))
    }

    /// Height-above-plate converts to the designated upper frame thickness on
    /// standard and custom stacks; non-positive results never commit.
    #[test]
    fn height_to_thickness_converts_standard_and_custom_frames() {
        let layers = vec![
            layer("bottom", StackLayerKind::ClosedPlate, 3.0),
            layer("plate", StackLayerKind::SwitchPlate, 1.5),
            layer("bezel", StackLayerKind::OpenMidFrame, 3.0),
        ];
        let datums = datums_for(&layers);
        let upper = sandwich_upper_geometry(&layers, &datums).expect("standard upper bezel");
        assert_eq!(upper.height_above_plate_mm, 3.0);
        // Rest height round-trips; deltas ride onto the frame thickness.
        assert_eq!(sandwich_height_to_thickness(&upper, 3.0), 3.0);
        assert_eq!(sandwich_height_to_thickness(&upper, 5.0), 5.0);
        assert_eq!(sandwich_height_to_thickness(&upper, 0.5), 0.5);
        // Custom stacks convert against the designated frame above the plate,
        // ignoring closed lids (which never match as the upper frame).
        let custom = vec![
            layer("bottom", StackLayerKind::ClosedPlate, 3.0),
            layer("plate", StackLayerKind::SwitchPlate, 1.5),
            layer("bezel", StackLayerKind::OpenMidFrame, 3.0),
            layer("frame", StackLayerKind::OpenMidFrame, 2.0),
            layer("lid", StackLayerKind::ClosedPlate, 1.0),
        ];
        let datums = datums_for(&custom);
        let upper = sandwich_upper_geometry(&custom, &datums).expect("custom upper frame");
        assert_eq!(custom[upper.layer_index].id, "frame");
        assert_eq!(upper.height_above_plate_mm, 5.0);
        assert_eq!(sandwich_height_to_thickness(&upper, 5.0), 2.0);
        assert_eq!(sandwich_height_to_thickness(&upper, 6.5), 3.5);
        let revised = sandwich_upper_commit(&custom, sandwich_height_to_thickness(&upper, 6.5))
            .expect("raise");
        assert_eq!(revised[3].thickness, 3.5);
        assert_eq!(revised[2].thickness, 3.0);
        // Heights below the frame base convert to non-positive thickness, which
        // Core rejects on both preview and commit (the commit drops silently).
        assert_eq!(sandwich_height_to_thickness(&upper, 0.5), -2.5);
        assert_eq!(sandwich_upper_commit(&custom, -2.5), None);
        assert_eq!(
            sandwich_upper_commit(&custom, sandwich_height_to_thickness(&upper, f64::NAN)),
            None
        );
    }
}
