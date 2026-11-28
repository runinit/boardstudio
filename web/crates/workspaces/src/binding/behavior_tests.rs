use super::*;

fn layer(id: &str) -> BindingLayerChoice {
    BindingLayerChoice {
        id: id.into(),
        name: id.into(),
    }
}

#[test]
fn every_behavior_round_trips_through_its_default_binding_and_stored_value() {
    let layers = [layer("base"), layer("nav")];
    let macros = [BindingMacroChoice {
        id: "m1".into(),
        name: "Macro".into(),
    }];
    for (behavior, label) in Behavior::ALL {
        assert!(!label.is_empty());
        let binding = choose_behavior(behavior, &KeyBinding::None, &layers, &macros);
        assert_eq!(Behavior::from_binding(&binding), behavior);
        assert_eq!(Behavior::from_value(behavior.value()), Some(behavior));
    }
    assert_eq!(Behavior::from_value("nonsense"), None);
}

#[test]
fn layer_behaviors_target_the_first_non_base_layer_and_fall_back_gracefully() {
    let target = |layers: &[BindingLayerChoice]| {
        choose_behavior(Behavior::ToLayer, &KeyBinding::None, layers, &[])
    };
    assert_eq!(
        target(&[layer("base"), layer("nav")]),
        KeyBinding::ToLayer {
            layer_id: "nav".into()
        }
    );
    assert_eq!(
        target(&[layer("only")]),
        KeyBinding::ToLayer {
            layer_id: "only".into()
        }
    );
    assert_eq!(
        target(&[]),
        KeyBinding::ToLayer {
            layer_id: "base".into()
        }
    );
    assert_eq!(
        choose_behavior(Behavior::Macro, &KeyBinding::None, &[], &[]),
        KeyBinding::Macro {
            macro_id: String::new()
        }
    );
}

#[test]
fn editing_a_keycode_or_layer_keeps_the_rest_of_the_binding() {
    let mod_tap = KeyBinding::ModTap {
        hold: "LCTRL".into(),
        tap: "A".into(),
    };
    assert_eq!(
        with_keycode(&mod_tap, "B".into()),
        Some(KeyBinding::ModTap {
            hold: "LCTRL".into(),
            tap: "B".into()
        })
    );
    let layer_tap = KeyBinding::LayerTap {
        layer_id: "nav".into(),
        tap: "SPACE".into(),
    };
    assert_eq!(
        with_keycode(&layer_tap, "X".into()),
        Some(KeyBinding::LayerTap {
            layer_id: "nav".into(),
            tap: "X".into()
        })
    );
    assert_eq!(
        with_layer_id(&layer_tap, "sym".into()),
        Some(KeyBinding::LayerTap {
            layer_id: "sym".into(),
            tap: "SPACE".into()
        })
    );
    for binding in [
        KeyBinding::KeyPress {
            keycode: "A".into(),
        },
        KeyBinding::StickyKey {
            keycode: "A".into(),
        },
    ] {
        assert!(with_keycode(&binding, "Z".into()).is_some());
        assert!(with_layer_id(&binding, "x".into()).is_none());
    }
    for binding in [
        KeyBinding::MomentaryLayer {
            layer_id: "a".into(),
        },
        KeyBinding::ToggleLayer {
            layer_id: "a".into(),
        },
        KeyBinding::ToLayer {
            layer_id: "a".into(),
        },
        KeyBinding::StickyLayer {
            layer_id: "a".into(),
        },
    ] {
        assert!(with_layer_id(&binding, "b".into()).is_some());
        assert!(with_keycode(&binding, "Z".into()).is_none());
    }
    assert!(with_keycode(&KeyBinding::Transparent, "Z".into()).is_none());
    assert!(with_layer_id(&KeyBinding::None, "b".into()).is_none());
}

#[test]
fn switching_tap_behaviors_preserves_the_current_keycode() {
    let keypress = KeyBinding::KeyPress {
        keycode: "ESCAPE".into(),
    };
    let mod_tap = choose_behavior(Behavior::ModTap, &keypress, &[], &[]);
    assert_eq!(
        mod_tap,
        KeyBinding::ModTap {
            hold: "LSHIFT".into(),
            tap: "ESCAPE".into()
        }
    );
    let layer_tap = choose_behavior(Behavior::LayerTap, &mod_tap, &[], &[]);
    assert_eq!(
        layer_tap,
        KeyBinding::LayerTap {
            layer_id: "base".into(),
            tap: "ESCAPE".into()
        }
    );
    assert_eq!(
        choose_behavior(Behavior::KeyPress, &layer_tap, &[], &[]),
        keypress
    );
}
