//! Adjustable Sandwich top-case controls: height above the switch plate,
//! elevation, USB-C headroom, minimum recommended height, and the Fit / Raise
//! / notch assistance.
//!
//! The slider edits the designated upper frame thickness directly (the
//! standard upper bezel, or the topmost open frame above the switch plate in
//! custom multilayer stacks) through whole-struct
//! [`MechanicalSettingsPatch::SetArchitecture`] patches; the plate-anchored
//! stack keeps PCB/plate/bottom/battery elevations fixed. USB headroom reuses
//! Core's Sandwich datum helpers with the resolved mount USB spans, and
//! mirrors [`sandwich_resolve_usb`](boardstudio_core_mechanical_base::mechanical::datums::sandwich_resolve_usb)
//! exactly (pinned by an agreement test) because elevation display needs the
//! plate-anchored frame the UI already holds.
use super::part_mounting::PartMountingRow;
use boardstudio_core_mechanical_base::mechanical::datums::{
    SANDWICH_USB_MIN_ROOF_MM, sandwich_anchor_index, sandwich_min_recommended_top_z,
    sandwich_set_upper_thickness, sandwich_stack_elevations, sandwich_upper_layer_index,
};
use boardstudio_model::model::StackLayerSpec;

/// Resolved geometry of the designated Sandwich upper frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SandwichUpperView {
    pub(crate) layer_id: String,
    pub(crate) layer_index: usize,
    pub(crate) base_z: f64,
    pub(crate) thickness_mm: f64,
    pub(crate) top_z: f64,
    pub(crate) height_above_plate_mm: f64,
}

/// Resolves the adjustable upper frame, or `None` when the stack carries no
/// open frame above the switch plate (or no switch-plate anchor at all, in
/// which case height-above-plate is undefined).
pub(crate) fn sandwich_upper_view(
    layers: &[StackLayerSpec],
    plate_bottom: f64,
    plate_top: f64,
) -> Option<SandwichUpperView> {
    let layer_index = sandwich_upper_layer_index(layers)?;
    sandwich_anchor_index(layers)?;
    if !plate_bottom.is_finite() || !plate_top.is_finite() {
        return None;
    }
    // Anchored stacks ignore `bottom_z` above the plate; pass the plate base.
    let elevations = sandwich_stack_elevations(layers, plate_bottom, plate_bottom);
    let base_z = *elevations.get(layer_index)?;
    let top_z = *elevations.get(layer_index + 1)?;
    if !base_z.is_finite() || !top_z.is_finite() {
        return None;
    }
    Some(SandwichUpperView {
        layer_id: layers[layer_index].id.clone(),
        layer_index,
        base_z,
        thickness_mm: layers[layer_index].thickness,
        top_z,
        height_above_plate_mm: top_z - plate_top,
    })
}

/// Edits the upper frame thickness directly (Core validates positivity).
pub(crate) fn sandwich_upper_commit(
    layers: &[StackLayerSpec],
    thickness_mm: f64,
) -> Option<Vec<StackLayerSpec>> {
    sandwich_set_upper_thickness(layers, thickness_mm).ok()
}

/// Converts a `Top case height` slider value (above the switch plate) to the
/// designated upper frame thickness Core previews and commits. The delta rides
/// on the resolved view, so custom multilayer stacks (where the adjustable
/// frame sits above lids or extra frames) convert exactly like the standard
/// upper bezel. Core rejects non-positive results.
pub(crate) fn sandwich_height_to_thickness(
    view: &SandwichUpperView,
    height_above_plate_mm: f64,
) -> f64 {
    view.thickness_mm + (height_above_plate_mm - view.height_above_plate_mm)
}

/// Raises the upper frame so the stack top reaches `required_top_z`, leaving
/// fitting stacks untouched. Mirrors `sandwich_raise_top_to_fit` on the
/// plate-anchored view (agreement-tested).
pub(crate) fn sandwich_raise_view_to_fit(
    layers: &[StackLayerSpec],
    view: &SandwichUpperView,
    required_top_z: f64,
) -> Option<Vec<StackLayerSpec>> {
    if !required_top_z.is_finite() {
        return None;
    }
    if view.top_z >= required_top_z {
        return Some(layers.to_vec());
    }
    sandwich_upper_commit(layers, view.thickness_mm + (required_top_z - view.top_z))
}

/// How the worst USB corridor relates to the Sandwich top: enclosed with
/// headroom, or needing an exact raise (with the notch alternative when the
/// corridor overlaps the bezel stock so a top-edge notch can release it).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SandwichUsbView {
    FitsEnclosed {
        headroom_mm: f64,
    },
    RaiseTopCase {
        required_top_z: f64,
        raise_delta_mm: f64,
        raised_upper_thickness_mm: f64,
        notch_feasible: bool,
    },
}

/// Resolves USB headroom against the upper view. Mirrors
/// `sandwich_resolve_usb` exactly (agreement-tested); `None` for
/// non-finite or empty corridors.
pub(crate) fn sandwich_usb_view(
    view: &SandwichUpperView,
    usb_bottom_z: f64,
    usb_top_z: f64,
) -> Option<SandwichUsbView> {
    if !usb_bottom_z.is_finite()
        || !usb_top_z.is_finite()
        || usb_top_z <= usb_bottom_z
        || !view.top_z.is_finite()
        || !view.thickness_mm.is_finite()
    {
        return None;
    }
    let required_top_z = usb_top_z + SANDWICH_USB_MIN_ROOF_MM;
    if view.top_z >= required_top_z {
        return Some(SandwichUsbView::FitsEnclosed {
            headroom_mm: view.top_z - required_top_z,
        });
    }
    Some(SandwichUsbView::RaiseTopCase {
        required_top_z,
        raise_delta_mm: required_top_z - view.top_z,
        raised_upper_thickness_mm: view.thickness_mm + (required_top_z - view.top_z),
        notch_feasible: usb_bottom_z < view.top_z,
    })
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

/// Minimum recommended stack top Z: clears the enclosed USB corridor top and
/// mounted-controller tops with clearance. The switch-access term stays 0
/// (switch/keycap access validates compiler-side); `None` only when the plate
/// top itself is not finite.
pub(crate) fn sandwich_min_top_z(
    plate_top_z: f64,
    usb_enclosed_top_z: Option<f64>,
    component_top_z: Option<f64>,
    clearance_mm: f64,
) -> Option<f64> {
    sandwich_min_recommended_top_z(
        plate_top_z,
        0.0,
        usb_enclosed_top_z,
        component_top_z,
        clearance_mm,
    )
}

pub(crate) mod ui {
    use super::super::controls::parametric_slider_described;
    use super::super::part_mounting::PartMountingRow;
    use super::{
        SandwichUsbView, highest_controller_top, sandwich_height_to_thickness, sandwich_min_top_z,
        sandwich_raise_view_to_fit, sandwich_upper_commit, sandwich_upper_view, sandwich_usb_view,
        worst_usb_span,
    };
    use crate::mechanical_settings::{MechanicalSettingsPatch, Sender};
    use crate::parametric_preview::CaseParametricPreviewController;
    use boardstudio_core_mechanical_base::mechanical::datums::{
        DatumSolveInput, EnclosureDatums, SANDWICH_USB_MIN_ROOF_MM, sandwich_fit_report,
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
        config: Rc<MechanicalConfiguration>,
        mounts: Rc<[PartMountingRow]>,
        send: Sender,
    ) -> Element {
        let preview = try_use_context::<CaseParametricPreviewController>();
        let EnclosureArchitecture::Sandwich { layers } = &config.architecture else {
            return rsx! {};
        };
        let plate_bottom = config.plate_to_pcb;
        let plate_top = plate_bottom + config.plate_thickness;
        let Some(view) = sandwich_upper_view(layers, plate_bottom, plate_top) else {
            return rsx! {
                p { class: "od-hint", "This Sandwich stack has no adjustable upper frame above the switch plate." }
            };
        };
        let usb_span = worst_usb_span(&mounts);
        let usb_view = usb_span.and_then(|(bottom, top)| sandwich_usb_view(&view, bottom, top));
        let controller_top = highest_controller_top(&mounts);
        let usb_enclosed_top = usb_span.map(|(_, top)| top + SANDWICH_USB_MIN_ROOF_MM);
        let min_top = sandwich_min_top_z(
            plate_top,
            usb_enclosed_top,
            controller_top,
            config.clearance,
        );
        // Through-bolt span/validation from Core's fit report. Anchored stacks
        // elevate from the switch plate, so the nominal floor only feeds
        // below-anchor datums the report ignores here; the view above already
        // guarantees an anchor. Switch access stays 0 (it validates
        // compiler-side, as in `sandwich_min_top_z`).
        let datums = EnclosureDatums::solve(DatumSolveInput::new(&config, -config.pcb_thickness));
        let fit = sandwich_fit_report(
            layers,
            &datums,
            usb_span,
            0.0,
            controller_top,
            config.clearance,
            None,
        );
        rsx! {
            {parametric_slider_described(
                "Top case height",
                "mm",
                (0.5, Some(30.0), 0.1),
                view.height_above_plate_mm,
                Some("Measured above the switch plate; edits the upper frame thickness."),
                {
                    let view = view.clone();
                    move |height: f64| {
                        MechanicalPreviewPatch::SandwichUpperBezelThicknessMm(
                            sandwich_height_to_thickness(&view, height),
                        )
                    }
                },
                {
                    let layers = layers.clone();
                    let view = view.clone();
                    move |height: f64| {
                        if let Some(next) = sandwich_upper_commit(
                            &layers,
                            sandwich_height_to_thickness(&view, height),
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
                value: format!("{:.2} – {:.2} mm", view.base_z, view.top_z),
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
            if let Some(SandwichUsbView::FitsEnclosed { headroom_mm }) = usb_view.clone() {
                KeyValueRow {
                    label: "USB-C clearance".to_owned(),
                    value: format!("Enclosed, +{headroom_mm:.2} mm headroom"),
                }
            }
            if let Some(SandwichUsbView::RaiseTopCase { raise_delta_mm, .. }) = usb_view.clone() {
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
            if let Some(SandwichUsbView::RaiseTopCase {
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
                let fit_target = min_top.filter(|top| view.top_z < *top);
                rsx! {
                    Button {
                        variant: ButtonVariant::Secondary,
                        disabled: fit_target.is_none(),
                        onclick: {
                            let layers = layers.clone();
                            let view = view.clone();
                            move |_| {
                                if let Some(target) = fit_target
                                    && let Some(next) = sandwich_raise_view_to_fit(&layers, &view, target)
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
    use super::{sandwich_height_to_thickness, sandwich_upper_commit, sandwich_upper_view};
    use boardstudio_model::model::{StackLayerKind, StackLayerSpec};

    fn layer(id: &str, kind: StackLayerKind, thickness: f64) -> StackLayerSpec {
        StackLayerSpec {
            id: id.into(),
            name: id.into(),
            kind,
            thickness,
            inset: None,
        }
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
        let view = sandwich_upper_view(&layers, 3.5, 5.0).expect("standard upper bezel");
        assert_eq!(view.height_above_plate_mm, 3.0);
        // Rest height round-trips; deltas ride onto the frame thickness.
        assert_eq!(sandwich_height_to_thickness(&view, 3.0), 3.0);
        assert_eq!(sandwich_height_to_thickness(&view, 5.0), 5.0);
        assert_eq!(sandwich_height_to_thickness(&view, 0.5), 0.5);
        // Custom stacks convert against the designated frame above the plate,
        // ignoring closed lids (which never match as the upper frame).
        let custom = vec![
            layer("bottom", StackLayerKind::ClosedPlate, 3.0),
            layer("plate", StackLayerKind::SwitchPlate, 1.5),
            layer("bezel", StackLayerKind::OpenMidFrame, 3.0),
            layer("frame", StackLayerKind::OpenMidFrame, 2.0),
            layer("lid", StackLayerKind::ClosedPlate, 1.0),
        ];
        let view = sandwich_upper_view(&custom, 3.5, 5.0).expect("custom upper frame");
        assert_eq!(view.layer_id, "frame");
        assert_eq!(view.height_above_plate_mm, 5.0);
        assert_eq!(sandwich_height_to_thickness(&view, 5.0), 2.0);
        assert_eq!(sandwich_height_to_thickness(&view, 6.5), 3.5);
        let revised = sandwich_upper_commit(&custom, sandwich_height_to_thickness(&view, 6.5))
            .expect("raise");
        assert_eq!(revised[3].thickness, 3.5);
        assert_eq!(revised[2].thickness, 3.0);
        // Heights below the frame base convert to non-positive thickness, which
        // Core rejects on both preview and commit (the commit drops silently).
        assert_eq!(sandwich_height_to_thickness(&view, 0.5), -2.5);
        assert_eq!(sandwich_upper_commit(&custom, -2.5), None);
        assert_eq!(
            sandwich_upper_commit(&custom, sandwich_height_to_thickness(&view, f64::NAN)),
            None
        );
    }
}
