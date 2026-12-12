use crate::model::{
    ArtifactError, ArtifactErrorCode, ArtifactFile, Contour, ExportArtifact, ProjectDoc, Severity,
};

pub(super) fn export(
    document: &ProjectDoc,
    contours: &[Contour],
) -> Result<ExportArtifact, ArtifactError> {
    let config = document.mechanical.as_ref().ok_or_else(|| {
        ArtifactError::new(
            ArtifactErrorCode::Validation,
            "Configure a mechanical plate first",
        )
    })?;
    let assembly = crate::mechanical::resolve(document, contours);
    if let Some(finding) = assembly
        .diagnostics
        .iter()
        .find(|finding| finding.severity == Severity::Error)
    {
        return Err(ArtifactError::new(
            ArtifactErrorCode::Validation,
            &finding.message,
        ));
    }
    let mut geometry = String::new();
    // Resolution publishes the finalized CAD switch-plate profile here, including cutouts.
    for Contour { points, .. } in &assembly.plate_contours {
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            if a == b {
                continue;
            }
            geometry.push_str(&format!("  (gr_line (start {:.6} {:.6}) (end {:.6} {:.6}) (stroke (width 0.05) (type solid)) (layer \"Edge.Cuts\"))\n", a.x, -a.y, b.x, -b.y));
        }
    }
    for mount in assembly
        .case
        .bodies
        .iter()
        .filter(|entry| entry.body.effective_role() == crate::model::BodyRole::Plate)
        .flat_map(|entry| boardstudio_core_kernel::case::readers::body_mount_drills(&entry.body))
    {
        geometry.push_str(&format!("  (footprint \"Mechanical:MountingHole\" (layer \"F.Cu\") (at {:.6} {:.6}) (attr board_only exclude_from_pos_files exclude_from_bom) (pad \"\" np_thru_hole circle (at 0 0) (size {:.6} {:.6}) (drill {:.6}) (layers \"*.Cu\" \"*.Mask\")))\n", mount.at.x, -mount.at.y, mount.diameter, mount.diameter, mount.diameter));
    }
    let board = format!(
        "(kicad_pcb (version 20241229) (generator \"BoardStudio\")\n  (general (thickness {:.6}))\n  (paper \"A4\")\n  (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (38 \"B.Mask\" user) (39 \"F.Mask\" user) (44 \"Edge.Cuts\" user))\n{geometry})\n",
        config.plate_thickness
    );
    let settings = serde_json::json!({"meta":{"filename":"mechanical-plate.kicad_pro","version":1},"board":{"design_settings":{"defaults":{"board_outline_line_width":0.05},"rules":{"min_hole_clearance":0.25,"min_hole_to_hole":0.25}}},"text_variables":{"PLATE_THICKNESS_MM":config.plate_thickness.to_string(),"FABRICATION_TYPE":"MECHANICAL PLATE — NO CIRCUITRY"}});
    Ok(ExportArtifact {
        snapshot_token: format!("mechanical:{}:{}", document.id, document.revision),
        revision: document.revision,
        skipped_utilities: vec![],
        diagnostics: assembly
            .diagnostics
            .into_iter()
            .filter(|finding| finding.severity == Severity::Warning)
            .map(|finding| finding.message)
            .collect(),
        files: vec![
            ArtifactFile {
                filename: "mechanical-plate.kicad_pcb".into(),
                content: board,
            },
            ArtifactFile {
                filename: "mechanical-plate.kicad_pro".into(),
                content: serde_json::to_string_pretty(&settings).map_err(|error| {
                    ArtifactError::new(ArtifactErrorCode::Internal, error.to_string())
                })?,
            },
            ArtifactFile {
                filename: "FABRICATION.md".into(),
                content: format!(
                    "# Mechanical plate\n\nRevision: {}\nThickness: {} mm\n\nThis is a separate mechanical plate, with no circuitry, copper tracks, vias or electrical nets. Edge.Cuts contains closed perimeter and switch cutouts. Mounting holes are non-plated through holes. Request no copper and no plated holes from the fabricator. Confirm material, finished thickness, machining tolerances and minimum cutout radii before ordering. Inspect generated Gerber and drill files in a CAM viewer and verify physical switch, stabilizer, PCB and enclosure fit. This project is not an electrical PCB export.\n",
                    document.revision, config.plate_thickness
                ),
            },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry2d::contour_bounds;
    use crate::model::{BodyRole, CaseKind, EnclosureArchitecture, TwoPieceSpec};
    use std::process::Command;
    /// `kicad-cli` without an AppImage launcher's library paths, which break KiCad's binaries.
    fn kicad_cli() -> Command {
        let mut command = Command::new("kicad-cli");
        if std::env::var_os("APPIMAGE").is_some() || std::env::var_os("APPDIR").is_some() {
            for name in [
                "APPDIR",
                "APPIMAGE",
                "LD_LIBRARY_PATH",
                "GSETTINGS_SCHEMA_DIR",
            ] {
                command.env_remove(name);
            }
        }
        command
    }
    fn fixture() -> (ProjectDoc, Vec<Contour>) {
        let mut doc = ProjectDoc::empty("plate-test", "Plate test");
        doc.boards.push(serde_json::from_value(serde_json::json!({"id":"board","name":"Board","outlineIds":[],"partIds":[],"netIds":[],"thickness":1.6,"traces":[],"vias":[]})).unwrap());
        doc.mechanical = Some(serde_json::from_value(serde_json::json!({
            "boardId":"board","method":"pcb-fr4","architecture":{"kind":"rigid"},"plateThickness":1.5,
            "plateFoamThickness":0,"pcbThickness":1.6,"bottomFoamThickness":0,
            "bottomThickness":2,"plateToPcb":3.5,"wallThickness":2,
            "clearance":0.2,"profiles":[],"mounts":[{"id":"mount","at":{"x":4,"y":4},"kind":"hole","holeDiameter":2.2,"bossDiameter":5}]
        })).unwrap());
        let mut contours: Vec<Contour> = serde_json::from_value(serde_json::json!([
            {"hole":false,"points":[{"x":0,"y":0},{"x":40,"y":0},{"x":40,"y":30},{"x":0,"y":30}]},
            {"hole":true,"points":[{"x":10,"y":10},{"x":24,"y":10},{"x":24,"y":24},{"x":10,"y":24}]}
        ]))
        .unwrap();
        contours[1].points = (0..64)
            .map(|index| {
                let angle = index as f64 * std::f64::consts::TAU / 64.0;
                crate::model::Vec2 {
                    x: 20.0 + 7.0 * angle.cos(),
                    y: 15.0 + 7.0 * angle.sin(),
                }
            })
            .collect();
        (doc, contours)
    }
    #[test]
    fn fr4_edge_cuts_match_the_clipped_cad_plate_for_two_piece_mounts() {
        let (mut doc, contours) = fixture();
        let spec = TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 2.0,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
        };
        for architecture in [
            EnclosureArchitecture::TwoPiece { spec: spec.clone() },
            EnclosureArchitecture::TopMount {
                two_piece: spec.clone(),
            },
            EnclosureArchitecture::BottomMount { two_piece: spec },
        ] {
            let config = doc.mechanical.as_mut().unwrap();
            config.architecture = architecture.clone();
            config.closure_mounts = Some(vec![]);
            config.part_processes = Some(vec![
                crate::mechanical::default_layer_process(
                    "plate",
                    crate::model::PlateMethod::PcbFr4,
                    1.5,
                ),
                crate::mechanical::default_layer_process(
                    "top-case",
                    crate::model::PlateMethod::Printed,
                    8.0,
                ),
                crate::mechanical::default_layer_process(
                    "bottom",
                    crate::model::PlateMethod::Printed,
                    2.0,
                ),
            ]);
            let assembly = crate::mechanical::resolve(&doc, &contours);
            assert!(
                !assembly.generation_blocked,
                "{architecture:?}: {:?}",
                assembly.diagnostics
            );
            let plate = assembly
                .case
                .bodies
                .iter()
                .find(|entry| {
                    entry.body.kind == CaseKind::Plate && entry.body.role == Some(BodyRole::Plate)
                })
                .unwrap();
            let (nominal_min, _) = contour_bounds(&assembly.nominal_plate_contours);
            let (clipped_min, _) = contour_bounds(&plate.contours);
            assert!(
                clipped_min.x > nominal_min.x,
                "fixture must exercise clipping"
            );
            assert!(plate.contours.iter().any(|contour| contour.hole));
            let mut expected = Vec::new();
            for contour in &plate.contours {
                for (a, b) in contour
                    .points
                    .iter()
                    .zip(contour.points.iter().cycle().skip(1))
                {
                    expected.push(format!(
                        "  (gr_line (start {:.6} {:.6}) (end {:.6} {:.6})",
                        a.x, -a.y, b.x, -b.y
                    ));
                }
            }
            let result =
                export(&doc, &contours).unwrap_or_else(|err| panic!("{architecture:?}: {err:?}"));
            let edges: Vec<_> = result.files[0]
                .content
                .lines()
                .filter(|line| line.starts_with("  (gr_line "))
                .map(|line| line.split_once(" (stroke").unwrap().0)
                .collect();
            assert_eq!(edges, expected, "{architecture:?}");
        }
    }

    #[test]
    fn plate_has_closed_cuts_npth_and_no_circuitry() {
        let (doc, contours) = fixture();
        let result = export(&doc, &contours).unwrap();
        let board = &result.files[0].content;
        assert_eq!(board.matches("(gr_line ").count(), 68);
        assert!(board.contains("(thickness 1.500000)"));
        assert!(board.contains("np_thru_hole"));
        assert!(!board.contains("(net "));
        assert!(!board.contains("(segment "));
        assert!(!board.contains("(via "));
        assert!(
            result
                .files
                .iter()
                .any(|file| file.filename.ends_with(".kicad_pro"))
        );
    }
    #[test]
    fn warns_on_sharp_fr4_routed_cutouts_and_rejects_default_narrow_slots_and_drills() {
        let (mut doc, mut contours) = fixture();
        contours[1].points = vec![
            crate::model::Vec2 { x: 10.0, y: 10.0 },
            crate::model::Vec2 { x: 24.0, y: 10.0 },
            crate::model::Vec2 { x: 24.0, y: 24.0 },
            crate::model::Vec2 { x: 10.0, y: 24.0 },
        ];
        let exported = export(&doc, &contours).unwrap();
        assert!(
            exported
                .diagnostics
                .iter()
                .any(|message| message.contains("routed corner radius")),
            "sharp FR-4 corners should remain advisory warnings: {:?}",
            exported.diagnostics
        );

        // Even without an explicit JLC preset (default/legacy FR-4 config), narrow slots
        // (< 1.0 mm) and undersized NPTH drills (< 0.5 mm) must still block FR-4 plate export.
        let mut narrow_slot = contours.clone();
        narrow_slot[1].points = vec![
            crate::model::Vec2 { x: 10.0, y: 10.0 },
            crate::model::Vec2 { x: 24.0, y: 10.0 },
            crate::model::Vec2 { x: 24.0, y: 10.5 },
            crate::model::Vec2 { x: 10.0, y: 10.5 },
        ];
        let slot_error = export(&doc, &narrow_slot).unwrap_err();
        assert_eq!(slot_error.code, ArtifactErrorCode::Validation);
        assert!(
            slot_error.message.contains("slot"),
            "{}",
            slot_error.message
        );

        doc.mechanical.as_mut().unwrap().mounts[0].hole_diameter = 0.3;
        let drill_error = export(&doc, &contours).unwrap_err();
        assert_eq!(drill_error.code, ArtifactErrorCode::Validation);
        assert!(
            drill_error.message.contains("hole"),
            "{}",
            drill_error.message
        );
    }
    #[test]
    fn export_requires_mechanical_configuration() {
        let (mut doc, contours) = fixture();
        doc.mechanical = None;
        let error = export(&doc, &contours).unwrap_err();
        assert_eq!(error.code, ArtifactErrorCode::Validation);
        assert!(error.message.contains("mechanical"), "{}", error.message);
    }
    #[test]
    fn export_skips_duplicate_contour_vertices_and_formats_npth_mounts() {
        let (doc, mut contours) = fixture();
        let first = contours[0].points[0];
        contours[0].points.insert(1, first);
        let result = export(&doc, &contours).unwrap();
        assert_eq!(result.snapshot_token, "mechanical:plate-test:0");
        let board = &result.files[0].content;
        // Duplicate vertex on outer perimeter is skipped, keeping the exact 68 edge segments.
        assert_eq!(board.matches("(gr_line ").count(), 68);
        assert!(board.contains("(at 4.000000 -4.000000)"));
        assert!(board.contains("(drill 2.200000)"));
        let fab = result
            .files
            .iter()
            .find(|f| f.filename == "FABRICATION.md")
            .unwrap();
        assert!(fab.content.contains("1.5 mm"));
    }
    #[test]
    #[ignore = "requires KiCad CLI 10; run explicitly for manufacturing export validation"]
    fn kicad_10_exports_actual_gerber_and_npth_drill() {
        let version = kicad_cli().arg("--version").output().unwrap();
        assert!(String::from_utf8_lossy(&version.stdout).starts_with("10."));
        let (doc, contours) = fixture();
        let result = export(&doc, &contours).unwrap();
        let dir =
            std::env::temp_dir().join(format!("boardstudio-mechanical-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for file in &result.files {
            std::fs::write(dir.join(&file.filename), &file.content).unwrap();
        }
        let board = dir.join("mechanical-plate.kicad_pcb");
        let output = dir.join("cam");
        for args in [
            vec!["pcb", "export", "gerbers", "--layers", "Edge.Cuts"],
            vec![
                "pcb",
                "export",
                "drill",
                "--format",
                "excellon",
                "--excellon-separate-th",
            ],
        ] {
            let result = kicad_cli()
                .args(args)
                .arg("--output")
                .arg(&output)
                .arg(&board)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        let paths: Vec<_> = std::fs::read_dir(&output)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        let gerber = paths
            .iter()
            .find(|p| p.extension().is_some_and(|e| e == "gm1"))
            .unwrap();
        assert!(std::fs::read_to_string(gerber).unwrap().contains("M02*"));
        let drill = paths
            .iter()
            .find(|p| {
                p.to_string_lossy().contains("NPTH") && p.extension().is_some_and(|e| e == "drl")
            })
            .unwrap();
        assert!(std::fs::read_to_string(drill).unwrap().contains("C2.200"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
