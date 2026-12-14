use crate::mechanical::datums::*;
use crate::mechanical::resolve;
use crate::model::*;
use crate::test_support::configuration;

#[test]
fn architectures_share_the_pcb_datum_and_resolve_their_seam_and_height() {
    let mut config = configuration("board");
    let two_piece = TwoPieceSpec {
        bezel_top_height: 8.0,
        bezel_margin: 2.0,
        bezel_overhang: 0.0,
        parting_seam_z: Some(1.0),
        lip: None,
        blocker: None,
        overlap: None,
    };
    for (architecture, seam, travel, floor_z, bottom_z, height) in [
        (
            EnclosureArchitecture::default(),
            3.5,
            0.0,
            -8.0,
            -10.0,
            15.0,
        ),
        (
            EnclosureArchitecture::Rigid {
                integrated_plate_frame: false,
                bottom_style: MechanicalBottomStyle::Shell,
                middle_frame: false,
            },
            3.5,
            0.0,
            -8.0,
            -10.0,
            15.0,
        ),
        (
            EnclosureArchitecture::Gasket {
                style: GasketStyle::PoronStrip,
                carrier: GasketCarrier::Plate,
                plate_mode: PlateMode::Plated,
                compression: GasketCompressionSpec::poron_default(),
                closure: CaseClosureSpec::default_screws(),
                tuning: GasketTuningSpec::default(),
                pad: GasketPadSpec::default(),
                two_piece: None,
            },
            6.7,
            0.25,
            -8.3,
            -10.8,
            17.5,
        ),
        (
            EnclosureArchitecture::TwoPiece { spec: two_piece },
            1.0,
            0.0,
            -8.0,
            -10.0,
            18.0,
        ),
    ] {
        config.architecture = architecture;
        let datums = EnclosureDatums::solve({
            let mut i = DatumSolveInput::new(&config, -8.0);
            i.battery_height = 4.0;
            i
        });
        assert!(datums.is_valid());
        assert_eq!(datums.pcb_range(), (-1.6, 0.0));
        assert_eq!(datums.plate_range(), (3.5, 5.0));
        assert_eq!(datums.bottom_foam_z, -2.1);
        assert_eq!(datums.battery_z, -6.1);
        assert!((datums.floor_z - floor_z).abs() < 1e-9);
        assert!((datums.bottom_z - bottom_z).abs() < 1e-9);
        assert_eq!(datums.under_pcb_range(), (datums.floor_z, -1.6));
        assert_eq!(
            (datums.floor_z, datums.plate_bottom - datums.gasket_travel),
            (datums.floor_z, 3.5 - travel)
        );
        assert!((datums.parting_seam_z - seam).abs() < 1e-9);
        assert_eq!(datums.gasket_travel, travel);
        assert_eq!(datums.top_case_range(8.0), (datums.parting_seam_z, 8.0));
        assert!(
            (datums.enclosure_top(&config.architecture) - datums.bottom_z - height).abs() < 1e-9
        );
    }
}

#[test]
fn datums_match_built_gasket_and_tray_bodies() {
    use crate::test_support::{rectangle, switch_document};
    let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
    for (name, architecture) in [
        ("tray", EnclosureArchitecture::default()),
        ("rigid", crate::test_support::rigid_architecture()),
        ("gasket", EnclosureArchitecture::plate_tab_gasket_default()),
    ] {
        let mut doc = switch_document(Vec::new(), Vec::new());
        let mut cfg = configuration("board");
        cfg.method = PlateMethod::Printed;
        cfg.architecture = architecture;
        doc.mechanical = Some(cfg.clone());
        let assembly = resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "{name}: {:?}",
            assembly.diagnostics
        );
        let bottom = assembly
            .case
            .bodies
            .iter()
            .find(|body| body.body.id == "bottom")
            .expect("bottom body");
        let datums = EnclosureDatums::solve(DatumSolveInput::new(
            &cfg,
            -cfg.pcb_thickness - cfg.bottom_foam_thickness,
        ));
        assert!(
            (bottom.body.z.unwrap() - datums.bottom_z).abs() < 1e-9,
            "{name}: bottom.z={} datums.bottom_z={}",
            bottom.body.z.unwrap(),
            datums.bottom_z
        );
        let built_floor = bottom.body.z.unwrap() + bottom.body.thickness;
        assert!(
            (built_floor - datums.floor_z).abs() < 1e-9,
            "{name}: floor={} datums.floor_z={}",
            built_floor,
            datums.floor_z
        );
        if cfg.architecture.is_gasket() {
            let top = assembly
                .case
                .bodies
                .iter()
                .find(|body| body.body.id == "top-case")
                .expect("top-case body");
            assert!(
                (top.body.z.unwrap() - datums.parting_seam_z).abs() < 1e-9,
                "top.z={} datums.parting_seam_z={}",
                top.body.z.unwrap(),
                datums.parting_seam_z
            );
        }
    }
}

#[test]
fn explicit_battery_starts_at_pcb_bottom_and_sets_the_floor() {
    let mut config = configuration("board");
    config.battery = Some(MechanicalBattery {
        at: Vec2 { x: 0.0, y: 0.0 },
        cable_exit: Vec2 { x: 17.0, y: 0.0 },
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        cable_width: None,
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    let datums = EnclosureDatums::solve({
        let mut i = DatumSolveInput::new(&config, -4.0);
        i.battery_height = 6.0;
        i
    });
    assert!(datums.is_valid());
    assert_eq!(datums.battery_z, -7.6);
    assert_eq!(datums.under_pcb_range(), (-7.6, -1.6));
}

#[test]
fn sloped_battery_flag_tracks_the_recess() {
    let mut config = configuration("board");
    config.battery = Some(MechanicalBattery {
        at: Vec2 { x: 0.0, y: 0.0 },
        cable_exit: Vec2 { x: 17.0, y: 0.0 },
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        cable_width: None,
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: true,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    let solve = |wedge_gain_mm, battery_sloped| {
        let mut i = DatumSolveInput::new(&config, -8.0);
        i.occupied_floor_z = -8.0;
        i.battery_top_z = -config.pcb_thickness;
        i.battery_height = 7.0;
        i.wedge_gain_mm = wedge_gain_mm;
        i.battery_sloped = battery_sloped;
        EnclosureDatums::solve(i)
    };
    // A following pocket is only sloped when the wedge actually recesses it.
    let recessed = solve(1.0, true);
    assert!(recessed.battery_recessed);
    assert!(recessed.battery_sloped);
    // No wedge gain takes the flat path: neither recessed nor sloped.
    let flush = solve(0.0, true);
    assert!(!flush.battery_recessed);
    assert!(!flush.battery_sloped);
    // A recessed level pocket is never sloped.
    let level = solve(1.0, false);
    assert!(level.battery_recessed);
    assert!(!level.battery_sloped);
}
