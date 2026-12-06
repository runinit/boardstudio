use crate::footprint_graphics::Graphic;
use crate::parts_preview::PartsPreviewRecipeMember;
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_model::model::{EnvelopeOrigin, Pad, PartDefinition, Side, Vec2};
use boardstudio_web_ui_model::PtrRc;
use dioxus::prelude::{Signal, WritableExt};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
};

/// Stage preview mode for the Parts workspace: single 2D footprint, single 3D
/// model, or side-by-side Split view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PartsViewMode {
    #[default]
    Footprint2D,
    Model3D,
    Split,
}

impl PartsViewMode {
    #[must_use]
    pub const fn shows_2d(self) -> bool {
        matches!(self, Self::Footprint2D | Self::Split)
    }

    #[must_use]
    pub const fn shows_3d(self) -> bool {
        matches!(self, Self::Model3D | Self::Split)
    }

    #[must_use]
    pub const fn data_mode(self) -> &'static str {
        match self {
            Self::Footprint2D => "2d",
            Self::Model3D => "3d",
            Self::Split => "split",
        }
    }
}

/// Stage-scoped 2D/3D/Split mode ownership for the Parts main-stage preview.
///
/// Provided ONLY around the main-stage `PartsPreviewWorkspace` inside
/// `PartsWorkspace` — never around `PartsInspectorPanel`. `PartsPreviewPanel`
/// reads it via `try_use_context`: `Some` means the workspace's
/// `CanvasBottomDock` owns the `2D | 3D | Split` switch, `None` means an
/// embedded inline preview (e.g. in `PartsInspectorPanel`) keeps its own local
/// toggle.
#[derive(Clone, Copy)]
pub(crate) struct PartsDockViewMode(pub Signal<PartsViewMode>);

/// Effective view mode: the dock-owned mode wins when provided, otherwise the
/// embedded inline preview keeps its own local 2D/3D toggle state.
pub(crate) fn effective_view_mode(
    dock_mode: Option<PartsViewMode>,
    local_show_3d: bool,
) -> PartsViewMode {
    dock_mode.unwrap_or(if local_show_3d {
        PartsViewMode::Model3D
    } else {
        PartsViewMode::Footprint2D
    })
}

/// Footprint dimension readouts shown beneath the Footprint pane heading.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FootprintDimensions {
    pub(crate) cutout: Option<String>,
    pub(crate) courtyard: Option<String>,
    pub(crate) plate_gap: Option<String>,
}

fn contour_span(points: &[Vec2]) -> Option<(f64, f64)> {
    let first = points.first()?;
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (first.x, first.x, first.y, first.y);
    for pt in &points[1..] {
        min_x = min_x.min(pt.x);
        max_x = max_x.max(pt.x);
        min_y = min_y.min(pt.y);
        max_y = max_y.max(pt.y);
    }
    let w = max_x - min_x;
    let h = max_y - min_y;
    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some((w, h))
}

pub(crate) fn footprint_dimensions(
    definition: &PartDefinition,
    preset_cutout: Option<&str>,
) -> FootprintDimensions {
    let profile = definition.mechanical_profile.as_ref();
    let cutout = profile
        .and_then(|p| p.cutouts.first())
        .and_then(|c| contour_span(c))
        .map(|(w, h)| format!("{w:.1} × {h:.1} mm"))
        .or_else(|| preset_cutout.map(str::to_owned))
        .or_else(|| {
            let family = profile.and_then(|p| p.switch_family).or_else(|| {
                boardstudio_core_mechanical::mechanical::generator_switch_family(definition, None)
            })?;
            Some(match family {
                boardstudio_model::model::MechanicalSwitchFamily::Mx
                | boardstudio_model::model::MechanicalSwitchFamily::GateronLowProfile => {
                    "14.0 × 14.0 mm".to_owned()
                }
                boardstudio_model::model::MechanicalSwitchFamily::ChocV1
                | boardstudio_model::model::MechanicalSwitchFamily::ChocV2 => {
                    "13.8 × 13.8 mm".to_owned()
                }
            })
        });
    let courtyard = contour_span(&definition.courtyard).map(|(w, h)| format!("{w:.1} × {h:.1} mm"));
    let plate_gap = profile
        .and_then(|p| {
            (p.plate_to_pcb.is_finite() && p.plate_to_pcb > 0.0).then_some(p.plate_to_pcb)
        })
        .map(|gap| format!("{gap:.2} mm"));
    FootprintDimensions {
        cutout,
        courtyard,
        plate_gap,
    }
}

/// Reset the preview to 2D when the selected definition or its preview
/// activation changes, so switching parts never leaks a stale 3D lease.
pub(crate) fn should_reset_preview_mode(
    previous: Option<(&str, u64)>,
    current: (&str, u64),
) -> bool {
    previous.is_some_and(|(id, activation)| id != current.0 || activation != current.1)
}

/// The dock offers the `2D | 3D` switch for footprint/assembly previews. A
/// selected module source preview has no 2D/3D toggle, so the dock omits both
/// the view mode and its handler there.
pub(crate) fn parts_stage_offers_view_switch(
    selected: Option<(Option<Scope>, String)>,
    scope: &Scope,
) -> bool {
    !selected.is_some_and(|(selected_scope, id)| {
        selected_scope.as_ref() == Some(scope) && id.starts_with("module:")
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StageLayersSnapshot {
    pub(crate) definition_id: String,
    pub(crate) layers: Vec<PreviewLayer>,
}

/// Stage-scoped view-layers ownership provided ONLY around `PartsPreviewWorkspace`
/// so `stage_toolbar` (`View` shelf) displays and toggles `Preview layers`.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PartsStageViewLayers {
    pub(crate) layers: Signal<StageLayersSnapshot>,
    pub(crate) visibility: Signal<Visibility>,
}

pub(crate) fn toggle_layer_in(
    mut visibility: Signal<Visibility>,
    definition_id: &str,
    layer_id: &str,
) {
    let mut next = (visibility)();
    if next.definition_id != definition_id {
        next.definition_id = definition_id.to_owned();
        next.hidden.clear();
    }
    if !next.hidden.insert(layer_id.to_owned()) {
        next.hidden.remove(layer_id);
    }
    visibility.set(next);
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PreviewLayer {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) group: &'static str,
}

#[derive(Clone, Debug)]
pub(crate) struct PreviewOutline {
    pub(crate) label: &'static str,
    pub(crate) points: Vec<Vec2>,
}

#[derive(Clone, Debug)]
pub(crate) struct PreviewGeometry {
    pub(crate) definition: PartDefinition,
    pub(crate) drawings: Rc<Vec<Graphic>>,
    pub(crate) outline: Option<PreviewOutline>,
    pub(crate) at: Vec2,
    pub(crate) rotation: f64,
    pub(crate) side: Side,
}

pub(crate) fn preview_layers(
    definition: &PartDefinition,
    drawings: &[Graphic],
    outline: Option<&PreviewOutline>,
    part_side: &Side,
) -> Vec<PreviewLayer> {
    let mut copper = BTreeSet::new();
    for pad in &definition.pads {
        copper.insert(copper_id(pad, definition, part_side));
    }
    let mut layers = Vec::new();
    for id in ["copper:F.Cu", "copper:B.Cu"] {
        if copper.contains(id) {
            layers.push(PreviewLayer {
                id: id.into(),
                label: id.trim_start_matches("copper:").into(),
                group: "Footprint",
            });
        }
    }
    let graphics = drawings
        .iter()
        .map(|graphic| graphic.layer.clone())
        .collect::<BTreeSet<_>>();
    for layer in graphics {
        layers.push(PreviewLayer {
            id: format!("graphics:{layer}"),
            label: layer,
            group: "Footprint",
        });
    }
    if let Some(outline) = outline {
        layers.push(PreviewLayer {
            id: format!("outline:{}", outline.label),
            label: outline.label.into(),
            group: "Footprint",
        });
    }
    if definition
        .pads
        .iter()
        .any(|pad| pad.drill.is_some_and(|drill| drill > 0.0))
    {
        layers.push(PreviewLayer {
            id: "drills".into(),
            label: "Drills".into(),
            group: "Footprint",
        });
    }
    if !definition.pads.is_empty() {
        layers.push(PreviewLayer {
            id: "pad-labels".into(),
            label: "Pad numbers".into(),
            group: "Footprint",
        });
    }
    layers.push(PreviewLayer {
        id: "part:0".into(),
        label: boardstudio_web_catalogue::catalogue::preferred_label(definition).into(),
        group: "Parts",
    });
    layers
}

pub(crate) fn copper_id(pad: &Pad, definition: &PartDefinition, part_side: &Side) -> String {
    let side = pad.side.as_ref().map_or_else(
        || {
            let configured_back = definition
                .generator
                .as_ref()
                .and_then(|generator| generator.parameters.get("side"))
                .and_then(serde_json::Value::as_str)
                == Some("B");
            if configured_back {
                "copper:B.Cu"
            } else {
                match part_side {
                    Side::Back => "copper:B.Cu",
                    Side::Front => "copper:F.Cu",
                }
            }
        },
        |side| match side {
            Side::Back => "copper:B.Cu",
            Side::Front => "copper:F.Cu",
        },
    );
    side.into()
}

pub(crate) fn recipe_view_box(members: &[PreviewGeometry]) -> Option<String> {
    let mut complete = Bounds::default();
    for member in members {
        let mut local = Bounds::default();
        if member
            .outline
            .as_ref()
            .is_some_and(|outline| outline.label == "Courtyard")
        {
            for point in &member.definition.courtyard {
                local.include(point.x, point.y);
            }
        }
        if let Some(outline) = member.outline.as_ref() {
            for point in &outline.points {
                local.include(point.x, point.y);
            }
        }
        for pad in &member.definition.pads {
            for x in [-pad.size.x / 2.0, pad.size.x / 2.0] {
                for y in [-pad.size.y / 2.0, pad.size.y / 2.0] {
                    local.include_transformed(x, y, pad.at, pad.rotation.unwrap_or(0.0));
                }
            }
        }
        for graphic in member.drawings.iter() {
            // `footprint_forms::point` already converts native Y into the preview
            // frame. GraphicElement consumes that value under the one outer flip.
            local.include_graphic(graphic);
        }
        let Some((min_x, min_y, max_x, max_y)) = local.finish() else {
            continue;
        };
        for x in [min_x, max_x] {
            for y in [min_y, max_y] {
                complete.include_transformed(x, y, member.at, member.rotation);
            }
        }
    }
    // Match the reference's empty source-backed library surface. A zero-size
    // viewBox represents no geometry and deliberately adds no synthetic point.
    let Some(_) = complete.finish() else {
        return Some("0 0 0 0".into());
    };
    complete.include(0.0, 0.0);
    let (min_x, min_y, max_x, max_y) = complete.finish()?;
    let margin = 3.0;
    Some(format!(
        "{:.3} {:.3} {:.3} {:.3}",
        min_x - margin,
        -(max_y + margin),
        max_x - min_x + margin * 2.0,
        max_y - min_y + margin * 2.0
    ))
}

/// [`footprint_graphics::Bounds2D`] alias so pad corners, graphics and the
/// origin point accumulate identically on native and wasm targets.
type Bounds = crate::footprint_graphics::Bounds2D;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PreviewInput {
    pub(super) scope: Option<Scope>,
    pub(super) snapshot_token: SnapshotToken,
    pub(super) definition_id: String,
    pub(super) definition_json: String,
    pub(super) recipe_identity: String,
    pub(super) selection_generation: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PreviewOwner {
    pub(super) input: PreviewInput,
    pub(super) generation: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Visibility {
    pub(super) definition_id: String,
    pub(super) hidden: BTreeSet<String>,
}

pub(super) fn next_preview_owner(
    last_input: &Rc<RefCell<Option<PreviewInput>>>,
    generation_counter: &Rc<Cell<u64>>,
    input: PreviewInput,
) -> PreviewOwner {
    let mut previous = last_input.borrow_mut();
    if previous.as_ref() != Some(&input) {
        generation_counter.set(generation_counter.get().wrapping_add(1));
        *previous = Some(input.clone());
    }
    PreviewOwner {
        input,
        generation: generation_counter.get(),
    }
}

pub(super) fn valid_size(size: Vec2) -> Option<Vec2> {
    (size.x.is_finite() && size.y.is_finite() && size.x > 0.0 && size.y > 0.0).then_some(size)
}

pub(super) fn keycap_size(
    definition: &PartDefinition,
    defaults: (Option<f64>, Option<f64>, Option<bool>),
) -> Option<Vec2> {
    let saved = definition.keycap.and_then(valid_size);
    let authored = definition
        .envelope_source
        .as_ref()
        .is_none_or(|source| source.keycap == Some(EnvelopeOrigin::Authored));
    if authored && let Some(saved) = saved {
        return Some(saved);
    }

    let parameters = definition
        .generator
        .as_ref()
        .map(|generator| &generator.parameters);
    let width = parameters
        .and_then(|parameters| parameters.get("keycap_width"))
        .and_then(serde_json::Value::as_f64)
        .or(defaults.0);
    let height = parameters
        .and_then(|parameters| parameters.get("keycap_height"))
        .and_then(serde_json::Value::as_f64)
        .or(defaults.1);
    let generated = width
        .zip(height)
        .map(|(x, y)| Vec2 { x, y })
        .and_then(valid_size);
    generated.or(saved)
}

pub(super) fn include_keycap(
    definition: &PartDefinition,
    defaults: (Option<f64>, Option<f64>, Option<bool>),
) -> bool {
    definition
        .generator
        .as_ref()
        .and_then(|generator| generator.parameters.get("include_keycap"))
        .and_then(serde_json::Value::as_bool)
        .or(defaults.2)
        .unwrap_or(true)
}

pub(super) fn owner_is_current(captured: &PreviewOwner, current: &PreviewOwner) -> bool {
    captured == current
}

pub(super) fn visible_hidden(definition_id: &str, visibility: &Visibility) -> BTreeSet<String> {
    if visibility.definition_id == definition_id {
        visibility.hidden.clone()
    } else {
        BTreeSet::new()
    }
}

#[derive(Clone, Debug)]
pub(super) enum PreviewFailure {
    Unsupported,
    Failed(String),
}

#[derive(Clone, Debug)]
pub(super) struct PreviewContent {
    pub(super) members: Vec<PreviewGeometry>,
    pub(super) layers: Vec<PreviewLayer>,
    pub(super) view_box: String,
}

/// Memo dependencies of one preview request: `(scope, snapshot_token,
/// definition, recipe_identity, recipe, selection_generation, use_fallback_recipe)`.
pub(super) type PreviewInputDeps = (
    Option<Scope>,
    SnapshotToken,
    Option<PtrRc<PartDefinition>>,
    String,
    Vec<PartsPreviewRecipeMember>,
    u64,
    bool,
);

/// Source identity of one preview request plus the recipe it renders. The
/// definition and recipe are serialized into the identity so any content change
/// advances `next_preview_owner`'s generation. An empty, settled recipe falls
/// back to previewing the selected definition alone.
pub(super) fn preview_input(
    (
        scope,
        snapshot_token,
        definition,
        recipe_identity,
        recipe,
        selection_generation,
        use_fallback_recipe,
    ): PreviewInputDeps,
) -> (PreviewInput, Rc<Vec<PartsPreviewRecipeMember>>) {
    let definition = definition.as_deref();
    let recipe = if use_fallback_recipe {
        definition
            .map(|definition| PartsPreviewRecipeMember {
                id: "switch".into(),
                definition: definition.clone(),
                assets: Vec::new(),
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
                side: Side::Front,
                generator_parameters: Default::default(),
            })
            .into_iter()
            .collect()
    } else {
        recipe
    };
    let input = PreviewInput {
        scope,
        snapshot_token,
        definition_id: definition.map_or_else(String::new, |definition| definition.id.clone()),
        definition_json: definition
            .and_then(|definition| serde_json::to_string(definition).ok())
            .unwrap_or_default(),
        recipe_identity: format!(
            "{}:{}",
            recipe_identity,
            serde_json::to_string(&recipe).unwrap_or_default()
        ),
        selection_generation,
    };
    (input, Rc::new(recipe))
}

/// Projects an owner-tagged async result onto the current owner; a result
/// captured for any other generation is never shown.
pub(super) fn current_result<T>(
    state: Option<(PreviewOwner, T)>,
    current: &PreviewOwner,
) -> Option<T> {
    state
        .filter(|(owner, _)| owner_is_current(owner, current))
        .map(|(_, result)| result)
}

/// Layers the stage toolbar may show: only a ready 2D preview publishes any.
pub(super) fn published_stage_layers(
    definition: Option<&PartDefinition>,
    show_2d: bool,
    matching: Option<&Result<PreviewContent, PreviewFailure>>,
) -> StageLayersSnapshot {
    match (definition, show_2d, matching) {
        (Some(definition), true, Some(Ok(content))) => StageLayersSnapshot {
            definition_id: definition.id.clone(),
            layers: content.layers.clone(),
        },
        _ => StageLayersSnapshot::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::test_fixtures::{definition, pad};
    use super::*;
    use crate::footprint_graphics::Shape;
    use boardstudio_application::SessionEpoch;
    use boardstudio_model::model::{EnvelopeSource, Side};
    #[test]
    fn stale_async_result_and_hidden_layers_never_cross_definitions() {
        let input_a = PreviewInput {
            selection_generation: 1,
            scope: Some(Scope {
                session_epoch: SessionEpoch(4),
                scope_epoch: 0,
                document_id: "doc-a".into(),
                board_id: "board-a".into(),
                instance_id: None,
            }),
            snapshot_token: SnapshotToken(7),
            definition_id: "generator:ceoloide/switch_mx".into(),
            definition_json: String::new(),
            recipe_identity: String::new(),
        };
        let last_input = Rc::new(RefCell::new(None));
        let generation_counter = Rc::new(Cell::new(0));
        let first_a = next_preview_owner(&last_input, &generation_counter, input_a.clone());
        assert_eq!(
            next_preview_owner(&last_input, &generation_counter, input_a.clone()),
            first_a,
            "an ordinary repaint of the same accepted resource keeps its generation"
        );
        let input_b = PreviewInput {
            definition_id: "generator:ceoloide/encoder".into(),
            ..input_a.clone()
        };
        let _b = next_preview_owner(&last_input, &generation_counter, input_b);
        let second_a = next_preview_owner(&last_input, &generation_counter, input_a.clone());
        assert_eq!(first_a.generation, 1);
        assert_eq!(second_a.generation, 3);
        assert!(!owner_is_current(&first_a, &second_a));

        let mut other_scope = input_a.clone();
        other_scope.scope.as_mut().unwrap().instance_id = Some("right".into());
        let scoped_owner = next_preview_owner(&last_input, &generation_counter, other_scope);
        let returned_a = next_preview_owner(&last_input, &generation_counter, input_a);
        assert_eq!(scoped_owner.generation, 4);
        assert_eq!(returned_a.generation, 5);
        assert!(!owner_is_current(&scoped_owner, &returned_a));

        // Layer visibility is one (definition, hidden) pair: another definition sees nothing.
        let stored_a = Visibility {
            definition_id: "a".into(),
            hidden: BTreeSet::from(["drills".into()]),
        };
        assert_eq!(
            visible_hidden("a", &stored_a),
            BTreeSet::from(["drills".into()])
        );
        assert!(visible_hidden("b", &stored_a).is_empty());
    }

    #[test]
    fn keycap_dimensions_and_visibility_prefer_generator_then_retained_defaults() {
        let defaults = (Some(18.0), Some(18.0), Some(false));
        let mut definition = definition();
        assert!(!include_keycap(&definition, defaults));
        let generator = definition.generator.as_mut().unwrap();
        generator
            .parameters
            .insert("include_keycap".into(), serde_json::Value::Bool(true));
        generator
            .parameters
            .insert("keycap_width".into(), serde_json::Value::from(19.0));
        generator
            .parameters
            .insert("keycap_height".into(), serde_json::Value::from(20.0));
        definition.envelope_source = Some(EnvelopeSource {
            courtyard: None,
            keycap: Some(EnvelopeOrigin::Generated),
        });
        assert!(include_keycap(&definition, defaults));
        assert_eq!(
            keycap_size(&definition, defaults),
            Some(Vec2 { x: 19.0, y: 20.0 })
        );

        definition.keycap = Some(Vec2 { x: 21.0, y: 22.0 });
        definition.envelope_source.as_mut().unwrap().keycap = Some(EnvelopeOrigin::Authored);
        assert_eq!(
            keycap_size(&definition, defaults),
            Some(Vec2 { x: 21.0, y: 22.0 })
        );
    }

    #[test]
    fn preview_layer_options_follow_toggleable_geometry_and_source_layers() {
        let silk = |layer: &str| Graphic {
            layer: layer.into(),
            shape: Shape::Line(
                crate::footprint_graphics::Point(-2.0, -3.0),
                crate::footprint_graphics::Point(2.0, -3.0),
            ),
        };
        let outline = PreviewOutline {
            label: "Keycap",
            points: crate::footprint_graphics::rectangle_points(Vec2 { x: 18.0, y: 18.0 }),
        };
        let layers = preview_layers(
            &definition(),
            &[silk("B.SilkS")],
            Some(&outline),
            &Side::Front,
        );
        assert_eq!(
            layers
                .iter()
                .map(|layer| (layer.id.as_str(), layer.label.as_str(), layer.group))
                .collect::<Vec<_>>(),
            [
                ("copper:F.Cu", "F.Cu", "Footprint"),
                ("copper:B.Cu", "B.Cu", "Footprint"),
                ("graphics:B.SilkS", "B.SilkS", "Footprint"),
                ("outline:Keycap", "Keycap", "Footprint"),
                ("drills", "Drills", "Footprint"),
                ("pad-labels", "Pad numbers", "Footprint"),
                ("part:0", "MX switch", "Parts"),
            ]
        );

        let mut bare = definition();
        bare.pads = vec![pad("1", Side::Front, None)];
        bare.keycap = None;
        bare.courtyard.clear();
        let ids = preview_layers(&bare, &[silk("B.SilkS")], None, &Side::Front)
            .iter()
            .map(|layer| layer.id.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            ["copper:F.Cu", "graphics:B.SilkS", "pad-labels", "part:0"]
        );
    }

    /// `recipe_view_box` as `[min_x, min_y, max_x, max_y]`, so the contract is
    /// containment of the rendered geometry rather than exact formatting or margin.
    fn view_box_bounds(member: PreviewGeometry) -> [f64; 4] {
        let view_box = recipe_view_box(&[member]).expect("a view box for rendered geometry");
        let [x, y, w, h]: [f64; 4] = view_box
            .split_whitespace()
            .map(|number| number.parse().expect("numeric view box"))
            .collect::<Vec<_>>()
            .try_into()
            .expect("four view box numbers");
        [x, y, x + w, y + h]
    }

    #[test]
    fn view_box_contains_the_source_envelope_and_rendered_graphics() {
        let line = |layer: &str, from: (f64, f64), to: (f64, f64)| {
            Rc::new(vec![Graphic {
                layer: layer.into(),
                shape: Shape::Line(
                    crate::footprint_graphics::Point(from.0, from.1),
                    crate::footprint_graphics::Point(to.0, to.1),
                ),
            }])
        };
        let envelope = PreviewGeometry {
            definition: definition(),
            drawings: line("B.SilkS", (-11.0, -14.0), (11.0, -14.0)),
            outline: Some(PreviewOutline {
                label: "Keycap",
                points: crate::footprint_graphics::rectangle_points(Vec2 { x: 18.0, y: 18.0 }),
            }),
            at: Vec2::default(),
            rotation: 0.0,
            side: Side::Front,
        };
        let [min_x, min_y, max_x, max_y] = view_box_bounds(envelope);
        // The view box is in render space (Y may be flipped), so Y is asserted as a span.
        assert!(min_x <= -11.0 && max_x >= 11.0, "graphics extents fit");
        assert!(min_y <= -9.0 && max_y >= 9.0, "envelope and keycap fit");
        assert!(max_y - min_y >= 23.0, "the offset graphic extends the span");

        let mut definition = definition();
        definition.pads.clear();
        definition.courtyard.clear();
        let one_sided = PreviewGeometry {
            definition,
            drawings: line("F.SilkS", (5.0, 4.0), (8.0, 7.0)),
            outline: None,
            at: Vec2::default(),
            rotation: 0.0,
            side: Side::Front,
        };
        let [min_x, min_y, max_x, max_y] = view_box_bounds(one_sided);
        assert!(
            min_x <= 0.0 && min_y <= 0.0 && max_y >= 0.0,
            "the reference origin stays inside the view box"
        );
        assert!(max_x >= 8.0, "graphics extents fit");
        assert!(max_y - min_y >= 7.0, "graphics span fits");
    }

    #[test]
    fn dock_driven_preview_uses_dock_mode_and_embedded_keeps_local_toggle() {
        assert_eq!(
            effective_view_mode(Some(PartsViewMode::Model3D), false),
            PartsViewMode::Model3D
        );
        assert_eq!(
            effective_view_mode(Some(PartsViewMode::Footprint2D), true),
            PartsViewMode::Footprint2D
        );
        assert_eq!(
            effective_view_mode(Some(PartsViewMode::Split), false),
            PartsViewMode::Split
        );
        assert_eq!(effective_view_mode(None, true), PartsViewMode::Model3D);
        assert_eq!(effective_view_mode(None, false), PartsViewMode::Footprint2D);
    }

    #[test]
    fn preview_mode_resets_only_when_selection_or_activation_changes() {
        assert!(!should_reset_preview_mode(None, ("a", 1)));
        assert!(!should_reset_preview_mode(Some(("a", 1)), ("a", 1)));
        assert!(should_reset_preview_mode(Some(("a", 1)), ("b", 1)));
        assert!(should_reset_preview_mode(Some(("a", 1)), ("a", 2)));
        assert!(should_reset_preview_mode(Some(("a", 1)), ("b", 2)));
    }

    #[test]
    fn dock_omits_view_switch_only_for_the_scoped_module_source() {
        let scope = Scope {
            session_epoch: SessionEpoch(4),
            scope_epoch: 0,
            document_id: "doc-a".into(),
            board_id: "board-a".into(),
            instance_id: None,
        };
        let other_scope = Scope {
            board_id: "board-b".into(),
            ..scope.clone()
        };
        assert!(parts_stage_offers_view_switch(None, &scope));
        assert!(parts_stage_offers_view_switch(
            Some((Some(scope.clone()), "generator:ceoloide/switch_mx".into())),
            &scope,
        ));
        assert!(!parts_stage_offers_view_switch(
            Some((Some(scope.clone()), "module:controller".into())),
            &scope,
        ));
        assert!(parts_stage_offers_view_switch(
            Some((Some(other_scope), "module:controller".into())),
            &scope,
        ));
        assert!(parts_stage_offers_view_switch(
            Some((None, "module:controller".into())),
            &scope,
        ));
    }

    #[test]
    fn fallback_recipe_previews_the_definition_and_identity_tracks_content() {
        let definition = definition();
        let deps = |definition: Option<PartDefinition>| {
            let definition = definition.map(|definition| PtrRc(Rc::new(definition)));
            (
                None,
                SnapshotToken(3),
                definition,
                "id".into(),
                vec![],
                9,
                true,
            )
        };
        let (input, recipe) = preview_input(deps(Some(definition.clone())));
        assert_eq!((recipe.len(), recipe[0].id.as_str()), (1, "switch"));
        assert_eq!(recipe[0].definition, definition);
        assert_eq!(input.definition_id, definition.id);
        assert!(input.recipe_identity.starts_with("id:"));
        let mut edited = definition.clone();
        edited.name = "edited".into();
        assert_ne!(preview_input(deps(Some(edited))).0, input);
        let (empty, recipe) = preview_input(deps(None));
        assert!(recipe.is_empty() && empty.definition_id.is_empty());
    }

    #[test]
    fn only_current_ready_2d_results_publish_stage_layers() {
        let definition = definition();
        let input = preview_input((None, SnapshotToken(1), None, String::new(), vec![], 1, true)).0;
        let current = PreviewOwner {
            input,
            generation: 2,
        };
        let stale = PreviewOwner {
            generation: 1,
            ..current.clone()
        };
        assert_eq!(
            current_result(Some((current.clone(), 7)), &current),
            Some(7)
        );
        assert_eq!(current_result(Some((stale, 7)), &current), None);

        let layers = vec![PreviewLayer {
            id: "drills".into(),
            label: "Drills".into(),
            group: "Footprint",
        }];
        let ready = Ok(PreviewContent {
            members: vec![],
            layers: layers.clone(),
            view_box: String::new(),
        });
        let published = published_stage_layers(Some(&definition), true, Some(&ready));
        assert_eq!(
            (published.definition_id, published.layers),
            (definition.id.clone(), layers)
        );
        let unsupported = Err(PreviewFailure::Unsupported);
        for (definition, show_2d, matching) in [
            (Some(&definition), false, Some(&ready)),
            (None, true, Some(&ready)),
            (Some(&definition), true, Some(&unsupported)),
            (Some(&definition), true, None),
        ] {
            let published = published_stage_layers(definition, show_2d, matching);
            assert_eq!(published, StageLayersSnapshot::default());
        }
    }
}

#[cfg(test)]
pub(crate) mod test_fixtures {
    use boardstudio_model::model::{
        Pad, PadShape, PartDefinition, PartGenerator, PartKind, Side, Vec2,
    };
    use dioxus::core::{
        AttributeValue, DynamicNode, TemplateAttribute, TemplateNode, VNode, VirtualDom,
    };

    pub(crate) fn collect_dom_attrs(
        dom: &VirtualDom,
        node: &VNode,
        roots: &[TemplateNode],
        name: &str,
        out: &mut Vec<String>,
    ) {
        for root in roots {
            match root {
                TemplateNode::Element {
                    attrs, children, ..
                } => {
                    for attr in *attrs {
                        match attr {
                            TemplateAttribute::Static {
                                name: key, value, ..
                            } if *key == name => {
                                out.push((*value).to_owned());
                            }
                            TemplateAttribute::Dynamic { id } => {
                                for dynamic in &*node.dynamic_attrs[*id] {
                                    if dynamic.name == name
                                        && let AttributeValue::Text(value) = &dynamic.value
                                    {
                                        out.push(value.clone());
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    collect_dom_attrs(dom, node, children, name, out);
                }
                TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                    DynamicNode::Fragment(nodes) => {
                        for child in nodes {
                            collect_dom_attrs(dom, child, child.template.roots, name, out);
                        }
                    }
                    DynamicNode::Component(child) => {
                        if let Some(scope) = child.mounted_scope(*id, node, dom) {
                            let child_root = scope.root_node();
                            collect_dom_attrs(
                                dom,
                                child_root,
                                child_root.template.roots,
                                name,
                                out,
                            );
                        }
                    }
                    _ => {}
                },
                TemplateNode::Text { .. } => {}
            }
        }
    }
    pub(crate) fn definition() -> PartDefinition {
        PartDefinition {
            hardware_profile: None,
            input_profile: None,
            id: "generator:ceoloide/switch_mx".into(),
            name: "switch mx".into(),
            kind: PartKind::Switch,
            keycap: Some(Vec2 { x: 18.0, y: 18.0 }),
            envelope_source: None,
            kicad_source: None,
            terminals: Default::default(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![
                Vec2 { x: -8.0, y: -8.0 },
                Vec2 { x: 8.0, y: -8.0 },
                Vec2 { x: 8.0, y: 8.0 },
                Vec2 { x: -8.0, y: 8.0 },
            ],
            pads: vec![pad("1", Side::Front, Some(1.5)), pad("2", Side::Back, None)],
            models: None,
            generator: Some(PartGenerator {
                source: "ceoloide/switch_mx".into(),
                version: "bundled-1".into(),
                parameters: Default::default(),
            }),
            mechanical_profile: None,
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
        }
    }

    pub(crate) fn pad(number: &str, side: Side, drill: Option<f64>) -> Pad {
        Pad {
            id: format!("pad-{number}"),
            number: number.into(),
            at: Vec2::default(),
            size: Vec2 { x: 2.0, y: 2.0 },
            shape: PadShape::Rect,
            drill,
            plated: Some(true),
            side: Some(side),
            rotation: None,
            net_id: None,
        }
    }
}
