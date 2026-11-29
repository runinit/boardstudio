use super::*;

fn configuration() -> MechanicalConfiguration {
    serde_json::from_value(serde_json::json!({
        "boardId": "board", "method": "printed", "mount": "rigid", "integratedPlateFrame": false,
        "bottomStyle": "sheet", "middleFrame": true, "plateThickness": 1.5, "plateFoamThickness": 3.0,
        "pcbThickness": 1.6, "bottomFoamThickness": 0.0, "batteryHeight": 0.0, "bottomThickness": 3.0,
        "plateToPcb": 3.5, "wallThickness": 2.0, "clearance": 0.3,
        "mounts": [], "closureMounts": [], "profiles": []
    }))
    .expect("configuration parses")
}

#[test]
fn layer_clicks_edit_the_dimensions_behind_that_layer() {
    use MechanicalDimension as D;
    let c = configuration();
    let dimensions = |id: &str| -> Option<Vec<(D, f64)>> {
        contextual_layer_fields(id, &c)
            .map(|rows| rows.into_iter().map(|(d, _, value)| (d, value)).collect())
    };
    assert_eq!(dimensions("plate"), Some(vec![(D::PlateThickness, 1.5)]));
    assert_eq!(dimensions("pcb"), Some(vec![(D::PcbThickness, 1.6)]));
    assert_eq!(
        dimensions("plate-foam"),
        Some(vec![(D::PlateFoamThickness, 3.0)])
    );
    assert_eq!(
        dimensions("bottom-foam"),
        Some(vec![(D::BottomFoamThickness, 0.0)])
    );
    assert_eq!(
        dimensions("bottom"),
        Some(vec![
            (D::BottomThickness, 3.0),
            (D::WallThickness, 2.0),
            (D::Clearance, 0.3)
        ])
    );
    assert_eq!(
        dimensions("top-case"),
        Some(vec![(D::WallThickness, 2.0), (D::Clearance, 0.3)])
    );
    assert_eq!(dimensions("battery"), None);
}

#[test]
fn layer_labels_prettify_ids_and_name_the_internal_gasket_top() {
    assert_eq!(mechanical_layer_label("top-case", true), "Top case");
    assert_eq!(mechanical_layer_label("top-case", false), "Top case");
    assert_eq!(mechanical_layer_label("pcb", false), "PCB");
    assert_eq!(mechanical_layer_label("plate-foam", false), "Plate foam");
}
