use crate::mechanical::datums::*;
use crate::mechanical::resolve;
use crate::model::*;
use crate::test_support::configuration;

#[test]
fn architectures_share_the_pcb_datum_and_resolve_their_seam_and_height() {
    let mut config = configuration("board");
    config.gasket_travel = Some(0.25);
    let two_piece = TwoPieceSpec {
        bezel_top_height: 8.0,
        bezel_margin: 2.0,
        bezel_overhang: 0.0,
        parting_seam_z: Some(1.0),
        lip: None,
        blocker: None,
    };
    for (architecture, seam, travel, floor_z, bottom_z, height) in [
        (EnclosureArchitecture::Tray, 3.5, 0.0, -8.0, -10.0, 15.0),
        (
            EnclosureArchitecture::Rigid {
                integrated_plate_frame: false,
                bottom_style: None,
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
                compression: None,
                closure: None,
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
        config.architecture = Some(architecture);
        let datums = EnclosureDatums::solve(&config, -8.0, 4.0);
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
            (datums.enclosure_top(config.architecture.as_ref()) - datums.bottom_z - height).abs()
                < 1e-9
        );
    }
}

#[test]
fn datums_match_built_gasket_and_tray_bodies() {
    use crate::test_support::{rectangle, switch_document};
    let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
    for mount in [
        MechanicalMount::Tray,
        MechanicalMount::Rigid,
        MechanicalMount::Gasket,
    ] {
        let mut doc = switch_document(Vec::new(), Vec::new());
        let mut cfg = configuration("board");
        cfg.method = PlateMethod::Printed;
        cfg.mount = mount.clone();
        if mount == MechanicalMount::Gasket {
            cfg.gasket_travel = Some(0.2);
            cfg.gasket_layout = Some(super::super::profiles::default_gasket_layout());
            cfg.internal_gasket = Some(super::super::profiles::default_internal_gasket());
        }
        doc.mechanical = Some(cfg.clone());
        let assembly = resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "{mount:?}: {:?}",
            assembly.diagnostics
        );
        let bottom = assembly
            .case
            .bodies
            .iter()
            .find(|body| body.body.id == "bottom")
            .expect("bottom body");
        let datums =
            EnclosureDatums::solve(&cfg, -cfg.pcb_thickness - cfg.bottom_foam_thickness, 0.0);
        assert!(
            (bottom.body.z.unwrap() - datums.bottom_z).abs() < 1e-9,
            "{mount:?}: bottom.z={} datums.bottom_z={}",
            bottom.body.z.unwrap(),
            datums.bottom_z
        );
        let built_floor = bottom.body.z.unwrap() + bottom.body.thickness;
        assert!(
            (built_floor - datums.floor_z).abs() < 1e-9,
            "{mount:?}: floor={} datums.floor_z={}",
            built_floor,
            datums.floor_z
        );
        if mount == MechanicalMount::Gasket {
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
        preset: None,
    });
    let datums = EnclosureDatums::solve(&config, -4.0, 6.0);
    assert!(datums.is_valid());
    assert_eq!(datums.battery_z, -7.6);
    assert_eq!(datums.under_pcb_range(), (-7.6, -1.6));
}

fn wedge_battery_config() -> MechanicalConfiguration {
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
        preset: None,
    });
    config.battery_height = 6.0;
    config
}

#[test]
fn wedge_gain_covering_the_excess_recesses_the_cell_without_dropping_the_floor() {
    let config = wedge_battery_config();
    let datums = EnclosureDatums::solve_with_occupied_and_battery(
        &config,
        -8.0,
        -8.0,
        -config.pcb_thickness,
        7.0,
        1.0,
    );
    assert!(datums.battery_recessed);
    assert_eq!(datums.floor_z, -8.0);
    assert_eq!(datums.bottom_z, -8.0 - config.bottom_thickness);
    assert_eq!(datums.battery_gasket_clearance, 0.0);
    assert!(datums.battery_z < datums.floor_z);
    assert!(datums.is_valid());
}

#[test]
fn wedge_gain_shorter_than_the_excess_drops_the_floor_by_only_the_remainder() {
    let config = wedge_battery_config();
    let datums = EnclosureDatums::solve_with_occupied_and_battery(
        &config,
        -8.0,
        -8.0,
        -config.pcb_thickness,
        7.0,
        0.5,
    );
    assert!(datums.battery_recessed);
    assert!((datums.battery_z + 8.6).abs() < 1e-9);
    assert!((datums.floor_z + 8.1).abs() < 1e-9);
    assert!((datums.bottom_z + 8.1 + config.bottom_thickness).abs() < 1e-9);
    assert!(datums.is_valid());
}

#[test]
fn gasket_clearance_is_reserved_once_above_a_recessed_cell() {
    let mut config = wedge_battery_config();
    config.mount = MechanicalMount::Gasket;
    config.gasket_travel = Some(1.0);
    let settings = crate::mechanical::profiles::default_internal_gasket();
    let clear = 1.0 + settings.tolerance;
    let datums = EnclosureDatums::solve_with_occupied_and_battery(
        &config,
        -8.0,
        -8.0,
        -config.pcb_thickness,
        7.0,
        2.0,
    );
    assert!(datums.battery_recessed);
    // The cell top sits exactly `clear` below the PCB bottom; the clearance is
    // not also folded into the floor, and the reserve is reported once.
    assert!((datums.battery_z + datums.battery_height + 1.6 + clear).abs() < 1e-9);
    assert!((datums.floor_z + 8.0 + clear).abs() < 1e-9);
    assert!((datums.battery_gasket_clearance - clear).abs() < 1e-9);
    assert!(datums.is_valid());
}
