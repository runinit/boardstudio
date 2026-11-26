use super::*;
use boardstudio_web_runtime::test_support::TestDoc;

#[test]
fn saved_units_size_a_keycap_before_part_or_definition_envelopes() {
    let doc = TestDoc::new("d").part("k", 0.0, 0.0).build();
    let part = &doc.parts[0];
    let default = keycap_size(part, None, None);
    assert_eq!((default.x, default.y), (18.2, 18.2));
    let settings = KeycapKeySettings {
        units: Some(Vec2 { x: 2.0, y: 1.0 }),
        ..KeycapKeySettings::default()
    };
    let sized = keycap_size(part, None, Some(&settings));
    assert!((sized.x - (2.0 * 19.05 - 0.85)).abs() < 1e-9);
    assert!((sized.y - (19.05 - 0.85)).abs() < 1e-9);
    let mut enveloped = part.clone();
    enveloped.keycap = Some(Vec2 { x: 30.0, y: 12.0 });
    assert_eq!(
        keycap_size(&enveloped, None, None),
        Vec2 { x: 30.0, y: 12.0 }
    );
    assert_eq!(
        keycap_size(&enveloped, None, Some(&settings)),
        sized,
        "saved units win"
    );
}

#[test]
fn only_switch_backed_parts_are_keys() {
    let mut doc = TestDoc::new("d").part("k", 0.0, 0.0).build();
    let part = doc.parts[0].clone();
    assert!(is_supported_key(&doc, &part));
    doc.definitions[0].kind = PartKind::Controller;
    assert!(!is_supported_key(&doc, &part));
}
