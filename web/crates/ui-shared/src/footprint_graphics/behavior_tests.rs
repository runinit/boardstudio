use super::*;
use boardstudio_core_kernel::generators::parse_forms;
use boardstudio_model::model::PartGenerator;
use boardstudio_web_runtime::test_support::{TestDoc, block_on};

const SWITCH_GENERATOR: &str = "ceoloide/switch_mx";

fn generated_switch() -> PartDefinition {
    let mut definition = TestDoc::new("d")
        .switch_definition()
        .build()
        .definitions
        .remove(0);
    definition.generator = Some(PartGenerator {
        source: SWITCH_GENERATOR.into(),
        version: "bundled-1".into(),
        parameters: Default::default(),
    });
    definition
}

#[test]
fn every_projected_shape_extends_the_preview_bounds() {
    let forms = parse_forms(
        r#"(footprint part
            (fp_line (start 0 0) (end 4 -2) (layer "F.SilkS"))
            (fp_rect (start -3 1) (end 1 3))
            (fp_circle (center 10 0) (end 12 0))
            (fp_poly (pts (xy 0 0) (xy 0 -9) (xy 1 -9)))
            (fp_text user "Hi" (at -6 0)))"#,
    )
    .unwrap();
    let graphics = project(&forms);
    assert_eq!(graphics.len(), 5);
    assert!(matches!(graphics[2].shape, Shape::Circle(Point(x, _), r) if x == 10.0 && r == 2.0));
    let mut bounds = Bounds2D::default();
    for graphic in &graphics {
        bounds.include_graphic(graphic);
    }
    // Y is flipped into preview space: native y 3 becomes -3, native y -9 becomes 9.
    assert_eq!(bounds.finish(), Some((-6.0, -3.0, 12.0, 9.0)));
}

#[test]
fn non_generated_or_unknown_parts_have_no_generator_drawings() {
    let plain = generated_switch();
    let mut unknown = plain.clone();
    unknown.generator.as_mut().unwrap().source = "nobody/unknown".into();
    let mut manual = plain;
    manual.generator = None;
    for definition in [unknown, manual] {
        assert_eq!(
            block_on(generator_drawings(definition, None, None)),
            Ok(None)
        );
    }
    assert_eq!(
        block_on(generator_preview_defaults("nobody/unknown")),
        Ok(None)
    );
}

#[test]
fn generator_drawings_are_rendered_once_per_parameter_set() {
    let first = block_on(generator_drawings(generated_switch(), None, None))
        .unwrap()
        .expect("bundled generator renders");
    assert!(!first.is_empty());
    let again = block_on(generator_drawings(generated_switch(), None, None))
        .unwrap()
        .unwrap();
    assert!(
        Rc::ptr_eq(&first, &again),
        "the second request is served from the cache"
    );
    let with_keycap = block_on(generator_drawings(generated_switch(), None, Some(true)))
        .unwrap()
        .unwrap();
    assert!(
        !Rc::ptr_eq(&first, &with_keycap),
        "changed parameters render separately"
    );
    let defaults = block_on(generator_preview_defaults(SWITCH_GENERATOR)).unwrap();
    assert!(defaults.is_some());
}
