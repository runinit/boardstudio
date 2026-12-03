pub use crate::inspector_types::{CompanionPlacementOwner, CompanionPlacementProjection};
use crate::objects::LayoutWorkspaceState;
use boardstudio_model::model::{
    CompanionPlacementTarget, MirroredCompanionMode, MirroredCompanionTweak,
};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField, ToggleField};
use boardstudio_web_ui_shared::inspector_primitives::PanelAccordion;
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertDescription, AlertVariant},
    button::{Button, ButtonVariant},
    callout::{Callout, CalloutVariant},
};
use dioxus::prelude::*;

#[derive(Clone, Debug, PartialEq)]
pub struct CompanionPlacementAction {
    pub owner: CompanionPlacementOwner,
    pub pair_id: String,
    pub targets: Vec<CompanionPlacementTarget>,
    pub mode: MirroredCompanionMode,
    pub tweak: Option<MirroredCompanionTweak>,
}

#[derive(Props, Clone, PartialEq)]
pub struct CompanionPlacementInspectorProps {
    pub projection: CompanionPlacementProjection,
    pub on_apply: EventHandler<CompanionPlacementAction>,
}

#[component]
pub fn CompanionPlacementInspector(props: CompanionPlacementInspectorProps) -> Element {
    let owner = crate::use_owner_generation(&props.projection.owner);
    let layout_state = use_context::<LayoutWorkspaceState>();
    let feedback = layout_state.companion_placement_error();
    let mut submitted = use_signal(|| None);
    let error = move || {
        if submitted() == Some(owner) {
            feedback()
        } else {
            None
        }
    };
    let p = &props.projection;
    let (mode, set_mode) = use_placement_field(
        owner,
        if p.mixed_mode {
            String::new()
        } else {
            p.mode.map(mode_value).unwrap_or_default()
        },
    );
    let (pair_default, set_pair_default) = use_placement_field(owner, false);
    let accepted_tweak = |value| if p.mixed_tweak { f64::NAN } else { value };
    let (x, set_x) = use_placement_field(owner, accepted_tweak(p.tweak.map_or(0.0, |t| t.x)));
    let (y, set_y) = use_placement_field(owner, accepted_tweak(p.tweak.map_or(0.0, |t| t.y)));
    let (rotation, set_rotation) =
        use_placement_field(owner, accepted_tweak(p.tweak.map_or(0.0, |t| t.rotation)));
    let selected_mode = parse_mode(&mode());
    let wants_tweak = selected_mode == Some(MirroredCompanionMode::LiteralMirrorWithTweak);
    let tweak = wants_tweak.then(|| MirroredCompanionTweak {
        x: x(),
        y: y(),
        rotation: rotation(),
    });
    let valid_tweak =
        tweak.is_none_or(|t| t.x.is_finite() && t.y.is_finite() && t.rotation.is_finite());
    let pair_tweak_refusal = pair_default() && tweak.is_some();
    let disabled_reason = props.projection.disabled_reason;
    let can_apply = disabled_reason.is_none()
        && !props.projection.targets.is_empty()
        && selected_mode.is_some()
        && valid_tweak
        && !pair_tweak_refusal;
    let summary = match selected_mode {
        Some(MirroredCompanionMode::LiteralMirror) if !props.projection.mixed_mode => {
            "Literal mirror"
        }
        Some(MirroredCompanionMode::DuplicatePosition) if !props.projection.mixed_mode => {
            "Duplicate position"
        }
        Some(MirroredCompanionMode::LiteralMirrorWithTweak) if !props.projection.mixed_mode => {
            "Mirror with tweak"
        }
        _ => "Mixed",
    };
    let (proj, on_apply) = (props.projection.clone(), props.on_apply);
    rsx! {
        PanelAccordion { title: "Companion placement", badge: summary, default_open: false,
            SelectField::<String> {
                label: "Mode".to_owned(), value: mode(), disabled: disabled_reason.is_some(),
                options: vec![
                    ("".into(), "Mixed values".into()),
                    ("literal-mirror".into(), "Literal mirror".into()),
                    ("duplicate-position".into(), "Duplicate position".into()),
                    ("literal-mirror-with-tweak".into(), "Mirror with tweak".into()),
                ],
                on_commit: set_mode,
            }
            if let Some(reason) = disabled_reason {
                div { role: "status", Callout { variant: CalloutVariant::Info, "{reason}" } }
            } else {
                if wants_tweak {
                    NumericField { label: "X tweak".to_owned(), unit: "mm", value: x(), mixed: props.projection.mixed_tweak && !x().is_finite(), on_commit: set_x }
                    NumericField { label: "Y tweak".to_owned(), unit: "mm", value: y(), mixed: props.projection.mixed_tweak && !y().is_finite(), on_commit: set_y }
                    NumericField { label: "Rotation tweak".to_owned(), unit: "°", value: rotation(), mixed: props.projection.mixed_tweak && !rotation().is_finite(), on_commit: set_rotation }
                }
                ToggleField { label: "Also set the pair default".to_owned(), checked: pair_default(), on_commit: set_pair_default }
                if pair_tweak_refusal {
                    div { role: "status", Callout { variant: CalloutVariant::Info, "Pair defaults cannot carry a position tweak." } }
                }
            }
            if let Some(msg) = error() { Alert { variant: AlertVariant::Destructive, AlertDescription { "{msg}" } } }
            if disabled_reason.is_none() {
                Button {
                    variant: ButtonVariant::Secondary, button_type: "button", disabled: !can_apply,
                    onclick: move |_| {
                        let Some(mode) = parse_mode(&mode()) else { return; };
                        let mut targets = proj.targets.clone();
                        if pair_default() { targets.push(CompanionPlacementTarget::Pair); }
                        targets.sort_unstable_by_key(|t| serde_json::to_string(t).unwrap_or_default());
                        targets.dedup();
                        let tw = (mode == MirroredCompanionMode::LiteralMirrorWithTweak)
                            .then(|| MirroredCompanionTweak { x: x(), y: y(), rotation: rotation() });
                        if tw.is_some_and(|t| !t.x.is_finite() || !t.y.is_finite() || !t.rotation.is_finite()) || (pair_default() && tw.is_some()) { return; }
                        on_apply.call(CompanionPlacementAction { owner: proj.owner.clone(), pair_id: proj.pair_id.clone(), targets, mode, tweak: tw });
                        submitted.set(Some(owner));
                    },
                    "Apply placement"
                }
            }
        }
    }
}

fn use_placement_field<T: Clone + 'static>(
    owner: u64,
    initial: T,
) -> (impl Fn() -> T + Copy + use<T>, EventHandler<T>) {
    let mut edit = use_signal(|| None::<(u64, T)>);
    let baseline = use_callback(move |()| initial.clone());
    let value = move || {
        edit()
            .filter(|(g, _)| *g == owner)
            .map_or_else(|| baseline.call(()), |(_, value)| value)
    };
    (
        value,
        use_callback(move |next| edit.set(Some((owner, next)))),
    )
}

fn mode_value(mode: MirroredCompanionMode) -> String {
    match mode {
        MirroredCompanionMode::LiteralMirror => "literal-mirror",
        MirroredCompanionMode::DuplicatePosition => "duplicate-position",
        MirroredCompanionMode::LiteralMirrorWithTweak => "literal-mirror-with-tweak",
    }
    .into()
}

fn parse_mode(value: &str) -> Option<MirroredCompanionMode> {
    match value {
        "literal-mirror" => Some(MirroredCompanionMode::LiteralMirror),
        "duplicate-position" => Some(MirroredCompanionMode::DuplicatePosition),
        "literal-mirror-with-tweak" => Some(MirroredCompanionMode::LiteralMirrorWithTweak),
        _ => None,
    }
}
