//! Tray profile controls: the Recessed/High-Profile vs Low-Profile/Floating-Key
//! selector plus the optional authored rim height. Each control commits its own
//! [`MechanicalSettingsPatch`] (`SetTrayProfile` / `SetTrayRimHeight`); the pure
//! helpers below supply the option labels and the profile-aware rim default.
use super::visual_cards::{CaseSectionDiagram, VisualChoice, VisualChoiceGrid};
use super::{MechanicalSettingsPatch, Sender};
use boardstudio_model::model::TrayProfile;
use boardstudio_web_ui_shared::inspector_fields::{NumericField, ToggleField};
use dioxus::prelude::*;

pub(crate) fn effective_tray_profile(profile: Option<TrayProfile>) -> TrayProfile {
    profile.unwrap_or_default()
}

/// Seed for the custom rim height toggle: the compiler's MX-nominal default rim
/// for the profile (Recessed frames the keycaps at `+8.0 mm`, Low-Profile stays
/// just under the plate top). The compiler still enforces the plate-relative
/// minimum, so this is only a starting value.
pub(crate) fn default_rim_height(profile: TrayProfile) -> f64 {
    match profile {
        TrayProfile::Recessed => 8.0,
        TrayProfile::LowProfile => 4.5,
    }
}

/// Tray profile selector with the optional rim height override. Rendered inside
/// the Construction fields so the surrounding fieldset owns editability.
#[component]
pub(crate) fn TraySection(
    tray_profile: Option<TrayProfile>,
    tray_rim_height: Option<f64>,
    send: Sender,
) -> Element {
    let profile = effective_tray_profile(tray_profile);
    let options = vec![
        VisualChoice::new(
            TrayProfile::Recessed,
            "Recessed / High-profile",
            "Rim frames the keycap skirts",
            CaseSectionDiagram::Tray,
        ),
        VisualChoice::new(
            TrayProfile::LowProfile,
            "Low-profile / Floating-key",
            "Rim sits flush below the switches",
            CaseSectionDiagram::TrayLow,
        ),
    ];
    rsx! {
        VisualChoiceGrid::<TrayProfile> {
            label: "Tray profile",
            hint: "Rim wall height around the switch plate",
            selected: Some(profile),
            options,
            on_select: move |next| send.send(MechanicalSettingsPatch::SetTrayProfile(next)),
        }
        ToggleField {
            label: "Custom rim height",
            checked: tray_rim_height.is_some(),
            on_commit: move |enabled: bool| {
                send.send(MechanicalSettingsPatch::SetTrayRimHeight(
                    enabled.then(|| default_rim_height(profile)),
                ));
            },
        }
        if let Some(rim) = tray_rim_height {
            NumericField {
                label: "Rim height",
                unit: "mm",
                value: rim,
                min: 0.5,
                max: 25.0,
                step: 0.5,
                on_commit: move |value| {
                    send.send(MechanicalSettingsPatch::SetTrayRimHeight(Some(value)));
                },
            }
        }
    }
}
