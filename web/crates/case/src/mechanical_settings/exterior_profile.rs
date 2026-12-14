//! Exterior profile sculpting controls: typing angle, front chin height,
//! top/bottom chamfers, optional maximum total enclosure height, and the front
//! cherry lip. Every control commits a whole-struct
//! [`MechanicalSettingsPatch::SetExteriorProfile`] patch; the pure helpers below
//! supply valid defaults so enabling an optional feature never fails Core
//! validation on commit.
use super::{Fields, MechanicalSettingsPatch, Sender, number, number_precision, parametric_slider};
use crate::parametric_preview::CaseParametricPreviewController;
use crate::placement_types::format_mm_with_violation_precision;
use boardstudio_model::model::{CherryLipSpec, ExteriorProfileSpec};
use boardstudio_web_runtime::MechanicalPreviewPatch;
use boardstudio_web_ui_shared::inspector_fields::{ToggleField, format_numeric};
use boardstudio_web_ui_shared::inspector_primitives::{ChoiceRow, PanelAccordion};
use boardstudio_web_ui_shared::ui::alert::{Alert, AlertVariant};
use dioxus::prelude::*;

/// Minimum allowed finite positive cap for optional `max_height_mm` input.
pub(crate) const MAX_HEIGHT_MIN_MM: f64 = 0.1;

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

pub(crate) fn default_max_height_mm(resolved_height_mm: Option<f64>) -> f64 {
    resolved_height_mm
        .filter(|h| h.is_finite() && *h > 0.0)
        .map(|h| (((h * 10.0) - 1e-9).ceil() / 10.0).max(MAX_HEIGHT_MIN_MM))
        .unwrap_or(20.0)
}

pub(crate) fn with_max_height_enabled(
    profile: &ExteriorProfileSpec,
    enabled: bool,
    resolved_height_mm: Option<f64>,
) -> ExteriorProfileSpec {
    let mut next = profile.clone();
    next.max_height_mm = enabled.then(|| {
        next.max_height_mm
            .filter(|limit| limit.is_finite() && *limit > 0.0)
            .unwrap_or_else(|| default_max_height_mm(resolved_height_mm))
    });
    next
}

pub(crate) fn with_max_height_value(
    profile: &ExteriorProfileSpec,
    value: f64,
) -> ExteriorProfileSpec {
    let mut next = profile.clone();
    if value.is_finite() && value > 0.0 {
        next.max_height_mm = Some(value);
    }
    next
}

pub(crate) fn height_violation_notice(
    resolved_height_mm: Option<f64>,
    max_height_mm: Option<f64>,
) -> Option<String> {
    let resolved = resolved_height_mm.filter(|v| v.is_finite() && *v > 0.0)?;
    let limit = max_height_mm.filter(|v| v.is_finite() && *v > 0.0)?;
    let excess = resolved - limit;
    if excess <= 1e-6 {
        return None;
    }
    let excess_txt = format_mm_with_violation_precision(excess, excess);
    let req_txt = format_mm_with_violation_precision(resolved, excess);
    Some(format!(
        "Exceeds limit by {excess_txt} mm · needs {req_txt} mm"
    ))
}

pub(crate) fn resolved_height_summary(
    resolved_height_mm: Option<f64>,
    max_height_mm: Option<f64>,
) -> Option<String> {
    let limit = max_height_mm.filter(|v| v.is_finite() && *v > 0.0);
    let resolved = resolved_height_mm.filter(|v| v.is_finite() && *v > 0.0);
    match (resolved, limit) {
        (Some(h), None) => Some(format!("Resolved total: {h:.1} mm · Automatic")),
        (Some(h), Some(l)) if h <= l + 1e-6 => Some(format!(
            "Resolved total: {h:.1} mm · within {} mm limit",
            format_numeric(l, 2)
        )),
        (None, Some(l)) => Some(format!(
            "Maximum total height capped at {} mm",
            format_numeric(l, 2)
        )),
        _ => None,
    }
}

pub(crate) fn active_feature_count(profile: &ExteriorProfileSpec) -> usize {
    usize::from(profile.typing_angle_deg > 0.0)
        + usize::from(profile.tenting_angle_deg != 0.0)
        + usize::from(profile.front_chin_height_mm.is_some())
        + usize::from(profile.max_height_mm.is_some())
        + usize::from(profile.top_chamfer_mm > 0.0)
        + usize::from(profile.bottom_chamfer_mm > 0.0)
        + usize::from(profile.cherry_lip.is_some())
}

fn profile_commit<V: 'static>(
    send: Sender,
    profile: &ExteriorProfileSpec,
    apply: impl FnMut(&mut ExteriorProfileSpec, V) + 'static,
) -> impl FnMut(V) + 'static {
    send.commit_with(profile, apply, MechanicalSettingsPatch::SetExteriorProfile)
}

fn angle_preset_row(
    aria_label: &'static str,
    current_deg: f64,
    presets: &[(&'static str, f64)],
    mut on_select: impl FnMut(f64) + 'static,
) -> Element {
    rsx! {
        ChoiceRow::<i32> {
            aria_label: aria_label.to_owned(),
            value: (current_deg * 10.0).round() as i32,
            options: presets
                .iter()
                .map(|(label, angle)| ((*angle * 10.0).round() as i32, (*label).to_owned()))
                .collect(),
            on_select: move |tenths| on_select(f64::from(tenths) / 10.0),
        }
    }
}

/// Collapsed exterior-profile card over the accepted sculpting specification.
#[component]
pub(crate) fn ExteriorProfileSection(
    profile: ExteriorProfileSpec,
    #[props(default)] resolved_height_mm: Option<f64>,
    editable: bool,
    send: Sender,
) -> Element {
    let preview = try_use_context::<CaseParametricPreviewController>();
    let count = active_feature_count(&profile);
    let violation = height_violation_notice(resolved_height_mm, profile.max_height_mm);
    let height_hint = resolved_height_summary(resolved_height_mm, profile.max_height_mm);
    let mut summary = format!("{:.1}° typing angle", profile.typing_angle_deg).replace(".0°", "°");
    if let Some(limit) = profile.max_height_mm.filter(|v| v.is_finite() && *v > 0.0) {
        summary.push_str(&format!(" · max {limit:.1} mm"));
    }
    if violation.is_some() {
        summary.push_str(" · over limit");
    }
    rsx! {
        PanelAccordion {
            title: "Exterior profile".to_owned(),
            summary,
            badge: (count > 0).then(|| format!("{count} active")),
            default_open: false,
            Fields { editable,
                {parametric_slider(
                    "Typing angle",
                    "°",
                    (0.0, Some(TYPING_ANGLE_MAX_DEG), 0.5),
                    profile.typing_angle_deg,
                    MechanicalPreviewPatch::TypingAngleDeg,
                    profile_commit(send, &profile, |next, value| *next = with_typing_angle(next, value)),
                    preview,
                )}
                {angle_preset_row(
                    "Quick typing angles",
                    profile.typing_angle_deg,
                    &TYPING_ANGLE_PRESETS,
                    profile_commit(send, &profile, |next, angle| *next = with_typing_angle(next, angle)),
                )}
                {parametric_slider(
                    "Tenting angle",
                    "°",
                    (-TENTING_ANGLE_MAX_DEG, Some(TENTING_ANGLE_MAX_DEG), 0.5),
                    profile.tenting_angle_deg,
                    MechanicalPreviewPatch::TentingAngleDeg,
                    profile_commit(send, &profile, |next, value| *next = with_tenting_angle(next, value)),
                    preview,
                )}
                {angle_preset_row(
                    "Quick tenting angles",
                    profile.tenting_angle_deg,
                    &TENTING_ANGLE_PRESETS,
                    profile_commit(send, &profile, |next, angle| *next = with_tenting_angle(next, angle)),
                )}
                ToggleField {
                    label: "Limit front chin height",
                    checked: profile.front_chin_height_mm.is_some(),
                    on_commit: profile_commit(send, &profile, |next, enabled| *next = with_front_chin(next, enabled)),
                }
                if let Some(chin) = profile.front_chin_height_mm {
                    {parametric_slider("Front chin height", "mm", (1.0, Some(40.0), 0.5), chin, |value| MechanicalPreviewPatch::FrontChinHeightMm(Some(value)), profile_commit(send, &profile, |next, value| next.front_chin_height_mm = Some(value)), preview)}
                }
                ToggleField {
                    label: "Limit maximum height",
                    checked: profile.max_height_mm.is_some(),
                    on_commit: profile_commit(send, &profile, move |next, enabled| *next = with_max_height_enabled(next, enabled, resolved_height_mm)),
                }
                if let Some(limit) = profile.max_height_mm {
                    {number_precision(
                        "Maximum height",
                        Some("mm"),
                        (MAX_HEIGHT_MIN_MM, None, 0.5),
                        2,
                        limit,
                        profile_commit(send, &profile, |next, value| *next = with_max_height_value(next, value)),
                    )}
                }
                if let Some(violation) = violation {
                    Alert { variant: AlertVariant::Destructive,
                        div { class: "grid min-w-0 gap-1",
                            strong { "{violation}" }
                            p { class: "m-0 text-xs", "Move the battery or raise the maximum height limit." }
                        }
                    }
                } else if let Some(hint) = height_hint {
                    p { class: "od-hint", "{hint}" }
                }
                div { class: "od-field-row",
                    {parametric_slider("Top chamfer", "mm", (0.0, Some(5.0), 0.1), profile.top_chamfer_mm, MechanicalPreviewPatch::TopChamferMm, profile_commit(send, &profile, |next, value| next.top_chamfer_mm = value), preview)}
                    {parametric_slider("Bottom chamfer", "mm", (0.0, Some(5.0), 0.1), profile.bottom_chamfer_mm, MechanicalPreviewPatch::BottomChamferMm, profile_commit(send, &profile, |next, value| next.bottom_chamfer_mm = value), preview)}
                }
                ToggleField {
                    label: "Cherry lip",
                    checked: profile.cherry_lip.is_some(),
                    on_commit: profile_commit(send, &profile, |next, enabled| *next = with_cherry_lip(next, enabled)),
                }
                if let Some(lip) = profile.cherry_lip.clone() {
                    {number("Lip height", "mm", (0.5, Some(10.0), 0.1), lip.height_mm, profile_commit(send, &profile, |next, value| {
                        if let Some(entry) = next.cherry_lip.as_mut() {
                            entry.height_mm = value;
                        }
                    }))}
                    div { class: "od-field-row",
                        {number("Lip depth", "mm", (0.5, Some(10.0), 0.1), lip.depth_mm, profile_commit(send, &profile, |next, value| {
                            if let Some(entry) = next.cherry_lip.as_mut() {
                                entry.depth_mm = value;
                            }
                        }))}
                        {number("Lip angle", "°", (5.0, Some(80.0), 1.0), lip.angle_deg, profile_commit(send, &profile, |next, value| {
                            if let Some(entry) = next.cherry_lip.as_mut() {
                                entry.angle_deg = value;
                            }
                        }))}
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

    #[test]
    fn max_height_helpers_round_up_validate_and_format_violations() {
        assert_eq!(default_max_height_mm(Some(18.34)), 18.4);
        assert_eq!(default_max_height_mm(Some(14.3)), 14.3);
        assert_eq!(default_max_height_mm(None), 20.0);

        let empty = ExteriorProfileSpec::default();
        let enabled = with_max_height_enabled(&empty, true, Some(18.34));
        assert_eq!(enabled.max_height_mm, Some(18.4));
        enabled.validate().expect("default max_height_mm is valid");
        assert_eq!(active_feature_count(&enabled), 1);

        let mut tuned = enabled.clone();
        tuned.max_height_mm = Some(19.25);
        assert_eq!(
            with_max_height_enabled(&tuned, true, Some(18.34)).max_height_mm,
            Some(19.25)
        );
        let disabled = with_max_height_enabled(&tuned, false, Some(18.34));
        assert!(disabled.max_height_mm.is_none());
        assert!(disabled.is_default());

        // Non-finite and non-positive values are ignored cleanly without corrupting valid limits.
        for bad in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
            assert_eq!(
                with_max_height_value(&tuned, bad).max_height_mm,
                Some(19.25)
            );
        }
        assert_eq!(
            with_max_height_value(&tuned, 17.5).max_height_mm,
            Some(17.5)
        );

        assert_eq!(
            height_violation_notice(Some(20.9), Some(20.0)).as_deref(),
            Some("Exceeds limit by 0.9 mm · needs 20.9 mm")
        );
        assert_eq!(
            height_violation_notice(Some(20.02), Some(20.0)).as_deref(),
            Some("Exceeds limit by 0.02 mm · needs 20.02 mm")
        );
        assert_eq!(
            height_violation_notice(Some(20.002), Some(20.0)).as_deref(),
            Some("Exceeds limit by 0.002 mm · needs 20.002 mm")
        );
        assert!(height_violation_notice(Some(20.0 + 5e-7), Some(20.0)).is_none());

        assert_eq!(
            resolved_height_summary(Some(18.0), None).as_deref(),
            Some("Resolved total: 18.0 mm · Automatic")
        );
        assert_eq!(
            resolved_height_summary(Some(18.0), Some(20.0)).as_deref(),
            Some("Resolved total: 18.0 mm · within 20 mm limit")
        );
        assert_eq!(
            resolved_height_summary(None, Some(20.5)).as_deref(),
            Some("Maximum total height capped at 20.5 mm")
        );
    }
}
