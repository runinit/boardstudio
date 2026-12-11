//! Exterior profile sculpting controls: typing angle, front chin height,
//! top/bottom chamfers, and the front cherry lip. Every control commits a
//! whole-struct [`MechanicalSettingsPatch::SetExteriorProfile`] patch; the
//! pure helpers below supply valid defaults so enabling an optional feature
//! never fails Core validation on commit.
use super::{Fields, MechanicalSettingsPatch, Sender};
use boardstudio_model::model::{CherryLipSpec, ExteriorProfileSpec};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::{ChoiceRow, PanelAccordion};
use dioxus::prelude::*;

/// Steepest customizable typing angle the wedge compiler accepts; mirrors
/// the `ExteriorProfileSpec::validate` bound in Core.
pub(crate) const TYPING_ANGLE_MAX_DEG: f64 = 15.0;

/// One-click typing angles shown beside the free-form field; any other
/// angle in `0°..=15°` (0.5° steps) stays typeable in the numeric field.
pub(crate) const TYPING_ANGLE_PRESETS: [(&str, f64); 4] =
    [("Flat 0°", 0.0), ("5°", 5.0), ("6°", 6.0), ("7°", 7.0)];

/// Steepest customizable tenting roll angle the wedge compiler accepts; mirrors
/// the `ExteriorProfileSpec::validate` bound in Core (`[-20°, 20°]`).
pub(crate) const TENTING_ANGLE_MAX_DEG: f64 = 20.0;

/// One-click tenting angles shown beside the free-form field (`+` raises
/// the right edge, `-` raises the left edge).
pub(crate) const TENTING_ANGLE_PRESETS: [(&str, f64); 5] = [
    ("-10°", -10.0),
    ("-5°", -5.0),
    ("Flat 0°", 0.0),
    ("+5°", 5.0),
    ("+10°", 10.0),
];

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

pub(crate) fn with_tenting_angle(
    profile: &ExteriorProfileSpec,
    angle_deg: f64,
) -> ExteriorProfileSpec {
    let mut next = profile.clone();
    if angle_deg.is_finite() {
        let clamped = angle_deg.clamp(-TENTING_ANGLE_MAX_DEG, TENTING_ANGLE_MAX_DEG);
        next.tenting_angle_deg = if clamped == 0.0 { 0.0 } else { clamped };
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
        + usize::from(profile.tenting_angle_deg != 0.0)
        + usize::from(profile.front_chin_height_mm.is_some())
        + usize::from(profile.top_chamfer_mm > 0.0)
        + usize::from(profile.bottom_chamfer_mm > 0.0)
        + usize::from(profile.cherry_lip.is_some())
}

fn commit_profile(send: Sender, next: ExteriorProfileSpec) {
    send.send(MechanicalSettingsPatch::SetExteriorProfile(next));
}

fn profile_commit<V: 'static>(
    send: Sender,
    profile: &ExteriorProfileSpec,
    mut apply: impl FnMut(&mut ExteriorProfileSpec, V) + 'static,
) -> impl FnMut(V) + 'static {
    let profile = profile.clone();
    move |value| {
        let mut next = profile.clone();
        apply(&mut next, value);
        commit_profile(send, next);
    }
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
        PanelAccordion {
            title: "Exterior profile".to_owned(),
            summary: format!("{:.1}° typing angle", profile.typing_angle_deg).replace(".0°", "°"),
            badge: (count > 0).then(|| format!("{count} active")),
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
                ChoiceRow::<i32> {
                    aria_label: "Quick typing angles".to_owned(),
                    value: (profile.typing_angle_deg * 10.0).round() as i32,
                    options: TYPING_ANGLE_PRESETS
                        .iter()
                        .map(|(label, angle)| ((*angle * 10.0).round() as i32, (*label).to_owned()))
                        .collect(),
                    on_select: {
                        let profile = profile.clone();
                        move |tenths| {
                            commit_profile(send, with_typing_angle(&profile, f64::from(tenths) / 10.0));
                        }
                    },
                }
                NumericField {
                    label: "Tenting angle",
                    unit: "°",
                    value: profile.tenting_angle_deg,
                    min: -TENTING_ANGLE_MAX_DEG,
                    max: TENTING_ANGLE_MAX_DEG,
                    step: 0.5,
                    on_commit: {
                        let profile = profile.clone();
                        move |value| commit_profile(send, with_tenting_angle(&profile, value))
                    },
                }
                ChoiceRow::<i32> {
                    aria_label: "Quick tenting angles".to_owned(),
                    value: (profile.tenting_angle_deg * 10.0).round() as i32,
                    options: TENTING_ANGLE_PRESETS
                        .iter()
                        .map(|(label, angle)| ((*angle * 10.0).round() as i32, (*label).to_owned()))
                        .collect(),
                    on_select: {
                        let profile = profile.clone();
                        move |tenths| {
                            commit_profile(send, with_tenting_angle(&profile, f64::from(tenths) / 10.0));
                        }
                    },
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
                        on_commit: profile_commit(send, &profile, |next, value| next.front_chin_height_mm = Some(value)),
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
                        on_commit: profile_commit(send, &profile, |next, value| next.top_chamfer_mm = value),
                    }
                    NumericField {
                        label: "Bottom chamfer",
                        unit: "mm",
                        value: profile.bottom_chamfer_mm,
                        min: 0.0,
                        max: 5.0,
                        step: 0.1,
                        on_commit: profile_commit(send, &profile, |next, value| next.bottom_chamfer_mm = value),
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
                        on_commit: profile_commit(send, &profile, |next, value| {
                            if let Some(entry) = next.cherry_lip.as_mut() {
                                entry.height_mm = value;
                            }
                        }),
                    }
                    div { class: "od-field-row",
                        NumericField {
                            label: "Lip depth",
                            unit: "mm",
                            value: lip.depth_mm,
                            min: 0.5,
                            max: 10.0,
                            step: 0.1,
                            on_commit: profile_commit(send, &profile, |next, value| {
                                if let Some(entry) = next.cherry_lip.as_mut() {
                                    entry.depth_mm = value;
                                }
                            }),
                        }
                        NumericField {
                            label: "Lip angle",
                            unit: "°",
                            value: lip.angle_deg,
                            min: 5.0,
                            max: 80.0,
                            step: 1.0,
                            on_commit: profile_commit(send, &profile, |next, value| {
                                if let Some(entry) = next.cherry_lip.as_mut() {
                                    entry.angle_deg = value;
                                }
                            }),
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
    fn tenting_presets_and_custom_angles_commit_valid_profiles() {
        let empty = ExteriorProfileSpec::default();
        assert_eq!(
            TENTING_ANGLE_PRESETS.map(|(_, angle)| angle),
            [-10.0, -5.0, 0.0, 5.0, 10.0]
        );
        assert_eq!(TENTING_ANGLE_MAX_DEG, 20.0);
        for (_, angle) in TENTING_ANGLE_PRESETS {
            let next = with_tenting_angle(&empty, angle);
            assert_eq!(next.tenting_angle_deg, angle);
            next.validate().expect("preset tenting angle stays valid");
        }
        assert!(with_tenting_angle(&empty, 0.0).is_default());

        // Any customizable tenting angle between presets survives untouched.
        for angle in [6.5, -12.5] {
            let custom = with_tenting_angle(&empty, angle);
            assert_eq!(custom.tenting_angle_deg, angle);
            custom.validate().expect("custom tenting angle stays valid");
        }

        // Out-of-range edits clamp to the Core bound and stay valid.
        let clamped_hi = with_tenting_angle(&empty, 25.0);
        assert_eq!(clamped_hi.tenting_angle_deg, TENTING_ANGLE_MAX_DEG);
        clamped_hi
            .validate()
            .expect("clamped high angle stays valid");
        let clamped_lo = with_tenting_angle(&empty, -25.0);
        assert_eq!(clamped_lo.tenting_angle_deg, -TENTING_ANGLE_MAX_DEG);
        clamped_lo
            .validate()
            .expect("clamped low angle stays valid");

        // Zero normalizes its sign bit so the field reads a canonical `+0.0`.
        let zero = with_tenting_angle(&empty, -0.0);
        assert_eq!(zero.tenting_angle_deg, 0.0);
        assert!(!zero.tenting_angle_deg.is_sign_negative());

        // A non-finite edit leaves the previous value untouched.
        let custom = with_tenting_angle(&empty, 6.5);
        assert_eq!(with_tenting_angle(&custom, f64::NAN).tenting_angle_deg, 6.5);

        assert!(!with_tenting_angle(&empty, 8.0).is_default());
    }

    #[test]
    fn active_feature_count_counts_tenting_but_ignores_a_flat_sign() {
        let empty = ExteriorProfileSpec::default();
        assert_eq!(active_feature_count(&empty), 0);
        assert_eq!(active_feature_count(&with_tenting_angle(&empty, 8.0)), 1);
        assert_eq!(active_feature_count(&with_tenting_angle(&empty, -8.0)), 1);
        assert_eq!(active_feature_count(&with_tenting_angle(&empty, 0.0)), 0);
        assert_eq!(
            active_feature_count(&with_typing_angle(&with_tenting_angle(&empty, 6.0), 5.0)),
            2
        );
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
