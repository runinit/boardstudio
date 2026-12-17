pub use crate::inspector_types::{CompanionPlacementOwner, CompanionPlacementProjection};
use crate::objects::LayoutWorkspaceState;
use boardstudio_model::model::MirroredCompanionTweak;
use boardstudio_web_ui_shared::inspector_fields::NumericField;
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
    pub mirror_ids: Vec<String>,
    pub tweak: MirroredCompanionTweak,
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
    let accepted_tweak = |value| if p.mixed_tweak { f64::NAN } else { value };
    let (x, set_x) = use_placement_field(owner, accepted_tweak(p.tweak.map_or(0.0, |t| t.x)));
    let (y, set_y) = use_placement_field(owner, accepted_tweak(p.tweak.map_or(0.0, |t| t.y)));
    let (rotation, set_rotation) =
        use_placement_field(owner, accepted_tweak(p.tweak.map_or(0.0, |t| t.rotation)));
    let tweak = MirroredCompanionTweak {
        x: x(),
        y: y(),
        rotation: rotation(),
    };
    let valid_tweak = tweak.x.is_finite() && tweak.y.is_finite() && tweak.rotation.is_finite();
    let disabled_reason = props.projection.disabled_reason;
    let can_apply =
        disabled_reason.is_none() && !props.projection.mirror_ids.is_empty() && valid_tweak;
    let summary = if p.mixed_tweak {
        "Mixed"
    } else if p.tweak.is_some() {
        "Tweaked"
    } else {
        "Default"
    };
    let (proj, on_apply) = (props.projection.clone(), props.on_apply);
    rsx! {
        PanelAccordion { title: "Companion placement", badge: summary, default_open: false,
            if let Some(reason) = disabled_reason {
                div { role: "status", Callout { variant: CalloutVariant::Info, "{reason}" } }
            } else {
                NumericField { label: "X tweak".to_owned(), unit: "mm", value: x(), mixed: props.projection.mixed_tweak && !x().is_finite(), on_commit: set_x }
                NumericField { label: "Y tweak".to_owned(), unit: "mm", value: y(), mixed: props.projection.mixed_tweak && !y().is_finite(), on_commit: set_y }
                NumericField { label: "Rotation tweak".to_owned(), unit: "°", value: rotation(), mixed: props.projection.mixed_tweak && !rotation().is_finite(), on_commit: set_rotation }
            }
            if let Some(msg) = error() { Alert { variant: AlertVariant::Destructive, AlertDescription { "{msg}" } } }
            if disabled_reason.is_none() {
                Button {
                    variant: ButtonVariant::Secondary, disabled: !can_apply,
                    onclick: move |_| {
                        let mut mirror_ids = proj.mirror_ids.clone();
                        mirror_ids.sort_unstable();
                        mirror_ids.dedup();
                        let tweak = MirroredCompanionTweak { x: x(), y: y(), rotation: rotation() };
                        if mirror_ids.is_empty() || !tweak.x.is_finite() || !tweak.y.is_finite() || !tweak.rotation.is_finite() {
                            return;
                        }
                        on_apply.call(CompanionPlacementAction { owner: proj.owner.clone(), pair_id: proj.pair_id.clone(), mirror_ids, tweak });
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
