use super::*;

use super::test_fixture::exchange;

#[test]
fn recognizes_shape_representations_but_not_relationship_records() {
    let step = exchange(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
             #2=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)));\
             #3=SHAPE_REPRESENTATION('plain',(),#2);\
             #4=ADVANCED_BREP_SHAPE_REPRESENTATION('brep',(),#2);\
             #5=GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION('wire',(),#2);\
             #6=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#7,#8);\
             #7=REPRESENTATION_RELATIONSHIP('placement','',#3,#4);\
             #8=REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#7,#9);\
             #9=ITEM_DEFINED_TRANSFORMATION('','',#10,#11);\
             #10=AXIS2_PLACEMENT_3D('',#12,#13,#14);\
             #11=AXIS2_PLACEMENT_3D('',#12,#13,#14);\
             #12=CARTESIAN_POINT('',(0.,0.,0.));\
             #13=DIRECTION('',(0.,0.,1.));\
             #14=DIRECTION('',(1.,0.,0.));\
             ",
    );
    assert_eq!(resolve_mm_per_unit(&step).unwrap(), 1.0);
    assert!(is_shape_representation_kind("SHAPE_REPRESENTATION"));
    assert!(is_shape_representation_kind(
        "ADVANCED_BREP_SHAPE_REPRESENTATION"
    ));
    assert!(is_shape_representation_kind(
        "GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION"
    ));
    assert!(!is_shape_representation_kind(
        "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION"
    ));
}

#[test]
fn resolves_unit_factors() {
    for (name, body, expected) in [
        (
            "context-linked typed units",
            "/* #99 = (LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.KILO.,.METRE.)); */\
             #1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
             #2=(LENGTH_UNIT() NAMED_UNIT(*) CONVERSION_BASED_UNIT('unused',#404));\
             #3=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)));\
             #4=SHAPE_REPRESENTATION('decoy GLOBAL_UNIT_ASSIGNED_CONTEXT SI_UNIT',(),#3);\
             #5=PRODUCT('GLOBAL_UNIT_ASSIGNED_CONTEXT((#2))', 'quoted #99 = SI_UNIT', #4, #4);\
             ",
            1.0,
        ),
        (
            "conversion chains and SI prefixes",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.));\
             #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.0254),#1);\
             #3=(LENGTH_UNIT() NAMED_UNIT(*) CONVERSION_BASED_UNIT('INCH',#2));\
             #4=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(12.),#3);\
             #5=(LENGTH_UNIT() NAMED_UNIT(*) CONVERSION_BASED_UNIT('FOOT',#4));\
             #6=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#5)));\
             #7=ADVANCED_BREP_SHAPE_REPRESENTATION('shape',(),#6);\
             ",
            304.8,
        ),
        (
            "equivalent SI and conversion factors",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
             #2=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.));\
             #3=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.001),#2);\
             #4=(LENGTH_UNIT() NAMED_UNIT(*) CONVERSION_BASED_UNIT('MILLIMETRE',#3));\
             #5=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)));\
             #6=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#4)));\
             #7=SHAPE_REPRESENTATION('si',(),#5);\
             #8=SHAPE_REPRESENTATION('conversion',(),#6);\
             ",
            1.0,
        ),
        (
            "length, angle and solid-angle units",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
             #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\
             #3=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());\
             #4=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3)));\
             #5=SHAPE_REPRESENTATION('shape',(),#4);\
             ",
            1.0,
        ),
        (
            "absent length assignment defaults to mm",
            "#1=REPRESENTATION_CONTEXT('3D','MODEL');\
             #2=SHAPE_REPRESENTATION('shape',(),#1);\
             ",
            1.0,
        ),
        (
            "non-length units default to mm",
            "#1=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\
             #2=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());\
             #3=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)));\
             #4=SHAPE_REPRESENTATION('shape',(),#3);\
             ",
            1.0,
        ),
    ] {
        let factor = resolve_mm_per_unit(&exchange(body)).unwrap();
        assert!((factor - expected).abs() < 1e-9, "{name}: {factor}");
    }
}

#[test]
fn rejects_invalid_unit_assignments() {
    for (name, body, fragment) in [
        (
            "empty assignment",
            "#1=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT(()));\
             #2=SHAPE_REPRESENTATION('shape',(),#1);\
             ",
            "empty GLOBAL_UNIT_ASSIGNED_CONTEXT",
        ),
        (
            "dangling context",
            "#1=SHAPE_REPRESENTATION('shape',(),#404);\
             ",
            "references missing context entity #404",
        ),
        (
            "wrong context type",
            "#1=PRODUCT('not a representation context','','',());\
             #2=SHAPE_REPRESENTATION('shape',(),#1);\
             ",
            "0 REPRESENTATION_CONTEXT records",
        ),
        (
            "conflicting units",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
             #2=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.));\
             #3=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)));\
             #4=SHAPE_REPRESENTATION('shape',(),#3);\
             ",
            "assigns 2 length units",
        ),
        (
            "mixed contexts",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
             #2=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.));\
             #3=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)));\
             #4=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#2)));\
             #5=SHAPE_REPRESENTATION('shape-mm',(),#3);\
             #6=SHAPE_REPRESENTATION('shape-m',(),#4);\
             ",
            "mixed shape representation",
        ),
        (
            "tiny but different factors",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.ATTO.,.METRE.));\
             #2=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.FEMTO.,.METRE.));\
             #3=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)));\
             #4=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#2)));\
             #5=SHAPE_REPRESENTATION('atto',(),#3);\
             #6=SHAPE_REPRESENTATION('femto',(),#4);\
             ",
            "mixed shape representation",
        ),
        (
            "cyclic conversion",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) CONVERSION_BASED_UNIT('LOOP',#2));\
             #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.),#1);\
             #3=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)));\
             #4=SHAPE_REPRESENTATION('cycle',(),#3);\
             ",
            "cyclic length unit conversion",
        ),
        (
            "conflicting SI and conversion records",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) CONVERSION_BASED_UNIT('conflict',#2));\
             #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.),#1);\
             #3=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)));\
             #4=SHAPE_REPRESENTATION('shape',(),#3);\
             ",
            "has 2 SI_UNIT, CONVERSION_BASED_UNIT, or DERIVED_UNIT records",
        ),
        (
            "dangling assignment reference",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
             #2=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#404)));\
             #3=SHAPE_REPRESENTATION('shape',(),#2);\
             ",
            "references missing entity #404",
        ),
        (
            "non-unit assignment reference",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
             #2=PRODUCT('not a unit','','',());\
             #3=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)));\
             #4=SHAPE_REPRESENTATION('shape',(),#3);\
             ",
            "not exactly one supported named",
        ),
        (
            "assignment on a non-context entity",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
             #2=(GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)));\
             #3=SHAPE_REPRESENTATION('shape',(),#2);\
             ",
            "has 0 REPRESENTATION_CONTEXT records",
        ),
        (
            "non-length conversion base",
            "#1=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\
             #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.),#1);\
             #3=(LENGTH_UNIT() NAMED_UNIT(*) CONVERSION_BASED_UNIT('BAD_LENGTH',#2));\
             #4=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#3)));\
             #5=SHAPE_REPRESENTATION('shape',(),#4);\
             ",
            "conversion base entity #1 is not a LENGTH_UNIT",
        ),
        (
            "duplicate SI records",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) SI_UNIT(.CENTI.,.METRE.));\
             #2=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)));\
             #3=SHAPE_REPRESENTATION('shape',(),#2);\
             ",
            "has 2 SI_UNIT, CONVERSION_BASED_UNIT, or DERIVED_UNIT records",
        ),
        (
            "duplicate context assignments",
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\
             #2=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)));\
             #3=SHAPE_REPRESENTATION('shape',(),#2);\
             ",
            "has 2 GLOBAL_UNIT_ASSIGNED_CONTEXT records",
        ),
    ] {
        let error = resolve_mm_per_unit(&exchange(body)).unwrap_err();
        assert!(error.contains(fragment), "{name}: {error}");
    }
}

fn conversion_chain(conversion_units: u64) -> String {
    let mut data = String::from("#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.));\n");
    let mut base = 1_u64;
    for index in 0..conversion_units {
        let measure = 1000 + index;
        let unit = 2 + index;
        data.push_str(&format!(
            "#{measure}=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.),#{base});\n\
                 #{unit}=(LENGTH_UNIT() NAMED_UNIT(*) CONVERSION_BASED_UNIT('CHAIN',#{measure}));\n"
        ));
        base = unit;
    }
    data.push_str(&format!(
        "#2000=(REPRESENTATION_CONTEXT('3D','MODEL') GLOBAL_UNIT_ASSIGNED_CONTEXT((#{base})));\n\
             #2001=SHAPE_REPRESENTATION('depth',(),#2000);\n"
    ));
    exchange(&data)
}

#[test]
fn conversion_chain_depth_boundary_is_explicit() {
    assert!(resolve_mm_per_unit(&conversion_chain(63)).is_ok());
    assert!(
        resolve_mm_per_unit(&conversion_chain(64))
            .unwrap_err()
            .contains("exceeds maximum depth 64")
    );
}
