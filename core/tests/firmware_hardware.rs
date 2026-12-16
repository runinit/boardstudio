use boardstudio_core::firmware::{
    FirmwareHardware, FirmwareModuleFinding, FirmwareModuleQualification, FirmwarePhysicalInstance,
    FirmwareRequest, FirmwareScanMode, ScanPin,
};
use boardstudio_core::model::{HardwareGate, HardwareOutput, ModuleProtocol};

fn request() -> FirmwareRequest {
    FirmwareRequest {
        controller_profile: "ceoloide/mcu_nice_nano".into(),
        board_name: "host".into(),
        rows: vec![ScanPin {
            terminal: "P21".into(),
            gpio: "P0.31".into(),
        }],
        columns: vec![ScanPin {
            terminal: "P20".into(),
            gpio: "P0.29".into(),
        }],
        diode_direction: "col2row".into(),
        keymap: Some(boardstudio_core::model::KeymapConfiguration::default()),
        mode: FirmwareScanMode::Matrix,
        ..FirmwareRequest::default()
    }
}

fn module(
    id: &str,
    name: &str,
    host_instance_id: Option<&str>,
    protocol: ModuleProtocol,
    catalogue_row: Option<&str>,
    rotary_profile: Option<boardstudio_core::model::RotaryProfile>,
    gates: Vec<HardwareGate>,
) -> FirmwareModuleQualification {
    FirmwareModuleQualification {
        id: id.into(),
        name: name.into(),
        host_instance_id: host_instance_id.map(str::to_owned),
        protocol,
        catalogue_row: catalogue_row.map(str::to_owned),
        source: None,
        rotary_profile,
        gates,
    }
}

#[test]
fn hardware_qualification_blocks_firmware_for_unqualified_or_unscoped_inputs() {
    let left_instance = FirmwarePhysicalInstance {
        id: "left".into(),
        board_id: "host".into(),
    };
    let scoped = module(
        "left-trackball",
        "Left trackball",
        Some("left"),
        ModuleProtocol::PassThrough,
        None,
        None,
        vec![],
    );
    let cases = [
        (
            "unqualified module gate",
            FirmwareHardware {
                board_id: "host".into(),
                physical_instance_id: Some("left".into()),
                modules: vec![module(
                    "trackball-left",
                    "Trackball module",
                    Some("left"),
                    ModuleProtocol::Spi,
                    None,
                    None,
                    vec![HardwareGate {
                        output: HardwareOutput::Firmware,
                        code: "driver-unqualified".into(),
                        message: "Trackball firmware driver is not qualified".into(),
                    }],
                )],
                physical_instances: vec![left_instance.clone()],
                module_findings: vec![],
                embedded_circuit_ids: vec![],
            },
            "Trackball firmware driver is not qualified",
        ),
        (
            "embedded circuit",
            FirmwareHardware {
                board_id: "host".into(),
                physical_instance_id: None,
                modules: vec![],
                physical_instances: vec![],
                module_findings: vec![],
                embedded_circuit_ids: vec!["drv2605l-circuit".into()],
            },
            "Embedded module circuits require a qualified local firmware driver",
        ),
        (
            "gpio rotary without explicit timing",
            FirmwareHardware {
                board_id: "host".into(),
                physical_instance_id: None,
                modules: vec![module(
                    "vik-encoder",
                    "VIK EC11",
                    None,
                    ModuleProtocol::Gpio,
                    Some("ec11-evqwgd001"),
                    Some(boardstudio_core::model::RotaryProfile {
                        a: "gpio1".into(),
                        b: "gpio2".into(),
                        common: "gnd".into(),
                        steps: None,
                        triggers_per_rotation: None,
                        driver: Some(boardstudio_core::model::EncoderDriver::Ec11),
                    }),
                    vec![],
                )],
                physical_instances: vec![],
                module_findings: vec![],
                embedded_circuit_ids: vec![],
            },
            "local ZMK driver support is not qualified",
        ),
        (
            "invalid physical host instance",
            FirmwareHardware {
                board_id: "host".into(),
                physical_instance_id: Some("missing".into()),
                modules: vec![scoped.clone()],
                physical_instances: vec![left_instance],
                module_findings: vec![],
                embedded_circuit_ids: vec![],
            },
            "physical host instance",
        ),
        (
            "missing physical host instance",
            FirmwareHardware {
                board_id: "host".into(),
                physical_instance_id: None,
                modules: vec![scoped],
                physical_instances: vec![],
                module_findings: vec![],
                embedded_circuit_ids: vec![],
            },
            "Select a physical host instance",
        ),
        (
            "rust module connection finding",
            FirmwareHardware {
                board_id: "host".into(),
                physical_instance_id: None,
                modules: vec![],
                physical_instances: vec![],
                module_findings: vec![FirmwareModuleFinding {
                    id: "module/trackball/host-role".into(),
                    message: "Choose a host-side connector".into(),
                }],
                embedded_circuit_ids: vec![],
            },
            "Choose a host-side connector",
        ),
    ];

    for (label, hardware, expected) in cases {
        let mut req = request();
        req.hardware = Some(hardware);
        let error = boardstudio_core::firmware::generate(&req).unwrap_err();
        assert!(error.contains(expected), "{label}: {error}");
    }
}

#[test]
fn scoped_module_validation_uses_the_selected_physical_host() {
    let mut request = request();
    request.hardware = Some(FirmwareHardware {
        board_id: "host".into(),
        physical_instance_id: Some("left".into()),
        modules: vec![module(
            "right-trackball",
            "Right trackball",
            Some("right"),
            ModuleProtocol::Spi,
            None,
            None,
            vec![],
        )],
        physical_instances: vec![
            FirmwarePhysicalInstance {
                id: "left".into(),
                board_id: "host".into(),
            },
            FirmwarePhysicalInstance {
                id: "right".into(),
                board_id: "host".into(),
            },
        ],
        module_findings: vec![],
        embedded_circuit_ids: vec![],
    });
    assert!(boardstudio_core::firmware::generate(&request).is_ok());
}
