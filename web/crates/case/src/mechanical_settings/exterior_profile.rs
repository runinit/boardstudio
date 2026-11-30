//! Exterior profile sculpting controls: typing angle, front chin height,
//! top/bottom chamfers, and the front cherry lip. Every control commits a
//! whole-struct [`MechanicalSettingsPatch::SetExteriorProfile`] patch; the
//! pure helpers below supply valid defaults so enabling an optional feature
//! never fails Core validation on commit.
use super::{Fields, MechanicalSettingsPatch, Sender};
use boardstudio_model::model::{CherryLipSpec, ExteriorProfileSpec};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::DisclosureCard;
use boardstudio_web_ui_shared::ui::button::{Button, ButtonSize, ButtonVariant};
use dioxus::prelude::*;

/// Steepest customizable typing angle the wedge compiler accepts; mirrors
/// the `ExteriorProfileSpec::validate` bound in Core.
pub(crate) const TYPING_ANGLE_MAX_DEG: f64 = 15.0;

/// One-click typing angles shown beside the free-form field; any other
/// angle in `0°..=15°` (0.5° steps) stays typeable in the numeric field.
pub(crate) const TYPING_ANGLE_PRESETS: [(&str, f64); 4] =
    [("Flat 0°", 0.0), ("5°", 5.0), ("6°", 6.0), ("7°", 7.0)];

pub(crate) fn with_typing_angle(
    profile: &ExteriorProfileSpec,
    angle_deg: f64,
) -> ExteriorProfileSpec {
    let mut next = profile.clone();
    if angle_deg.is_finite() {
        next.typing_angle_deg = angle_deg.clamp(0.0, TYPING_ANGLE_MAX_DEG);
    }
    next
}

pub(crate) fn default_cherry_lip() -> CherryLipSpec {
    CherryLipSpec {
        height_mm: 2.0,
        depth_mm: 2.0,
        angle_deg: 45.0,
    }
}

pub(crate) fn default_chin_height_mm() -> f64 {
    14.0
}

pub(crate) fn with_cherry_lip(profile: &ExteriorProfileSpec, enabled: bool) -> ExteriorProfileSpec {
    let mut next = profile.clone();
    next.cherry_lip = enabled.then(|| next.cherry_lip.clone().unwrap_or_else(default_cherry_lip));
    next
}

pub(crate) fn with_front_chin(profile: &ExteriorProfileSpec, enabled: bool) -> ExteriorProfileSpec {
    let mut next = profile.clone();
    next.front_chin_height_mm = enabled.then(|| {
        next.front_chin_height_mm
            .unwrap_or_else(default_chin_height_mm)
    });
    next
}

pub(crate) fn active_feature_count(profile: &ExteriorProfileSpec) -> usize {
    usize::from(profile.typing_angle_deg > 0.0)
        + usize::from(profile.front_chin_height_mm.is_some())
        + usize::from(profile.top_chamfer_mm > 0.0)
        + usize::from(profile.bottom_chamfer_mm > 0.0)
        + usize::from(profile.cherry_lip.is_some())
}

fn commit_profile(send: Sender, next: ExteriorProfileSpec) {
    send.send(MechanicalSettingsPatch::SetExteriorProfile(next));
}

/// Collapsed exterior-profile card over the accepted sculpting specification.
#[component]
pub(crate) fn ExteriorProfileSection(
    profile: ExteriorProfileSpec,
    editable: bool,
    send: Sender,
) -> Element {
    let count = active_feature_count(&profile);
    rsx! {
        DisclosureCard {
            title: "Exterior profile",
            badge: (count > 0).then(|| count.to_string()),
            default_open: false,
            Fields { editable,
                NumericField {
                    label: "Typing angle",
                    unit: "°",
                    value: profile.typing_angle_deg,
                    min: 0.0,
                    max: TYPING_ANGLE_MAX_DEG,
                    step: 0.5,
                    on_commit: {
                        let profile = profile.clone();
                        move |value| commit_profile(send, with_typing_angle(&profile, value))
                    },
                }
                div { class: "flex flex-wrap gap-1.5", role: "group", "aria-label": "Quick typing angles",
                    for (label, angle) in TYPING_ANGLE_PRESETS {
                        Button {
                            variant: if (profile.typing_angle_deg - angle).abs() < 1e-6 {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Secondary
                            },
                            size: ButtonSize::Sm,
                            aria_label: "Set typing angle to {label}",
                            aria_pressed: (profile.typing_angle_deg - angle).abs() < 1e-6,
                            onclick: {
                                let profile = profile.clone();
                                move |_| commit_profile(send, with_typing_angle(&profile, angle))
                            },
                            "{label}"
                        }
                    }
                }
                ToggleField {
                    label: "Limit front chin height",
                    checked: profile.front_chin_height_mm.is_some(),
                    on_commit: {
                        let profile = profile.clone();
                        move |enabled| commit_profile(send, with_front_chin(&profile, enabled))
                    },
                }
                if let Some(chin) = profile.front_chin_height_mm {
                    NumericField {
                        label: "Front chin height",
                        unit: "mm",
                        value: chin,
                        min: 1.0,
                        max: 40.0,
                        step: 0.5,
                        on_commit: {
                            let profile = profile.clone();
                            move |value| {
                                let mut next = profile.clone();
                                next.front_chin_height_mm = Some(value);
                                commit_profile(send, next);
                            }
                        },
                    }
                }
                div { class: "od-field-row",
                    NumericField {
                        label: "Top chamfer",
                        unit: "mm",
                        value: profile.top_chamfer_mm,
                        min: 0.0,
                        max: 5.0,
                        step: 0.1,
                        on_commit: {
                            let profile = profile.clone();
                            move |value| {
                                let mut next = profile.clone();
                                next.top_chamfer_mm = value;
                                commit_profile(send, next);
                            }
                        },
                    }
                    NumericField {
                        label: "Bottom chamfer",
                        unit: "mm",
                        value: profile.bottom_chamfer_mm,
                        min: 0.0,
                        max: 5.0,
                        step: 0.1,
                        on_commit: {
                            let profile = profile.clone();
                            move |value| {
                                let mut next = profile.clone();
                                next.bottom_chamfer_mm = value;
                                commit_profile(send, next);
                            }
                        },
                    }
                }
                ToggleField {
                    label: "Cherry lip",
                    checked: profile.cherry_lip.is_some(),
                    on_commit: {
                        let profile = profile.clone();
                        move |enabled| commit_profile(send, with_cherry_lip(&profile, enabled))
                    },
                }
                if let Some(lip) = profile.cherry_lip.clone() {
                    NumericField {
                        label: "Lip height",
                        unit: "mm",
                        value: lip.height_mm,
                        min: 0.5,
                        max: 10.0,
                        step: 0.1,
                        on_commit: {
                            let profile = profile.clone();
                            move |value| {
                                let mut next = profile.clone();
                                if let Some(entry) = next.cherry_lip.as_mut() {
                                    entry.height_mm = value;
                                }
                                commit_profile(send, next);
                            }
                        },
                    }
                    div { class: "od-field-row",
                        NumericField {
                            label: "Lip depth",
                            unit: "mm",
                            value: lip.depth_mm,
                            min: 0.5,
                            max: 10.0,
                            step: 0.1,
                            on_commit: {
                                let profile = profile.clone();
                                move |value| {
                                    let mut next = profile.clone();
                                    if let Some(entry) = next.cherry_lip.as_mut() {
                                        entry.depth_mm = value;
                                    }
                                    commit_profile(send, next);
                                }
                            },
                        }
                        NumericField {
                            label: "Lip angle",
                            unit: "°",
                            value: lip.angle_deg,
                            min: 5.0,
                            max: 80.0,
                            step: 1.0,
                            on_commit: {
                                let profile = profile.clone();
                                move |value| {
                                    let mut next = profile.clone();
                                    if let Some(entry) = next.cherry_lip.as_mut() {
                                        entry.angle_deg = value;
                                    }
                                    commit_profile(send, next);
                                }
                            },
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_angle_presets_and_custom_angles_commit_valid_profiles() {
        let empty = ExteriorProfileSpec::default();
        assert_eq!(
            TYPING_ANGLE_PRESETS.map(|(_, angle)| angle),
            [0.0, 5.0, 6.0, 7.0]
        );
        for (_, angle) in TYPING_ANGLE_PRESETS {
            let next = with_typing_angle(&empty, angle);
            assert_eq!(next.typing_angle_deg, angle);
            next.validate().expect("preset angle stays valid");
        }
        assert!(with_typing_angle(&empty, 0.0).is_default());
        assert_eq!(active_feature_count(&with_typing_angle(&empty, 5.0)), 1);

        // Any customizable angle between presets survives untouched.
        let custom = with_typing_angle(&empty, 6.5);
        assert_eq!(custom.typing_angle_deg, 6.5);
        custom.validate().expect("custom 6.5° angle stays valid");

        // Out-of-range and non-finite edits never fail Core validation.
        assert_eq!(
            with_typing_angle(&empty, 20.0).typing_angle_deg,
            TYPING_ANGLE_MAX_DEG
        );
        assert_eq!(with_typing_angle(&empty, -2.0).typing_angle_deg, 0.0);
        assert_eq!(with_typing_angle(&custom, f64::NAN).typing_angle_deg, 6.5);
        with_typing_angle(&empty, 20.0)
            .validate()
            .expect("clamped angle stays valid");
    }

    #[test]
    fn front_chin_toggle_keeps_a_tuned_height_and_clears_cleanly() {
        let empty = ExteriorProfileSpec::default();
        let enabled = with_front_chin(&empty, true);
        assert_eq!(enabled.front_chin_height_mm, Some(default_chin_height_mm()));
        enabled.validate().expect("default chin stays valid");

        let mut tuned = enabled.clone();
        tuned.front_chin_height_mm = Some(17.5);
        assert_eq!(
            with_front_chin(&tuned, true).front_chin_height_mm,
            Some(17.5)
        );
        assert!(
            with_front_chin(&tuned, false)
                .front_chin_height_mm
                .is_none()
        );
        assert!(with_front_chin(&tuned, false).is_default());
    }
}
