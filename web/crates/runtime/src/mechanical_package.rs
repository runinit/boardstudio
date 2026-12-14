//! Native-testable formatting for mechanical export package files.

use boardstudio_core_kernel::case::readers::body_mount_drills;
use boardstudio_model::model::{
    BodyRole, CaseIR, EnclosureArchitecture, Finding, MechanicalAssembly, MechanicalConfiguration,
    PlateMethod, ProjectDoc, Severity,
};
use boardstudio_web_host::cad_jobs::StlVerificationReport;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MechanicalPackageScope {
    Full,
    Jlc3dpStl,
    JlcCncStep,
}

impl MechanicalPackageScope {
    pub(crate) fn includes_body(self, method: &PlateMethod) -> bool {
        match self {
            Self::Full => true,
            Self::Jlc3dpStl => *method == PlateMethod::Printed,
            Self::JlcCncStep => *method == PlateMethod::Cnc,
        }
    }

    pub fn missing_parts_message(self) -> &'static str {
        match self {
            Self::Full => "The selected board has no mechanical parts.",
            Self::Jlc3dpStl => {
                "No printed parts are configured. Set a part to 3D printing in Case."
            }
            Self::JlcCncStep => "No CNC parts are configured. Set Bottom or Plate to CNC in Case.",
        }
    }

    pub(crate) fn findings<'a>(
        self,
        assembly: &'a MechanicalAssembly,
        configuration: &'a MechanicalConfiguration,
    ) -> impl Iterator<Item = &'a Finding> {
        assembly.diagnostics.iter().filter(move |finding| {
            self == Self::Full
                || !is_dfm(finding)
                // Core emits the body ID first and any feature ID second.
                || finding.target_ids.first().is_none_or(|id| {
                    self.includes_body(body_process_method(configuration, id))
                        && assembly.case.bodies.iter().any(|body| body.body.id == *id)
                })
        })
    }

    pub fn check(
        self,
        assembly: &MechanicalAssembly,
        configuration: &MechanicalConfiguration,
    ) -> Result<(), MechanicalPackageBlocker> {
        if assembly.closure_holes_blocking_fabrication() {
            return Err(MechanicalPackageBlocker::UnsavedPcbHoles);
        }
        let errors = self
            .findings(assembly, configuration)
            .filter(|finding| finding.severity == Severity::Error)
            .collect::<Vec<_>>();
        // Core folds all DFM errors into generation_blocked, including errors
        // outside this package. A blocker without an error still blocks export.
        let unexplained_block = assembly.generation_blocked
            && !assembly
                .diagnostics
                .iter()
                .any(|finding| is_dfm(finding) && finding.severity == Severity::Error);
        if unexplained_block || errors.iter().any(|finding| !is_dfm(finding)) {
            return Err(MechanicalPackageBlocker::Assembly);
        }
        if !assembly
            .case
            .bodies
            .iter()
            .any(|body| self.includes_body(body_process_method(configuration, &body.body.id)))
        {
            return Err(MechanicalPackageBlocker::NoParts);
        }
        if !errors.is_empty() {
            return Err(MechanicalPackageBlocker::Dfm);
        }
        Ok(())
    }

    pub fn has_warnings(
        self,
        assembly: &MechanicalAssembly,
        configuration: &MechanicalConfiguration,
    ) -> bool {
        self.findings(assembly, configuration)
            .any(|finding| finding.severity == Severity::Warning)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MechanicalPackageBlocker {
    UnsavedPcbHoles,
    NoParts,
    Assembly,
    Dfm,
}

pub const SAVE_PCB_HOLES_MESSAGE: &str = "Save automatic closure locations in Case before exporting the PCB so mounting bosses receive PCB holes.";

fn is_dfm(finding: &Finding) -> bool {
    finding.id.starts_with("mechanical:dfm:")
}

pub(crate) use boardstudio_core_mechanical::mechanical::rules::body_process_method;

/// Typed role for one generated case body: the Core-emitted part descriptor
/// wins when the assembly carries descriptors, otherwise the body's own
/// effective role. Body classification must use this instead of string-ID checks.
pub(crate) fn case_body_role(assembly: &MechanicalAssembly, body: &CaseIR) -> BodyRole {
    assembly
        .part_descriptors
        .iter()
        .find(|descriptor| descriptor.id == body.body.id)
        .map(|descriptor| descriptor.role)
        .unwrap_or_else(|| body.body.role)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VerifiedStl {
    pub part_id: String,
    pub path: String,
    pub report: StlVerificationReport,
}

pub(crate) fn dfm_report(
    assembly: &MechanicalAssembly,
    configuration: &MechanicalConfiguration,
    scope: MechanicalPackageScope,
    verified_stls: &[VerifiedStl],
) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(&serde_json::json!({
        "revision": assembly.revision,
        "scope": scope,
        "findings": scope.findings(assembly, configuration).collect::<Vec<_>>(),
        "verifiedStls": verified_stls,
    }))
    .map_err(|error| format!("Could not serialize mechanical DFM report: {error}"))
}

pub(crate) fn push_mechanical_file(
    files: &mut Vec<(String, Vec<u8>)>,
    paths: &mut BTreeSet<String>,
    path: String,
    bytes: Vec<u8>,
) -> Result<(), String> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(format!(
            "Mechanical exporter produced an unsafe path: {path}"
        ));
    }
    if !paths.insert(path.clone()) {
        return Err(format!(
            "Mechanical exporter produced a duplicate path: {path}"
        ));
    }
    files.push((path, bytes));
    Ok(())
}

pub(crate) fn mechanical_filename_component(value: &str) -> String {
    filename_component(value, "_-", '-')
}

pub(crate) fn filename_component(value: &str, punctuation: &str, replacement: char) -> String {
    let mut result = String::with_capacity(value.len());
    let mut in_replacement = false;
    for character in value.chars() {
        if character.is_ascii_alphanumeric() || punctuation.contains(character) {
            result.push(character);
            in_replacement = false;
        } else if !in_replacement {
            result.push(replacement);
            in_replacement = true;
        }
    }
    result
}

pub(crate) fn mechanical_stl(
    mesh: &boardstudio_web_host::cad_jobs::CadMesh,
) -> Result<Vec<u8>, String> {
    if !mesh.positions.len().is_multiple_of(9) || mesh.positions.len() != mesh.normals.len() {
        return Err("CAD returned incomplete mechanical STL triangles.".into());
    }
    let triangles = mesh.positions.len() / 9;
    let triangle_count = u32::try_from(triangles)
        .map_err(|_| "Mechanical STL exceeds the supported triangle count.".to_owned())?;
    let byte_length = 84usize
        .checked_add(
            triangles
                .checked_mul(50)
                .ok_or_else(|| "Mechanical STL is too large.".to_owned())?,
        )
        .ok_or_else(|| "Mechanical STL is too large.".to_owned())?;
    let mut bytes = vec![0u8; byte_length];
    const HEADER: &[u8] = b"Board Studio mechanical part; coordinates in millimetres";
    bytes[..HEADER.len()].copy_from_slice(HEADER);
    bytes[80..84].copy_from_slice(&triangle_count.to_le_bytes());
    for triangle in 0..triangles {
        let offset = 84 + triangle * 50;
        for component in 0..3 {
            let value = mesh.normals[triangle * 9 + component];
            bytes[offset + component * 4..offset + component * 4 + 4]
                .copy_from_slice(&value.to_le_bytes());
        }
        for component in 0..9 {
            let value = mesh.positions[triangle * 9 + component];
            let index = offset + 12 + component * 4;
            bytes[index..index + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    Ok(bytes)
}

pub(crate) fn mechanical_xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn serialized_enum_label<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub(crate) fn mechanical_fabrication_notes(
    document: &ProjectDoc,
    assembly: &MechanicalAssembly,
    scope: MechanicalPackageScope,
    verified_stls: &[VerifiedStl],
) -> String {
    let Some(configuration) = document.mechanical.as_ref() else {
        return String::new();
    };
    let mut hardware = configuration.hardware.clone().unwrap_or_default();
    hardware.extend(assembly.generated_hardware.iter().cloned());
    let plate_body = assembly
        .case
        .bodies
        .iter()
        .find(|body| case_body_role(assembly, body) == BodyRole::Plate);
    let mounts = plate_body
        .map(|body| body_mount_drills(&body.body))
        .unwrap_or_default();
    let method = serialized_enum_label(&configuration.method);
    let mount = match &configuration.architecture {
        EnclosureArchitecture::Tray { .. } => "tray",
        EnclosureArchitecture::Rigid { .. } => "rigid",
        EnclosureArchitecture::TopMount { .. } => "top-mount",
        EnclosureArchitecture::BottomMount { .. } => "bottom-mount",
        EnclosureArchitecture::IntegratedPlate { .. } => "integrated-plate",
        EnclosureArchitecture::Sandwich { .. } => "sandwich",
        EnclosureArchitecture::Gasket { .. } => "gasket",
        EnclosureArchitecture::TwoPiece { .. } => "two-piece",
    };
    let plate_to_pcb = plate_body
        .and_then(|body| assembly.stack.iter().find(|layer| layer.id == body.body.id))
        .map_or(configuration.plate_to_pcb, |layer| layer.z);
    let material_note = if method == "pcb-fr4" {
        "Plate substrate: FR4, no copper or plated holes. Confirm grade, finish and thickness tolerance with the fabricator."
    } else {
        "Material grade, finish and mechanical properties must be selected with the fabricator; no material grade is inferred from the process choice."
    };
    let mount_notes = if mounts.is_empty() {
        "none".to_owned()
    } else {
        mounts
            .iter()
            .map(|item| {
                format!(
                    "{}: diameter {} mm at ({}, {}) mm",
                    item.id, item.diameter, item.at.x, item.at.y
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    };
    let mounting_notes = mounting_hardware_notes(document);
    let hardware_notes = if hardware.is_empty() {
        "- No hardware specifications recorded.".to_owned()
    } else {
        hardware
            .iter()
            .map(|item| {
                format!(
                    "- {}: {} × {}; thread {}; length {} mm; part {}, mount {}{}{}",
                    item.id,
                    item.quantity,
                    item.designation,
                    item.thread,
                    item.length,
                    item.part_id,
                    item.feature_id,
                    item.tolerance
                        .as_ref()
                        .map(|value| format!("; tolerance {value}"))
                        .unwrap_or_default(),
                    item.notes
                        .as_ref()
                        .map(|value| format!("; {value}"))
                        .unwrap_or_default(),
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let processes = {
        let lines: Vec<_> = configuration
            .part_processes
            .iter()
            .flatten()
            .filter(|part| {
                boardstudio_core_mechanical::mechanical::rules::is_mechanical_process_target(
                    &part.part_id,
                )
            })
            .map(|part| {
                let thickness = if boardstudio_core_mechanical::mechanical::rules::has_configurable_process_thickness(
                    &part.part_id,
                ) {
                    part.thickness.map_or_else(
                        || "thickness inherited from the resolved stack".to_owned(),
                        |thickness| format!("finished thickness {thickness} mm"),
                    )
                } else if let Some(resolved) = assembly
                    .stack
                    .iter()
                    .find(|layer| layer.id == part.part_id)
                    .map(|layer| layer.thickness)
                    .or_else(|| {
                        assembly
                            .case
                            .bodies
                            .iter()
                            .find(|body| body.body.id == part.part_id)
                            .map(|body| body.body.thickness)
                    })
                {
                    format!("resolved thickness {resolved} mm")
                } else {
                    "thickness derived from resolved geometry".to_owned()
                };
                format!(
                    "- {}: {}; material {}; {thickness}; constraint set {}{}",
                    part.part_id,
                    serialized_enum_label(&part.method),
                    part.material,
                    part.constraints_version,
                    part.profile
                        .map(|profile| format!("; profile {}", serialized_enum_label(&profile)))
                        .unwrap_or_default(),
                )
            })
            .collect();
        if lines.is_empty() {
            "- No per-part overrides.".into()
        } else {
            lines.join("\n")
        }
    };
    let gasket_note = if let Some(compression) = configuration.architecture.gasket_compression() {
        format!(
            "\nGasket stock: EVA, {} mm uncompressed; {}% nominal assembly compression. Exported assembly strips depict compressed thickness; cut the strip outlines from the specified uncompressed stock.\n",
            compression.free_thickness_mm,
            100.0 * compression.preload_ratio
        )
    } else {
        String::new()
    };
    let critical_fits = configuration
        .critical_fits
        .as_ref()
        .filter(|items| !items.is_empty())
        .map(|items| {
            items
                .iter()
                .map(|fit| {
                    let length = (fit.to.x - fit.from.x).hypot(fit.to.y - fit.from.y);
                    format!(
                        "- {}: {} — {}: {:.3} mm, {}; from ({}, {}) to ({}, {}) mm.",
                        fit.id,
                        fit.part_id,
                        fit.label,
                        length,
                        fit.tolerance,
                        fit.from.x,
                        fit.from.y,
                        fit.to.x,
                        fit.to.y
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_else(|| "- No critical dimension annotations recorded.".into());
    let openings = assembly
        .nominal_plate_contours
        .iter()
        .filter(|contour| contour.hole)
        .enumerate()
        .map(|(index, contour)| {
            let min_x = contour.points.iter().map(|point| point.x).fold(f64::INFINITY, f64::min);
            let max_x = contour.points.iter().map(|point| point.x).fold(f64::NEG_INFINITY, f64::max);
            let min_y = contour.points.iter().map(|point| point.y).fold(f64::INFINITY, f64::min);
            let max_y = contour.points.iter().map(|point| point.y).fold(f64::NEG_INFINITY, f64::max);
            format!(
                "- Opening {}: {:.3} × {:.3} mm; review the full contour for corner radii and retention tabs.",
                index + 1,
                max_x - min_x,
                max_y - min_y
            )
        })
        .collect::<Vec<_>>();
    let openings = if openings.is_empty() {
        "- No profile openings.".to_owned()
    } else {
        openings.join("\n")
    };
    let profiles = if configuration.profiles.is_empty() {
        "- No mechanical profiles configured.".to_owned()
    } else {
        configuration
            .profiles
            .iter()
            .map(|profile| format!("- {}: {}", profile.definition_id, profile.source))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let diagnostics = scope
        .findings(assembly, configuration)
        .map(|finding| {
            format!(
                "- {}: {}",
                serialized_enum_label(&finding.severity),
                finding.message
            )
        })
        .collect::<Vec<_>>();
    let diagnostics = if diagnostics.is_empty() {
        "- No resolver diagnostics.".to_owned()
    } else {
        diagnostics.join("\n")
    };
    let pcb_note = if scope == MechanicalPackageScope::Full {
        "\nThe assembled STEP includes an unpopulated PCB reference. Component solids are excluded. The PCB reference is provided for assembly fit review.\n"
    } else {
        ""
    };
    let plate_foam_emitted = assembly
        .stack
        .iter()
        .find(|layer| layer.id == "plate-foam")
        .map_or(0.0, |layer| layer.thickness);
    let bottom_foam_emitted = assembly
        .stack
        .iter()
        .find(|layer| layer.id == "bottom-foam")
        .map_or(0.0, |layer| layer.thickness);
    let mut notes = format!(
        "# Mechanical fabrication specification\n\nRevision: {}\nProcess: {method}\nMount system: {mount}\nPlate finished thickness: {} mm\nPCB nominal thickness: {} mm\nPlate-to-PCB distance: {plate_to_pcb} mm\nPlate foam thickness: {plate_foam_emitted} mm\nBottom foam thickness: {bottom_foam_emitted} mm\nWall thickness: {} mm\n\n{pcb_note}\n## Material and hardware\n\n{material_note}\nPlate mounting holes: {mount_notes}.\nHardware specifications (metadata only; threads are not modeled):\n{hardware_notes}\nFastener compatibility, washers, inserts, torque, gasket material and adhesive specifications are not inferred from hole diameter. Review recorded hardware against the assembled stack before ordering.\n\nElectronic mounting hardware (socketed MCUs; ordered separately from case bodies):\n{mounting_notes}\n\nPer-part process specifications:\n{processes}\n{gasket_note}\n## Critical fit and process allowances\n\nPlate STEP, STL, SVG, DXF and KiCad geometry uses the same resolved millimetre design. Explicit radial opening allowance: {} mm. Foam retains nominal exclusions. No automatic shrinkage, kerf or tool-radius compensation has been applied. Account for the recorded opening allowance before applying any additional reviewed CAM compensation; preserve the nominal source. CNC internal corners require a compatible tool radius or explicitly reviewed relief. Printed shrinkage and cut-sheet kerf require a measured process coupon. Critical interfaces: switch retention, stabilizer cutouts, plate-to-PCB distance, fastener fit and battery clearance. Confirm each before fabrication.\n\nRecorded critical dimensions:\n{critical_fits}\n\nNominal opening extents (bounding dimensions, not replacement profiles):\n{openings}\n\nProfile sources:\n{profiles}\n\nDiagnostics:\n{diagnostics}\n",
        assembly.revision,
        configuration.plate_thickness,
        configuration.pcb_thickness,
        configuration.wall_thickness,
        configuration.opening_allowance.unwrap_or(0.0)
    );
    notes.push_str("\n## JLCPCB process baselines\n\nSee dfm-report.json for the findings from the configured process profiles. Confirm material-specific limits with the fabricator.\n");
    if !verified_stls.is_empty() {
        use std::fmt::Write;
        notes.push_str("\n## Verified binary STL\n\nStandard Print uses 0.01 mm deflection and 0.087 rad angular tolerance. Each part passed watertightness and manifold checks on the exported coordinates.\n\n");
        for stl in verified_stls {
            let _ = writeln!(
                notes,
                "- {} — {} triangles, {:.3} cm³",
                stl.path, stl.report.triangles, stl.report.volume_cm3,
            );
        }
    }
    notes
}

/// Typed electronic mounting BOM lines (socketed MCUs), separate from the
/// fabricated case bodies and fastener hardware. A board whose mount data is
/// invalid reports a warning line here; KiCad export still fails closed so
/// corrupt mounts never ship silently.
pub(crate) fn mounting_hardware_notes(document: &ProjectDoc) -> String {
    let mut lines = Vec::new();
    for board in &document.boards {
        match boardstudio_core_artifact::artifact::kicad::mounting_bom_for_board(
            document, &board.id,
        ) {
            Ok(items) => lines.extend(items.into_iter().map(|item| {
                let extent = item
                    .length_mm
                    .map_or_else(String::new, |length| format!("; {:.2} mm", length));
                let pitch = item
                    .pitch_mm
                    .map_or_else(String::new, |pitch| format!("; {:.2} mm pitch", pitch));
                format!(
                    "- {} ({}): {} × {} ({}){}{}; {}",
                    item.reference,
                    item.part_id,
                    item.count,
                    item.kind.as_str(),
                    item.group_id,
                    pitch,
                    extent,
                    item.description,
                )
            })),
            Err(error) => lines.push(format!(
                "- Board {}: socket mounting BOM unavailable ({}).",
                board.id,
                error.format_with_diagnostics()
            )),
        }
    }
    if lines.is_empty() {
        "- No socketed mounting hardware.".to_owned()
    } else {
        lines.join("\n")
    }
}

pub(crate) fn critical_fit_drawing(
    assembly: &MechanicalAssembly,
    configuration: &boardstudio_model::model::MechanicalConfiguration,
) -> Result<String, String> {
    use boardstudio_model::model::Vec2;

    let contours = &assembly.nominal_plate_contours;
    let fits = configuration.critical_fits.as_deref().unwrap_or_default();
    let mut hardware = configuration.hardware.clone().unwrap_or_default();
    hardware.extend(assembly.generated_hardware.iter().cloned());
    let referenced_parts = fits
        .iter()
        .map(|fit| fit.part_id.as_str())
        .chain(hardware.iter().map(|item| item.part_id.as_str()))
        .collect::<BTreeSet<_>>();
    let reference_bodies = assembly
        .case
        .bodies
        .iter()
        .filter(|entry| {
            case_body_role(assembly, entry) != BodyRole::Plate
                && referenced_parts.contains(entry.body.id.as_str())
        })
        .collect::<Vec<_>>();
    let points = contours
        .iter()
        .flat_map(|contour| contour.points.iter())
        .chain(fits.iter().flat_map(|fit| [&fit.from, &fit.to]))
        .chain(reference_bodies.iter().flat_map(|entry| {
            entry
                .contours
                .iter()
                .flat_map(|contour| contour.points.iter())
        }))
        .collect::<Vec<_>>();
    if points.is_empty() {
        return Err("No plate geometry for critical-fit drawing.".into());
    }
    if points
        .iter()
        .any(|point| !point.x.is_finite() || !point.y.is_finite())
    {
        return Err("Invalid critical-fit coordinates.".into());
    }
    let min_x = points
        .iter()
        .map(|point| point.x)
        .fold(f64::INFINITY, f64::min);
    let max_x = points
        .iter()
        .map(|point| point.x)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_y = points
        .iter()
        .map(|point| point.y)
        .fold(f64::INFINITY, f64::min);
    let max_y = points
        .iter()
        .map(|point| point.y)
        .fold(f64::NEG_INFINITY, f64::max);
    let width = max_x - min_x;
    let height = max_y - min_y;
    let path_data = |points: &[Vec2]| {
        points
            .iter()
            .enumerate()
            .map(|(index, point)| {
                format!(
                    "{} {} {}",
                    if index == 0 { "M" } else { "L" },
                    point.x,
                    -point.y
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let paths = contours
        .iter()
        .map(|contour| format!("<path d=\"{} Z\"/>", path_data(&contour.points)))
        .collect::<String>();
    let reference_paths = reference_bodies
        .iter()
        .map(|entry| {
            let paths = entry
                .contours
                .iter()
                .map(|contour| format!("<path d=\"{} Z\"/>", path_data(&contour.points)))
                .collect::<String>();
            format!(
                "<g data-part=\"{}\" fill=\"none\" stroke=\"#8c959b\" stroke-width=\"0.1\" stroke-dasharray=\"0.7 0.5\">{paths}</g>",
                mechanical_xml_escape(&entry.body.id)
            )
        })
        .collect::<String>();
    let mounts = assembly
        .case
        .bodies
        .iter()
        .find(|body| case_body_role(assembly, body) == BodyRole::Plate)
        .into_iter()
        .flat_map(|body| body_mount_drills(&body.body))
        .map(|mount| {
            format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\"/>",
                mount.at.x,
                -mount.at.y,
                mount.diameter / 2.0
            )
        })
        .collect::<String>();
    let mut dimensions = String::new();
    for fit in fits {
        let dx = fit.to.x - fit.from.x;
        let dy = fit.to.y - fit.from.y;
        let length = dx.hypot(dy);
        if !length.is_finite() || length <= 0.0 {
            return Err("Critical-fit endpoints must be distinct.".into());
        }
        let offset = Vec2 {
            x: -dy / length * 5.0,
            y: dx / length * 5.0,
        };
        let a = Vec2 {
            x: fit.from.x + offset.x,
            y: fit.from.y + offset.y,
        };
        let b = Vec2 {
            x: fit.to.x + offset.x,
            y: fit.to.y + offset.y,
        };
        let label = format!(
            "{}: {} — {:.3} mm {}",
            fit.part_id, fit.label, length, fit.tolerance
        );
        dimensions.push_str(&format!(
            "<g data-fit=\"{}\"><path d=\"M {} {} L {} {} M {} {} L {} {}\" fill=\"none\" stroke=\"#42657a\" stroke-width=\"0.12\"/><path d=\"M {} {} L {} {}\" fill=\"none\" stroke=\"#42657a\" stroke-width=\"0.15\" marker-start=\"url(#dimension-arrow)\" marker-end=\"url(#dimension-arrow)\"/><text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"2.2\" fill=\"#23495e\">{}</text></g>",
            mechanical_xml_escape(&fit.id),
            fit.from.x, -fit.from.y, a.x, -a.y,
            fit.to.x, -fit.to.y, b.x, -b.y,
            a.x, -a.y, b.x, -b.y,
            (a.x + b.x) / 2.0,
            -(a.y + b.y) / 2.0 - 1.0,
            mechanical_xml_escape(&label),
        ));
    }
    let mut callouts = String::new();
    for (index, item) in hardware.iter().enumerate() {
        let mount = assembly
            .case
            .bodies
            .iter()
            .find(|entry| entry.body.id == item.part_id)
            .and_then(|entry| {
                body_mount_drills(&entry.body)
                    .into_iter()
                    .find(|mount| mount.id == item.feature_id)
            })
            .ok_or_else(|| {
                format!(
                    "Hardware {} is not linked to a generated mounting feature.",
                    item.id
                )
            })?;
        let x = max_x + 12.0;
        let y = -max_y + index as f64 * 9.0;
        let label = format!(
            "{} × {}; {} × {} mm",
            item.quantity, item.designation, item.thread, item.length
        );
        let feature = format!(
            "{}/{}{}",
            item.part_id,
            item.feature_id,
            item.tolerance
                .as_ref()
                .map(|value| format!("; {value}"))
                .unwrap_or_default()
        );
        callouts.push_str(&format!(
            "<g data-hardware=\"{}\"><path d=\"M {} {} L {} {}\" fill=\"none\" stroke=\"#705b35\" stroke-width=\"0.12\"/><circle cx=\"{}\" cy=\"{}\" r=\"0.4\" fill=\"#705b35\"/><text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"2.3\" fill=\"#493a21\">{}<tspan x=\"{}\" dy=\"3\">{}</tspan></text></g>",
            mechanical_xml_escape(&item.id),
            mount.at.x, -mount.at.y, x - 2.0, y,
            mount.at.x, -mount.at.y,
            x, y, mechanical_xml_escape(&label), x, mechanical_xml_escape(&feature),
        ));
    }
    let drawing_width = width + if hardware.is_empty() { 40.0 } else { 135.0 };
    let drawing_height = (height + 50.0).max(hardware.len() as f64 * 9.0 + 40.0);
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{drawing_width}mm\" height=\"{drawing_height}mm\" viewBox=\"{} {} {drawing_width} {drawing_height}\"><defs><marker id=\"dimension-arrow\" viewBox=\"0 0 10 10\" refX=\"5\" refY=\"5\" markerWidth=\"3\" markerHeight=\"3\" orient=\"auto-start-reverse\"><path d=\"M 0 0 L 10 5 L 0 10 Z\" fill=\"#42657a\"/></marker></defs>{reference_paths}<g fill=\"none\" stroke=\"#111\" stroke-width=\"0.15\">{paths}{mounts}<path d=\"M {min_x} {} v 4 M {max_x} {} v 4 M {min_x} {} H {max_x}\"/></g>{dimensions}{callouts}<g font-family=\"sans-serif\" font-size=\"2.5\" fill=\"#111\"><text x=\"{min_x}\" y=\"{}\">NOMINAL ASSEMBLY XY — CRITICAL FIT REVIEW</text><text x=\"{min_x}\" y=\"{}\">Extents: {:.3} × {:.3} mm</text><text x=\"{min_x}\" y=\"{}\">Nominal geometry; see specification for opening allowance.</text><text x=\"{min_x}\" y=\"{}\">Hardware callouts are specifications; threads are not modeled.</text><text x=\"{min_x}\" y=\"{}\">See FABRICATION.md for fit and hardware specifications.</text></g></svg>",
        min_x - 20.0,
        -max_y - 20.0,
        -min_y + 5.0,
        -min_y + 5.0,
        -min_y + 7.0,
        -max_y - 10.0,
        -min_y + 12.0,
        width,
        height,
        -min_y + 17.0,
        -min_y + 22.0,
        -min_y + 27.0,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_web_host::cad_jobs::CadMesh;

    #[test]
    fn dfm_manifest_links_findings_and_verification_to_the_exported_part() {
        use boardstudio_model::model::{Finding, Scope, Severity};

        let mut document = crate::test_support::TestDoc::new("test")
            .board("board", &[])
            .build();
        document.revision = 12;
        let configuration = crate::test_support::default_mech_config("board");
        document.mechanical = Some(configuration.clone());
        let mut assembly = boardstudio_application::CoreEngine::resolve_mechanical(
            &document,
            &[boardstudio_model::model::Contour {
                hole: false,
                points: [(0., 0.), (60., 0.), (60., 40.), (0., 40.)]
                    .map(|(x, y)| boardstudio_model::model::Vec2 { x, y })
                    .to_vec(),
            }],
        );
        assembly.diagnostics.clear();
        assembly.diagnostics.push(Finding {
            id: "mechanical:dfm:wall:bottom".into(),
            scope: Scope::Case,
            severity: Severity::Warning,
            message: "Check wall thickness".into(),
            target_ids: vec!["bottom".into()],
        });
        let verified = [VerifiedStl {
            part_id: "bottom".into(),
            path: "3d-print-stl/1-Bottom.stl".into(),
            report: StlVerificationReport {
                triangles: 240,
                bounds_mm: [[0., 0., 0.], [10., 20., 2.]],
                volume_cm3: 0.4,
                watertight_f32: true,
                manifold_f32: true,
                deflection_mm: 0.01,
            },
        }];
        let manifest: serde_json::Value = serde_json::from_slice(
            &dfm_report(
                &assembly,
                &configuration,
                MechanicalPackageScope::Jlc3dpStl,
                &verified,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["revision"], 12);
        assert_eq!(manifest["scope"], "jlc3dp-stl");
        assert_eq!(manifest["findings"][0]["id"], "mechanical:dfm:wall:bottom");
        assert_eq!(manifest["findings"][0]["targetIds"][0], "bottom");
        assert_eq!(manifest["verifiedStls"][0]["partId"], "bottom");
        assert_eq!(
            manifest["verifiedStls"][0]["path"],
            "3d-print-stl/1-Bottom.stl"
        );
        assert_eq!(manifest["verifiedStls"][0]["report"]["triangles"], 240);
        assert_eq!(
            manifest["verifiedStls"][0]["report"]["watertight_f32"],
            true
        );
    }

    #[test]
    fn xml_escaping_protects_all_markup_delimiters() {
        assert_eq!(
            mechanical_xml_escape("A&B <C> \"D\" 'E'"),
            "A&amp;B &lt;C&gt; &quot;D&quot; &apos;E&apos;"
        );
    }

    #[test]
    fn mechanical_paths_reject_traversal_and_duplicates() {
        let mut files = Vec::new();
        let mut paths = BTreeSet::new();
        assert!(push_mechanical_file(&mut files, &mut paths, "../escape".into(), vec![]).is_err());
        assert!(
            push_mechanical_file(&mut files, &mut paths, "plate/plate.stl".into(), vec![1]).is_ok()
        );
        assert!(
            push_mechanical_file(&mut files, &mut paths, "plate/plate.stl".into(), vec![2])
                .is_err()
        );
        assert_eq!(files.len(), 1);
    }

    #[test]
    fn mounting_notes_list_socketed_hardware_separately_from_case_bodies() {
        use boardstudio_model::model::{
            Board, McuPinPreset, MechanicalPartProfile, Pad, PadShape, Part, PartDefinition,
            PartKind, PcbSocketPreset, Pose2, ProjectDoc, Side, SocketKind, Vec2,
        };

        let mut document = ProjectDoc::empty("doc", "Document");
        document.definitions.push(PartDefinition {
            hardware_profile: None,
            input_profile: None,
            mechanical_profile: Some(MechanicalPartProfile {
                source_geometry: None,
                pcb_holes: None,
                clearance_volumes: None,
                openings: None,
                clearances: None,
                supported_thickness: None,
                switch_family: None,
                socket: None,
                socket_layout: None,
                underside_purpose: None,
                definition_id: "mcu-def".into(),
                source: "test".into(),
                cutouts: vec![],
                plate_to_pcb: 0.0,
            }),
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
            id: "mcu-def".into(),
            name: "Test MCU".into(),
            kind: PartKind::Controller,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: std::collections::BTreeMap::new(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![],
            pads: ["D0", "D1"]
                .into_iter()
                .enumerate()
                .map(|(i, id)| Pad {
                    id: id.into(),
                    number: format!("{}", i + 1),
                    at: Vec2 {
                        x: -7.62,
                        y: -1.27 + i as f64 * 2.54,
                    },
                    size: Vec2 { x: 1.7, y: 1.7 },
                    shape: PadShape::Circle,
                    drill: Some(1.0),
                    plated: None,
                    side: None,
                    rotation: None,
                    net_id: None,
                })
                .collect(),
            models: None,
            generator: None,
        });
        let mut part = Part {
            anchor: None,
            id: "mcu".into(),
            definition_id: "mcu-def".into(),
            reference: "U1".into(),
            pose: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            keycap: None,
            outline: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        };
        part.set_socket_kind(Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::MillMax315,
            mcu_pin: McuPinPreset::MachinedRoundPin,
        }));
        document.parts.push(part);
        document.boards.push(Board {
            id: "board".into(),
            name: "Main board".into(),
            outline_ids: vec![],
            part_ids: vec!["mcu".into()],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });

        let notes = mounting_hardware_notes(&document);
        assert!(notes.contains("U1 (mcu): 2 × mcu-pin"), "{notes}");
        assert!(notes.contains("Mill-Max 315"), "{notes}");
        assert!(notes.contains("2.54 mm pitch"), "{notes}");

        document.parts[0].set_socket_kind(None);
        assert_eq!(
            mounting_hardware_notes(&document),
            "- No socketed mounting hardware."
        );
    }

    #[test]
    fn stl_writer_emits_the_binary_triangle_record() {
        let mesh = CadMesh {
            positions: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            normals: vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0],
        };
        let bytes = mechanical_stl(&mesh).unwrap();
        assert_eq!(bytes.len(), 134);
        assert_eq!(u32::from_le_bytes(bytes[80..84].try_into().unwrap()), 1);
        assert_eq!(f32::from_le_bytes(bytes[108..112].try_into().unwrap()), 1.0);
    }
}
