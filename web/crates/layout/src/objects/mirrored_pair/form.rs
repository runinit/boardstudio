//! Private form component and shared types for the mirrored-pair setup.
use super::super::matrix_preparation::matrix_dimensions_valid;
use super::super::matrix_setup_fields::{
    MatrixAssemblyPicker, MatrixDimensionSliders, MatrixPreview, matrix_setup_preset,
    parse_matrix_dimensions,
};
use super::super::workspace_state::MirroredPairOwner;
use crate::matrix_setup_operation::MatrixSetupPreset;
use boardstudio_web_ui_shared::inspector_fields::{NumericField, TextCommitField};
use boardstudio_web_ui_shared::keyboard::stop_space_pan;
use boardstudio_web_ui_shared::ui::{alert::*, button::*, callout::*};
use dioxus::prelude::*;
use std::collections::HashSet;

#[derive(Clone, Copy)]
pub(in crate::objects) struct MatrixFieldSignals {
    pub rows: Signal<String>,
    pub columns: Signal<String>,
    pub row_slider: Signal<Option<f64>>,
    pub column_slider: Signal<Option<f64>>,
    pub family: Signal<Option<HashSet<usize>>>,
    pub mounting: Signal<Option<HashSet<usize>>>,
    pub lighting: Signal<Option<HashSet<usize>>>,
}

impl MatrixFieldSignals {
    pub(in crate::objects) fn new(rows: String, columns: String, c: (bool, bool, bool)) -> Self {
        let parse = |s: &str, max: f64, def: f64| {
            s.trim()
                .parse::<f64>()
                .ok()
                .filter(|v| (1.0..=max).contains(v))
                .unwrap_or(def)
        };
        let (r, col) = (parse(&rows, 12.0, 5.0), parse(&columns, 18.0, 6.0));
        Self {
            rows: Signal::new(rows),
            columns: Signal::new(columns),
            row_slider: Signal::new(Some(r)),
            column_slider: Signal::new(Some(col)),
            family: Signal::new(Some(HashSet::from([usize::from(c.0)]))),
            mounting: Signal::new(Some(HashSet::from([usize::from(c.1)]))),
            lighting: Signal::new(Some(HashSet::from([usize::from(c.2)]))),
        }
    }
    pub(in crate::objects) fn preset(self) -> MatrixSetupPreset {
        let on = |s: Signal<Option<HashSet<usize>>>| s().is_some_and(|c| c.contains(&1));
        matrix_setup_preset(on(self.family), on(self.mounting), on(self.lighting))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MirroredPairRequest {
    pub owner: MirroredPairOwner,
    pub left_name: String,
    pub right_name: String,
    pub rows: u32,
    pub columns: u32,
    pub preset: MatrixSetupPreset,
    pub gap_mm: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirroredPairFormProjection {
    pub owner: MirroredPairOwner,
    pub values: MirroredPairFormValues,
    pub editable: bool,
    pub error: Option<String>,
    pub status: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirroredPairFormValues {
    pub left_name: String,
    pub right_name: String,
    pub rows: String,
    pub columns: String,
    pub preset: MatrixSetupPreset,
    pub gap_mm: String,
}

impl Default for MirroredPairFormValues {
    fn default() -> Self {
        Self {
            left_name: "Left half".into(),
            right_name: "Right half".into(),
            rows: "3".into(),
            columns: "5".into(),
            preset: MatrixSetupPreset::MxSolder,
            gap_mm: "40".into(),
        }
    }
}

#[derive(Props, Clone, PartialEq)]
pub struct MirroredPairFormProps {
    pub projection: MirroredPairFormProjection,
    pub on_cancel: EventHandler<MirroredPairOwner>,
    pub on_preview: EventHandler<MirroredPairRequest>,
}

#[component]
pub fn MirroredPairForm(props: MirroredPairFormProps) -> Element {
    let v = props.projection.values.clone();
    let mut text = use_signal(|| (v.left_name, v.right_name, v.gap_mm));
    let f = use_hook(|| MatrixFieldSignals::new(v.rows, v.columns, preset_choices(v.preset)));
    let (rv, cv, (left, right, gap), preset) = ((f.rows)(), (f.columns)(), text(), f.preset());
    let gap_mm = gap
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0);
    let dims = parse_matrix_dimensions(&rv, &cv);
    let can_preview = props.projection.editable
        && dims.zip(gap_mm).is_some_and(|((rows, cols), g)| {
            valid_pair_inputs(&left, &right, matrix_dimensions_valid(rows, cols), g)
        });
    let (owner, on_preview, on_cancel) = (
        props.projection.owner.clone(),
        props.on_preview,
        props.on_cancel,
    );
    let (so, sl, sr) = (owner.clone(), left.clone(), right.clone());
    let sid = dioxus::core::current_scope_id().0;
    let dis = (!props.projection.editable).then(|| "Placement is unavailable".to_owned());
    rsx! {
        section {
            class: "pointer-events-auto relative box-border flex max-h-full w-[min(380px,100%)] flex-col gap-0 overflow-y-auto rounded-md border border-border-strong bg-card p-6 text-foreground shadow-md max-[760px]:w-[min(380px,calc(100%-8px))] max-[760px]:p-[18px]",
            aria_label: "New mirrored pair", onkeydown: stop_space_pan,
            header { class: "flex items-baseline justify-between gap-2 [&_h2]:m-0 [&_h2]:text-xl!", h2 { "Mirrored pair" } }
            p { class: "mt-2.5 mb-5 text-[13px] leading-normal text-muted-foreground", "Linked key assemblies, diode settings and components. Substitute a component on either half when needed." }
            form {
                class: "grid gap-2",
                onsubmit: move |e: FormEvent| {
                    e.prevent_default();
                    let (Some((rows, columns)), Some(gap_mm)) = (dims, gap_mm) else { return; };
                    if valid_pair_inputs(&sl, &sr, matrix_dimensions_valid(rows, columns), gap_mm) {
                        on_preview.call(MirroredPairRequest {
                            owner: so.clone(),
                            left_name: sl.trim().to_owned(),
                            right_name: sr.trim().to_owned(),
                            rows,
                            columns,
                            preset,
                            gap_mm,
                        });
                    }
                },
                div { class: "grid grid-cols-2 gap-x-4 gap-y-3", role: "group", aria_label: "Mirrored pair dimensions",
                    TextCommitField { label: "Left layout", value: left, id: format!("layout-input-{sid}-left"), aria_label: "Left layout name", disabled_reason: dis.clone(), on_commit: move |n| text.write().0 = n }
                    TextCommitField { label: "Right layout", value: right, id: format!("layout-input-{sid}-right"), aria_label: "Right layout name", disabled_reason: dis.clone(), on_commit: move |n| text.write().1 = n }
                }
                MatrixDimensionSliders { rows: f.rows, columns: f.columns, row_slider: f.row_slider, column_slider: f.column_slider, rows_label: "Rows per half", columns_label: "Columns per half", editable: props.projection.editable }
                MatrixAssemblyPicker { family: f.family, mounting: f.mounting, lighting: f.lighting, editable: props.projection.editable }
                MatrixPreview { rows: rv, columns: cv }
                NumericField { label: "Gap between key edges", unit: "mm", value: gap_mm.unwrap_or(0.0), min: 0.0, id: format!("layout-input-{sid}-gap"), aria_label: "Gap between key edges (mm)", disabled_reason: dis, on_commit: move |n: f64| text.write().2 = n.to_string() }
                p { class: "mt-2.5 mb-5 border-t border-border pt-3.5 text-[13px] leading-normal text-muted-foreground", "Edit either half to update both. Unlink in the inspector for independent geometry." }
                if let Some(error) = props.projection.error.clone() { Alert { variant: AlertVariant::Destructive, AlertDescription { "{error}" } } }
                if let Some(status) = props.projection.status.clone() { div { role: "status", Callout { variant: CalloutVariant::Info, "{status}" } } }
                footer { class: "flex justify-end gap-2",
                    Button { variant: ButtonVariant::Secondary, button_type: "button", onclick: move |_| on_cancel.call(owner.clone()), "Cancel" }
                    Button { variant: ButtonVariant::Secondary, button_type: "submit", disabled: !can_preview, "Preview placement" }
                }
            }
        }
    }
}

fn preset_choices(p: MatrixSetupPreset) -> (bool, bool, bool) {
    use MatrixSetupPreset::*;
    (
        matches!(p, ChocSolder | ChocHotswap | ChocRgb | ChocHotswapRgb),
        matches!(p, MxHotswap | ChocHotswap | MxHotswapRgb | ChocHotswapRgb),
        matches!(p, MxRgb | ChocRgb | MxHotswapRgb | ChocHotswapRgb),
    )
}

pub(super) fn valid_pair_inputs(left: &str, right: &str, dims_valid: bool, gap_mm: f64) -> bool {
    let (l, r) = (left.trim(), right.trim());
    dims_valid && !l.is_empty() && !r.is_empty() && l != r && gap_mm.is_finite() && gap_mm >= 0.0
}
