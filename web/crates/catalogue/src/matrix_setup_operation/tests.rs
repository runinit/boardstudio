use super::{MatrixSetupPreset, MatrixSetupRequest, next_matrix_id, prepare_matrix};
use boardstudio_core::model::{Part, PartKind, Pose2, Side, Vec2};

use super::test_catalogue::{catalogue, definition};

#[test]
fn matrix_setup_maps_every_reference_preset_into_owned_definition_snapshots_and_cell_recipes() {
    let cases = [
        (
            MatrixSetupPreset::MxSolder,
            "generator:ceoloide/switch_mx",
            "ceoloide/switch_mx",
            false,
            false,
            "preset/mx-solder/reversible/south",
        ),
        (
            MatrixSetupPreset::MxHotswap,
            "generator:ceoloide/switch_mx",
            "ceoloide/switch_mx",
            true,
            false,
            "preset/mx-hotswap/reversible/south",
        ),
        (
            MatrixSetupPreset::ChocSolder,
            "generator:ceoloide/switch_choc_v1_v2",
            "ceoloide/switch_choc_v1_v2",
            false,
            false,
            "preset/choc-solder/reversible/south",
        ),
        (
            MatrixSetupPreset::ChocHotswap,
            "generator:ceoloide/switch_choc_v1_v2",
            "ceoloide/switch_choc_v1_v2",
            true,
            false,
            "preset/choc-hotswap/reversible/south",
        ),
        (
            MatrixSetupPreset::MxRgb,
            "generator:ceoloide/switch_mx",
            "ceoloide/switch_mx",
            false,
            true,
            "preset/mx-rgb/reversible/south",
        ),
        (
            MatrixSetupPreset::ChocRgb,
            "generator:ceoloide/switch_choc_v1_v2",
            "ceoloide/switch_choc_v1_v2",
            false,
            true,
            "preset/choc-rgb/reversible/south",
        ),
        (
            MatrixSetupPreset::MxHotswapRgb,
            "generator:ceoloide/switch_mx",
            "ceoloide/switch_mx",
            true,
            true,
            "preset/mx-hotswap-rgb/reversible/south",
        ),
        (
            MatrixSetupPreset::ChocHotswapRgb,
            "generator:ceoloide/switch_choc_v1_v2",
            "ceoloide/switch_choc_v1_v2",
            true,
            true,
            "preset/choc-hotswap-rgb/reversible/south",
        ),
    ];
    for (preset, definition_id, generator_source, hotswap, led, expected_variant) in cases {
        let prepared = prepare_matrix(
            format!("matrix-{}", preset.as_str()),
            "board-main".into(),
            MatrixSetupRequest {
                rows: 1,
                columns: 1,
                preset,
            },
            true,
            &catalogue(),
        )
        .expect("preset is supported by the fixture catalogue");
        assert!(prepared.matrix.definition_id.starts_with(&format!(
            "assembly-preset-{}-south-reversible-matrix-{}-0/definition/switch",
            preset.as_str(),
            preset.as_str()
        )));
        assert_eq!(
            prepared.definitions[0].generator.as_ref().unwrap().source,
            generator_source
        );
        assert!(prepared.definitions[0].id.ends_with("/definition/switch"));
        assert_ne!(prepared.definitions[0].id, definition_id);
        assert_eq!(prepared.matrix.definition_id, prepared.definitions[0].id);
        assert_eq!(
            prepared.definitions[0]
                .generator
                .as_ref()
                .unwrap()
                .parameters["hotswap"],
            hotswap
        );
        assert_eq!(
            prepared.definitions[0]
                .generator
                .as_ref()
                .unwrap()
                .parameters["solder"],
            !hotswap
        );
        assert_eq!(
            prepared.definitions[0]
                .generator
                .as_ref()
                .unwrap()
                .parameters["reversible"],
            true
        );
        assert_eq!(
            prepared.matrix.cells[0].assemblies.len(),
            1 + usize::from(led)
        );
        assert_eq!(
            prepared.matrix.cells[0].variant.as_deref(),
            Some(expected_variant)
        );
        assert_eq!(prepared.matrix.board_id.as_deref(), Some("board-main"));
    }

    // The RGB recipe owns a switch, diode and LED snapshot; the diode and LED
    // ride on every cell as local assemblies.
    let prepared = prepare_matrix(
        "matrix-created".into(),
        "board-main".into(),
        MatrixSetupRequest {
            rows: 2,
            columns: 1,
            preset: MatrixSetupPreset::MxRgb,
        },
        false,
        &catalogue(),
    )
    .expect("valid matrix setup");
    assert_eq!(prepared.matrix.id, "matrix-created");
    assert_eq!(prepared.matrix.cells.len(), 2);
    assert_eq!(prepared.definitions.len(), 3);
    assert_eq!(prepared.definitions[0].id, prepared.matrix.definition_id);
    assert_eq!(prepared.matrix.cells[0].assemblies_local, Some(true));
    assert_eq!(
        prepared.matrix.cells[0]
            .assemblies
            .iter()
            .map(|member| member.id.as_str())
            .collect::<Vec<_>>(),
        ["diode", "led"]
    );
}

#[test]
fn matrix_setup_rejects_invalid_requests_and_generated_identity_skips_occupied_ids() {
    let catalogue = catalogue();
    for (rows, columns) in [(0, 1), (1, 0), (65, 64), (u32::MAX, 2)] {
        assert!(
            prepare_matrix(
                "matrix-invalid".into(),
                "board-main".into(),
                MatrixSetupRequest {
                    rows,
                    columns,
                    preset: MatrixSetupPreset::MxSolder
                },
                false,
                &catalogue,
            )
            .is_err(),
            "invalid size {rows}×{columns} must not create a matrix"
        );
    }
    assert!(
        prepare_matrix(
            "matrix-missing".into(),
            "board-main".into(),
            MatrixSetupRequest {
                rows: 1,
                columns: 1,
                preset: MatrixSetupPreset::MxSolder
            },
            false,
            &catalogue[1..2],
        )
        .is_err(),
        "a missing diode must be reported rather than fabricated"
    );

    let preset = MatrixSetupPreset::MxSolder;
    let occupied_definition = definition(
        "assembly-preset-mx-solder-south-matrix-1-0/definition/switch",
        "ceoloide/switch_mx",
        PartKind::Switch,
    );
    assert_eq!(
        next_matrix_id(&[], &[occupied_definition], &[], preset.as_str(), false),
        "matrix-2"
    );

    let occupied_part = Part {
        anchor: None,
        keycap: None,
        outline: None,
        id: "matrix/matrix-1/r0c0".into(),
        definition_id: "existing-definition".into(),
        reference: "SW1".into(),
        pose: Pose2 {
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
        },
        side: Side::Front,
        locked: None,
        properties: None,
        generator_parameters: None,
    };
    assert_eq!(
        next_matrix_id(&[], &[], &[occupied_part], preset.as_str(), false),
        "matrix-2"
    );
}

#[test]
fn matrix_setup_preset_metadata_parse_and_from_flags_cover_all_eight_presets() {
    let expected = [
        (
            MatrixSetupPreset::MxSolder,
            "mx-solder",
            "MX Solder",
            (false, false, false),
        ),
        (
            MatrixSetupPreset::MxHotswap,
            "mx-hotswap",
            "MX Hotswap",
            (false, true, false),
        ),
        (
            MatrixSetupPreset::ChocSolder,
            "choc-solder",
            "Choc V1 Solder",
            (true, false, false),
        ),
        (
            MatrixSetupPreset::ChocHotswap,
            "choc-hotswap",
            "Choc V1 Hotswap",
            (true, true, false),
        ),
        (
            MatrixSetupPreset::MxRgb,
            "mx-rgb",
            "MX RGB",
            (false, false, true),
        ),
        (
            MatrixSetupPreset::ChocRgb,
            "choc-rgb",
            "Choc V1 RGB",
            (true, false, true),
        ),
        (
            MatrixSetupPreset::MxHotswapRgb,
            "mx-hotswap-rgb",
            "MX Hotswap RGB",
            (false, true, true),
        ),
        (
            MatrixSetupPreset::ChocHotswapRgb,
            "choc-hotswap-rgb",
            "Choc V1 Hotswap RGB",
            (true, true, true),
        ),
    ];

    assert_eq!(MatrixSetupPreset::ALL.len(), expected.len());
    for (index, (preset, slug, label, (choc, hotswap, rgb))) in expected.into_iter().enumerate() {
        assert_eq!(MatrixSetupPreset::ALL[index], preset);
        assert_eq!(preset.as_str(), slug);
        assert_eq!(preset.label(), label);
        assert_eq!(MatrixSetupPreset::parse(slug), Some(preset));
        assert_eq!(MatrixSetupPreset::from_str(slug), Some(preset));
        assert_eq!(MatrixSetupPreset::from_flags(choc, hotswap, rgb), preset);
    }
    assert_eq!(MatrixSetupPreset::parse("unknown-preset"), None);
}
