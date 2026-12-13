//! Tray profile controls: the Recessed/High-Profile vs Low-Profile/Floating-Key
//! selector plus the optional authored rim height. Each control commits a
//! whole-struct [`MechanicalSettingsPatch::SetArchitecture`] patch carrying
//! `EnclosureArchitecture::Tray { profile, rim_height_mm }`; the pure helpers
//! below supply the option labels and the profile-aware rim default.
use super::visual_cards::{CaseSectionDiagram, VisualChoice, VisualChoicePicker};
use super::{Sender, parametric_slider};
use crate::parametric_preview::CaseParametricPreviewController;
use boardstudio_model::model::{EnclosureArchitecture, TrayProfile};
use boardstudio_web_runtime::MechanicalPreviewPatch;
use boardstudio_web_ui_shared::inspector_fields::ToggleField;
use dioxus::prelude::*;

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

/// Choosing a profile drops the custom rim height: an authored value belongs to
/// the profile it was set for.
pub(crate) fn tray_with_profile(profile: TrayProfile) -> EnclosureArchitecture {
    EnclosureArchitecture::Tray {
        profile,
        rim_height_mm: None,
    }
}

/// Tray profile selector with the optional rim height override. Rendered inside
/// the Construction fields so the surrounding fieldset owns editability.
#[component]
pub(crate) fn TraySection(
    profile: TrayProfile,
    rim_height_mm: Option<f64>,
    send: Sender,
) -> Element {
    let preview = try_use_context::<CaseParametricPreviewController>();
    let arch = EnclosureArchitecture::Tray {
        profile,
        rim_height_mm,
    };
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
        VisualChoicePicker::<TrayProfile> {
            label: "Tray profile",
            selected: Some(profile),
            options,
            on_select: send.arch_commit(&arch, |arch, next| {
                *arch = tray_with_profile(next);
            }),
        }
        ToggleField {
            label: "Custom rim height",
            checked: rim_height_mm.is_some(),
            on_commit: send.arch_commit(&arch, move |arch, enabled: bool| {
                if let EnclosureArchitecture::Tray { rim_height_mm, .. } = arch {
                    *rim_height_mm = enabled.then(|| default_rim_height(profile));
                }
            }),
        }
        if let Some(rim) = rim_height_mm {
            {parametric_slider(
                "Rim height",
                "mm",
                (0.5, Some(25.0), 0.5),
                rim,
                |value| MechanicalPreviewPatch::TrayRimHeightMm(Some(value)),
                send.arch_commit(&arch, |arch, value| {
                    if let EnclosureArchitecture::Tray { rim_height_mm, .. } = arch {
                        *rim_height_mm = Some(value);
                    }
                }),
                preview,
            )}
        }
    }
}
