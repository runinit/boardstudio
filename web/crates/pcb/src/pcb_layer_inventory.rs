//! Generator-layer inventory requests and their reuse rules, kept free of browser APIs so the
//! rules run under native `cargo test`.
#[cfg(test)]
use boardstudio_application::Scope;
use boardstudio_model::model::{PartDefinition, Side};
use boardstudio_web_ui_shared::board_layer::resolve_board_layer;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GeneratorLayerSource {
    pub(crate) definition: PartDefinition,
    pub(crate) parameters: Option<std::collections::BTreeMap<String, serde_json::Value>>,
    pub(crate) side: Side,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GeneratorLayerRequest {
    pub(crate) scope: Scope,
    pub(crate) sources: Vec<GeneratorLayerSource>,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GeneratorLayerInventory {
    pub(crate) request: GeneratorLayerRequest,
    pub(crate) layers: BTreeSet<String>,
}

#[cfg(test)]
pub(crate) fn current_generator_layers(
    request: &GeneratorLayerRequest,
    inventory: Option<&GeneratorLayerInventory>,
) -> BTreeSet<String> {
    inventory
        .filter(|inventory| inventory.request == *request)
        .map(|inventory| inventory.layers.clone())
        .unwrap_or_default()
}

pub(crate) fn extend_generator_layers(
    layers: &mut BTreeSet<String>,
    side: &Side,
    result: Result<Option<std::rc::Rc<Vec<crate::footprint_graphics::Graphic>>>, String>,
) {
    if let Ok(Some(drawings)) = result {
        for graphic in drawings.iter() {
            layers.insert(resolve_board_layer(&graphic.layer, side));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::footprint_graphics::{Graphic, Point, Shape};
    use std::rc::Rc;

    #[test]
    fn one_generator_failure_does_not_drop_other_emitted_layer_rows() {
        let mut layers = BTreeSet::new();
        extend_generator_layers(
            &mut layers,
            &Side::Front,
            Ok(Some(Rc::new(vec![Graphic {
                layer: "F.SilkS".into(),
                shape: Shape::Circle(Point(0.0, 0.0), 1.0),
            }]))),
        );
        extend_generator_layers(&mut layers, &Side::Front, Err("one bad source".into()));
        assert_eq!(layers, BTreeSet::from(["F.SilkS".into()]));
    }
}
