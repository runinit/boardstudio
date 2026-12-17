use boardstudio_core::model::*;

#[test]
fn artifact_import_protocol_preserves_authoritative_source_in_document_json() {
    let source = "(footprint \"Fixture\" (layer \"F.Cu\") (fp_rect (start -2 -2) (end 2 2) (layer \"F.CrtYd\") (width 0.05)))";
    let imported =
        boardstudio_core::artifact::import_footprint(source, "fixture").expect("import footprint");
    assert_eq!(imported.definition.id, "fixture");
    let mut authored_envelope = imported.definition.clone();
    authored_envelope
        .envelope_source
        .as_mut()
        .unwrap()
        .courtyard = Some(EnvelopeOrigin::Authored);
    authored_envelope.courtyard = vec![
        Vec2 { x: -10.0, y: -4.0 },
        Vec2 { x: 10.0, y: -4.0 },
        Vec2 { x: 10.0, y: 4.0 },
        Vec2 { x: -10.0, y: 4.0 },
    ];
    let compiled = boardstudio_core::artifact::compile_footprints(&[FootprintCompileJob {
        id: "authored-envelope-job".into(),
        definition: authored_envelope.clone(),
        side: Side::Back,
    }])
    .expect("compile authored envelope");
    assert_eq!(compiled[0].geometry.courtyard, authored_envelope.courtyard);
    assert_eq!(compiled[0].geometry.side, Side::Back);
    assert_eq!(
        compiled[0].definition.kicad_source,
        authored_envelope.kicad_source
    );

    let mut unsupported = imported.definition.clone();
    unsupported.kicad_source.as_mut().unwrap().format_version = 2;
    let unsupported_error =
        boardstudio_core::artifact::compile_footprints(&[FootprintCompileJob {
            id: "unsupported-job".into(),
            definition: unsupported,
            side: Side::Front,
        }])
        .unwrap_err();
    assert!(matches!(
        unsupported_error,
        ArtifactError {
            code: ArtifactErrorCode::Unsupported,
            ..
        }
    ));
    let mut document = ProjectDoc::empty("source-fixture", "Source fixture");
    document.definitions.push(imported.definition);

    let serialized = serde_json::to_string(&document).unwrap();
    let value: serde_json::Value = serde_json::from_str(&serialized).unwrap();
    assert_eq!(value["definitions"][0]["kicadSource"]["source"], source);
    let restored: ProjectDoc = serde_json::from_str(&serialized).unwrap();
    assert_eq!(
        restored.definitions[0]
            .kicad_source
            .as_ref()
            .unwrap()
            .source,
        source
    );
    assert_eq!(restored, document);
    let mut authored = serde_json::to_value(ProjectDoc::empty("authored", "Authored")).unwrap();
    authored["definitions"] = serde_json::json!([{
        "id":"authored-part", "name":"Authored", "kind":"custom", "courtyard":[], "pads":[]
    }]);
    let authored: ProjectDoc = serde_json::from_value(authored).unwrap();
    assert!(authored.definitions[0].kicad_source.is_none());

    let mut engine = boardstudio_core::CoreEngine::new();
    engine.open(document.clone()).expect("open");
    let mut replacement = document.clone();
    replacement.name = "Replaced".into();
    let command = EditCommand {
        base_revision: 0,
        transaction_id: "replace".into(),
        phase: EditPhase::Commit,
        target_ids: vec![],
        operation: EditOperation::ReplaceDocument {
            document: Box::new(replacement),
        },
    };
    let commit = engine.apply_edit(command).expect("replace");
    assert!(matches!(
        commit,
        boardstudio_core::EditOutcome::Committed(_)
    ));
    let undone = engine.undo().expect("undo");
    assert_eq!(
        undone.document.definitions[0]
            .kicad_source
            .as_ref()
            .unwrap()
            .source,
        source
    );
    let redone = engine.redo().expect("redo");
    assert_eq!(
        redone.document.definitions[0]
            .kicad_source
            .as_ref()
            .unwrap()
            .source,
        source
    );
}
