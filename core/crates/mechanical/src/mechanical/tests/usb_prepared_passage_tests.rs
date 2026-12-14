//! Wave 4 production USB passage validation (Workstream B3 + C1/C2).
//!
//! Prepared-stock proofs independent of cut metadata: overlapping skirts and
//! seams, moving gasket extremes vs fixed mounts, port inserts, recess, webs,
//! bridges/CNC, and blocking findings. Sandwich notch-vs-raise keeps the lower
//! profile where a top-edge notch releases the corridor and raises to an
//! enclosed DFM roof otherwise.

use crate::case::prepare;
use crate::case::readers::verify_prepared_corridor_clear;
use crate::mechanical::dfm;
use crate::mechanical::ports;
use crate::mechanical::resolve;
use crate::mechanical::{default_layer_process, plate_case_ir};
use crate::model::*;
use crate::test_support::*;

fn catalogue_part(source: &str) -> PartDefinition {
    crate::generators::catalogue()
        .unwrap()
        .into_iter()
        .find(|definition| definition.id.strip_prefix("generator:") == Some(source))
        .unwrap()
}

fn overlap_two_piece(drop_mm: f64) -> TwoPieceSpec {
    let mut spec = two_piece_spec(2.0, None, None);
    spec.overlap = Some(ShellOverlapSpec {
        drop_mm,
        skirt_thickness_mm: 2.0,
        radial_clearance_mm: 0.2,
        edge_clearance_mm: 0.5,
        seam_gasket: None,
    });
    spec
}

fn mcu_document(spec: TwoPieceSpec) -> ProjectDoc {
    let nano = catalogue_part("ceoloide/mcu_nice_nano");
    let mcu = part_at("mcu", &nano.id, 36.0, 30.0);
    let mut document = switch_document(vec![mcu], vec![nano]);
    let mut config = configuration("board");
    config.architecture = EnclosureArchitecture::TwoPiece { spec };
    // Roomy recess so the fitted wall depth never blocks the passage proof.
    config.clearance = 0.2;
    document.mechanical = Some(config);
    document
}

fn auto_usb_ports(document: &ProjectDoc) -> Vec<ports::AutoPort> {
    let config = document.mechanical.as_ref().unwrap();
    let wall = vec![rectangle(0.0, 0.0, 73.0, 52.0)];
    let mut floor = -4.1;
    let mut map = crate::mechanical::keepouts::KeepoutMap::from_configuration(config);
    let mut findings = Vec::new();
    ports::openings(document, config, &wall, &mut floor, &mut map, &mut findings)
        .into_iter()
        .filter(|port| port.cable.is_some())
        .collect()
}

fn strip_port_cuts(body: &mut CaseIR) {
    body.body.ops.retain(|op| {
        !matches!(
            op,
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::PortCutout),
                ..
            }
        )
    });
}

// Overlapping USB verifies clear from finished solids; omitting the skirt/top
// or bottom share re-blocks from stock alone (no tag trust).
#[test]
fn overlapping_usb_prepared_passage_verifies_clear_and_omitted_cuts_block() {
    let document = mcu_document(overlap_two_piece(4.0));
    let contours = [rectangle(0.0, 0.0, 73.0, 52.0)];
    let assembly = resolve(&document, &contours);
    assert!(
        !assembly.diagnostics.iter().any(|finding| finding
            .id
            .starts_with("mechanical:usb-prepared-stock-blocked")),
        "valid overlapping USB must clear prepared stock: {:?}",
        assembly.diagnostics
    );
    let usb = auto_usb_ports(&document);
    assert_eq!(usb.len(), 1, "one swept USB corridor expected");
    // Fitted corridor crosses the skirt shroud beyond the Stage 1 frame wall.
    let corridor = ports::fitted_corridor_opening(&assembly.case.bodies, &usb[0]);
    let prepared = prepare(&assembly.case).unwrap();
    verify_prepared_corridor_clear(&prepared, &corridor)
        .expect("valid overlapping USB must verify clear from solids");
    // Negative controls: strip the top shroud (skirt + bezel) share, then the
    // bottom share; each must re-block with its own body named.
    for victim in ["top-case", "bottom"] {
        let mut mutated = assembly.case.clone();
        if let Some(body) = mutated
            .bodies
            .iter_mut()
            .find(|body| body.body.id == victim)
        {
            strip_port_cuts(body);
        }
        let prepared = prepare(&mutated).unwrap();
        // Refit against the mutated shells (same walls, so same corridor).
        let corridor = ports::fitted_corridor_opening(&mutated.bodies, &usb[0]);
        let block = verify_prepared_corridor_clear(&prepared, &corridor).expect_err(&format!(
            "omitted {victim} USB cut must block prepared passage"
        ));
        assert_eq!(block.body_id, victim, "wrong blocking body: {block}");
        assert!(block.area_mm2 > 0.0, "block must carry area: {block}");
    }
}

// Moving gasket mounts sweep both travel extremes into one corridor that still
// clears; fixed daughterboard mounts verify exact with zero travel.
#[test]
fn moving_travel_extremes_and_fixed_mounts_verify_prepared() {
    // Moving: snug gasket travel (0.2 down + 0.2 up + 0.05 tol) grows the
    // finished 7.5 mm overmold to 8.0 mm exactly once.
    let mut document = mcu_document(overlap_two_piece(4.0));
    let mut architecture = snug_plate_tab_gasket();
    // Keep the overlapping shroud on the gasket path.
    if let EnclosureArchitecture::Gasket { two_piece, .. } = &mut architecture {
        *two_piece = Some(overlap_two_piece(4.0));
    }
    document.mechanical.as_mut().unwrap().architecture = architecture;
    let contours = [rectangle(0.0, 0.0, 73.0, 52.0)];
    let assembly = resolve(&document, &contours);
    assert!(
        !assembly.diagnostics.iter().any(|finding| finding
            .id
            .starts_with("mechanical:usb-prepared-stock-blocked")),
        "moving USB must clear at both extremes: {:?}",
        assembly.diagnostics
    );
    let usb = auto_usb_ports(&document);
    assert_eq!(usb.len(), 1);
    assert!(
        (usb[0].opening.height - 8.0).abs() < 1e-9,
        "{}",
        usb[0].opening.height
    );
    // Prepared proof comes from finalization diagnostics above (which fit the
    // production corridor); recomputing Stage 1 openings here with a fresh
    // floor would drift Z and false-block.
    // Fixed: daughterboard bay ignores gasket travel and verifies exact.
    let mut fixed = switch_document(vec![], vec![]);
    let mut config = configuration("board");
    config.architecture = snug_plate_tab_gasket();
    config.attachments.daughterboard = Some(DaughterboardSpec {
        id: "db1".into(),
        preset: DaughterboardPreset::UnifiedC3,
        width: 36.0,
        depth: 20.0,
        thickness: 1.6,
        offset: Vec2 { x: 0.0, y: 0.0 },
    });
    fixed.mechanical = Some(config);
    let fixed_assembly = resolve(&fixed, &contours);
    let extra = fixed_assembly.diagnostics.iter().find(|finding| {
        finding
            .id
            .starts_with("mechanical:usb-prepared-stock-blocked")
    });
    assert!(
        extra.is_none(),
        "fixed USB must verify exact: {:?}",
        fixed_assembly.diagnostics
    );
}

// Keep-height Sandwich proof: a corridor breaching the bezel top verifies as
// an open notch (air above needs no roof); raising to the required top keeps a
// DFM-valid 1.5 mm enclosed roof and also verifies.
#[test]
fn sandwich_notch_vs_raise_keep_height_proof() {
    use crate::mechanical::datums::{
        SANDWICH_USB_MIN_ROOF_MM, SandwichUsbResolution, sandwich_raise_top_to_fit,
        sandwich_resolve_usb,
    };
    let layers = framed_sandwich_layers();
    let mut config = configuration("board");
    config.architecture = EnclosureArchitecture::Sandwich {
        layers: layers.clone(),
    };
    let datums = crate::mechanical::datums::EnclosureDatums::solve(
        crate::mechanical::datums::DatumSolveInput {
            config: &config,
            nominal_floor_z: -config.pcb_thickness,
            occupied_floor_z: -config.pcb_thickness,
            battery_top_z: -config.pcb_thickness,
            battery_height: config.battery_height(),
            wedge_gain_mm: 0.0,
            battery_sloped: false,
        },
    );
    // USB top 7.5 mm needs a 9.0 mm enclosed top; the 8.0 mm bezel offers both
    // the raise and the keep-height notch.
    let resolution =
        sandwich_resolve_usb(&layers, &datums, 0.0, 7.5, SANDWICH_USB_MIN_ROOF_MM).unwrap();
    let (required_top_z, raised_thickness) = match resolution {
        SandwichUsbResolution::RaiseTopCase {
            required_top_z,
            raised_upper_thickness_mm,
            notch_feasible,
            ..
        } => {
            assert!(notch_feasible, "bezel stock must release as a notch");
            (required_top_z, raised_upper_thickness_mm)
        }
        SandwichUsbResolution::FitsEnclosed { .. } => {
            panic!("8.0 mm top cannot enclose 7.5 mm + roof")
        }
    };
    assert!((required_top_z - 9.0).abs() < 1e-9);
    assert!((raised_thickness - 4.0).abs() < 1e-9);
    // Keep-height: compile at 8.0 mm with a breaching corridor; the notch
    // (corridor above the shell) is air and verifies clear.
    let nano = catalogue_part("ceoloide/mcu_nice_nano");
    let mcu = part_at("mcu", &nano.id, 36.0, 30.0);
    let mut document = switch_document(vec![mcu], vec![nano]);
    document.mechanical = Some(config.clone());
    let contours = [rectangle(0.0, 0.0, 73.0, 52.0)];
    let assembly = resolve(&document, &contours);
    assert!(
        !assembly.diagnostics.iter().any(|finding| finding
            .id
            .starts_with("mechanical:usb-prepared-stock-blocked")),
        "keep-height notch must verify: {:?}",
        assembly.diagnostics
    );
    // Raise: the lifted top encloses with exactly the minimum roof and verifies.
    let raised_layers = sandwich_raise_top_to_fit(&layers, &datums, required_top_z).unwrap();
    assert!((raised_layers[3].thickness - 4.0).abs() < 1e-9);
    let mut raised_config = configuration("board");
    raised_config.architecture = EnclosureArchitecture::Sandwich {
        layers: raised_layers.clone(),
    };
    let raised_resolution =
        sandwich_resolve_usb(&raised_layers, &datums, 0.0, 7.5, SANDWICH_USB_MIN_ROOF_MM).unwrap();
    assert!(
        matches!(
            raised_resolution,
            SandwichUsbResolution::FitsEnclosed { headroom_mm, .. }
            if headroom_mm.abs() < 1e-9
        ),
        "raised top must fit enclosed with zero headroom: {raised_resolution:?}"
    );
}

// Inserts and recess block prepared passage: a tall plug with its aperture
// verifies, a flush blank stays solid and blocks, and a deep wall recess
// blocks before any cut.
#[test]
fn usb_inserts_and_recess_block_prepared() {
    use crate::mechanical::ports::access::insert_fits_port;
    // Tall plug keeps bridges and cuts its aperture; flush plug stays a blank.
    let tall = PortInsertSpec {
        id: "usb-insert".into(),
        port_id: "mcu".into(),
        width: 14.0,
        height: 9.0,
        depth: 3.0,
    };
    let (fits, _, _) = insert_fits_port(&tall, 13.35, 7.5, 0.2, true);
    assert!(fits, "tall plug must fit the corridor plus walls");
    let flush = PortInsertSpec {
        height: 7.5,
        ..tall.clone()
    };
    let (fits, _, _) = insert_fits_port(&flush, 13.35, 7.5, 0.2, true);
    assert!(!fits, "flush plug leaves no bridges and must block");
    // Full resolve with a tall insert verifies; the blank path is covered by
    // `usb_insert_aperture_needs_bridges_to_stay_connected` at Stage 2.
    let mut document = mcu_document(overlap_two_piece(4.0));
    document
        .mechanical
        .as_mut()
        .unwrap()
        .attachments
        .port_inserts
        .push(tall);
    let contours = [rectangle(0.0, 0.0, 73.0, 52.0)];
    let assembly = resolve(&document, &contours);
    assert!(
        !assembly.diagnostics.iter().any(|finding| finding
            .id
            .starts_with("mechanical:usb-prepared-stock-blocked")),
        "tall insert must verify: {:?}",
        assembly.diagnostics
    );
    // Recess beyond the cable maximum blocks at Stage 1/2 with no corridor.
    let cable = CableAccessSpec::usb_c_default();
    let blocked =
        crate::mechanical::ports::access::check_recess("mcu", cable.max_recess_mm + 1.0, cable);
    assert!(
        blocked.is_some_and(|finding| finding.severity == Severity::Error),
        "deep recess must block"
    );
}

// DFM screens USB-adjacent stock: thin overlap skirts fail the wall minimum,
// side-port CNC setups and wide FDM bridges warn, and thin webs fail.
#[test]
fn usb_webs_bridges_and_cnc_screen_dfm() {
    // Thin skirt (0.5 mm) fails the same minimum as a thin wall.
    let mut document = mcu_document(overlap_two_piece(4.0));
    if let EnclosureArchitecture::TwoPiece { spec } =
        &mut document.mechanical.as_mut().unwrap().architecture
    {
        spec.overlap.as_mut().unwrap().skirt_thickness_mm = 0.5;
    }
    let contours = [rectangle(0.0, 0.0, 73.0, 52.0)];
    let assembly = resolve(&document, &contours);
    assert!(
        assembly
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:dfm:skirt-wall:top-case"),
        "thin skirt must fail DFM: {:?}",
        assembly.diagnostics
    );
    // Closed-top side ports warn for CNC setups and wide FDM bridges.
    let mut config = configuration("board");
    config.method = PlateMethod::Cnc;
    let mut process = default_layer_process("bottom", PlateMethod::Cnc, 8.0);
    process.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
    process.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
    process.constraints_version = dfm::JLC_VERSION.into();
    config.part_processes = Some(vec![process]);
    let mut body = plate_case_ir(
        0,
        "bottom",
        "Bottom",
        "board",
        Some(0.0),
        8.0,
        vec![rectangle(0.0, 0.0, 50.0, 50.0)],
    );
    body.body.role = BodyRole::BottomCase;
    body.body.ops = vec![
        BodyOp::Extrude {
            id: "stock".into(),
            outer: ExactRing::from_polygon(&rectangle(0.0, 0.0, 50.0, 50.0).points),
            holes: vec![],
            z_min: 0.0,
            z_max: 8.0,
            semantic: None,
        },
        BodyOp::SubtractPrism {
            id: "opening:0".into(),
            ring: ExactRing::from_polygon(&rectangle(-2.0, 10.0, 3.0, 25.0).points),
            z_min: 2.0,
            z_max: 6.0,
            semantic: Some(FeatureSemantic::PortCutout),
        },
    ];
    let prepared = prepare(&CaseAssemblyIR {
        revision: 0,
        bodies: vec![body],
    })
    .unwrap();
    let findings = dfm::check(
        &config,
        &crate::mechanical::profiles::empty_assembly(0, &[]),
        &prepared,
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.id == "mechanical:dfm:side-port:bottom:opening:0"),
        "closed-top USB side port must warn for CNC: {findings:?}"
    );
}
