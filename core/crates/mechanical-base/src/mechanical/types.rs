//! Shared mechanical resolver state, outline expansion cache, and bundled switch/stabilizer profiles.

use crate::model::*;

pub struct MechanicalResolver<'a> {
    pub document: &'a ProjectDoc,
    pub config: &'a MechanicalConfiguration,
    pub result: MechanicalAssembly,
}

impl<'a> MechanicalResolver<'a> {
    pub fn issue(&mut self, id: &str, severity: Severity, message: &str, targets: Vec<String>) {
        if severity == Severity::Error {
            self.result.generation_blocked = true;
        }
        self.result.diagnostics.push(Finding {
            id: format!("mechanical:{id}"),
            severity,
            scope: Scope::Case,
            message: message.into(),
            target_ids: targets,
        });
    }

    pub fn resolve_frame_contours_with_offset(
        &mut self,
        contours: &[Contour],
        extra_offset: f64,
    ) -> Vec<Contour> {
        let mut frame_contours = contours.to_vec();
        if super::stack::frame_dimensions_are_valid(self.config) {
            match expanded_outline(
                contours,
                self.config.wall_thickness + self.config.clearance + extra_offset,
                self.document.revision,
            ) {
                Ok(expanded) => {
                    frame_contours = expanded;
                    if is_monolithic_tray(self.config) {
                        // Recessed tray: the switch plate drops inside the cavity on the
                        // PCB outline, leaving `clearance` to the cavity wall. Never alias
                        // the plate to the outer shell silhouette.
                        self.result.plate_contours = contours.to_vec();
                    } else if !self.config.architecture.is_gasket() {
                        self.result.plate_contours = frame_contours.clone();
                    }
                }
                Err(message) => {
                    self.issue("frame-outline", Severity::Error, &message, vec![]);
                }
            }
        }
        frame_contours
    }

    pub fn resolve_frame_contours(&mut self, contours: &[Contour]) -> Vec<Contour> {
        self.resolve_frame_contours_with_offset(contours, 0.0)
    }
}

/// FNV-1a hash over outline points plus the offset, so cache lookups reject
/// mismatches on one `u64` compare before paying for slice equality.
fn expanded_outline_cache_hash(contours: &[Contour], amount_bits: u64) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut mix = |bits: u64| {
        hash ^= bits;
        hash = hash.wrapping_mul(0x100000001b3);
    };
    mix(amount_bits);
    for contour in contours {
        mix(contour.hole as u64);
        mix(contour.points.len() as u64);
        for point in &contour.points {
            mix(point.x.to_bits());
            mix(point.y.to_bits());
        }
    }
    hash
}

pub fn expanded_outline(
    contours: &[Contour],
    amount: f64,
    revision: u64,
) -> Result<Vec<Contour>, String> {
    use std::cell::RefCell;
    use std::collections::VecDeque;

    type CacheKey = (Vec<Contour>, u64);
    type CacheEntry = (u64, CacheKey, Result<Vec<Contour>, String>);
    thread_local! {
        static EXPANDED_OUTLINE_CACHE: RefCell<VecDeque<CacheEntry>> =
            const { RefCell::new(VecDeque::new()) };
    }
    let amount_bits = if amount == 0.0 {
        0.0_f64.to_bits()
    } else {
        amount.to_bits()
    };
    let hash = expanded_outline_cache_hash(contours, amount_bits);
    if let Some(hit) = EXPANDED_OUTLINE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let pos = cache
            .iter()
            .position(|(cached_hash, (cached_contours, cached_bits), _)| {
                *cached_hash == hash
                    && *cached_bits == amount_bits
                    && cached_contours.as_slice() == contours
            })?;
        let entry = cache.remove(pos)?;
        let result = entry.2.clone();
        cache.push_back(entry);
        Some(result)
    }) {
        return hit;
    }

    // Direct kernel offset of the outer contours, mirroring the old
    // dummy-body `case::prepare` clearance path (including its zero-amount
    // cleaning and `mechanical-frame-outline` diagnostics); holes pass
    // through unoffset, as before.
    let outers: Vec<Contour> = contours.iter().filter(|c| !c.hole).cloned().collect();
    let result = crate::case::offset_outer_contours(&outers, amount, "mechanical-frame-outline")
        .map(|mut expanded| {
            expanded.extend(contours.iter().filter(|c| c.hole).cloned());
            expanded
        });
    let _ = revision;
    EXPANDED_OUTLINE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 32 {
            cache.pop_front();
        }
        cache.push_back((hash, (contours.to_vec(), amount_bits), result.clone()));
    });
    result
}

/// Bundled fit geometry with documented switch dimensions.
pub fn builtin_profile(
    definition_id: String,
    source: MechanicalBuiltinProfile,
    plate_to_pcb: f64,
) -> Result<MechanicalPartProfile, String> {
    use boardstudio_core_kicad_source::mechanical_extract::{
        MechanicalPurpose, PurposeMapping, extract, pcb_mounting_holes, plate_cutout_contours,
        profile_source,
    };
    if !plate_to_pcb.is_finite() || plate_to_pcb <= 0.0 {
        return Err("Profile engagement must be positive finite millimetres".into());
    }
    let (name, source_text, family, square_cutout) = match source {
        MechanicalBuiltinProfile::MxSwitch => (
            "SW_MX_1u",
            None,
            Some(MechanicalSwitchFamily::Mx),
            Some((14.0, 1.5, Vec2 { x: 1.4, y: 1.6 })),
        ),
        MechanicalBuiltinProfile::ChocV1Switch => (
            "Kailh PG1350 Choc v1",
            None,
            Some(MechanicalSwitchFamily::ChocV1),
            Some((14.0, 1.3, Vec2 { x: 1.2, y: 1.4 })),
        ),
        MechanicalBuiltinProfile::ChocV2Switch => (
            "Kailh PG1353 Choc v2",
            None,
            Some(MechanicalSwitchFamily::ChocV2),
            Some((14.0, 1.5, Vec2 { x: 1.4, y: 1.6 })),
        ),
        MechanicalBuiltinProfile::GateronLowProfileSwitch => (
            "Gateron KS-27 / KS-33",
            None,
            Some(MechanicalSwitchFamily::GateronLowProfile),
            Some((14.0, 1.2, Vec2 { x: 1.2, y: 1.2 })),
        ),
        MechanicalBuiltinProfile::MxStab2u => (
            "STAB_MX_2u",
            Some(include_str!(
                "../../../../tests/fixtures/mechanical/STAB_MX_2u.kicad_mod"
            )),
            None,
            None,
        ),
        MechanicalBuiltinProfile::MxStab625u => (
            "STAB_MX_6.25u",
            Some(include_str!(
                "../../../../tests/fixtures/mechanical/STAB_MX_6.25u.kicad_mod"
            )),
            None,
            None,
        ),
    };
    let is_library_geometry = source_text.is_some();
    let mut source_geometry = None;
    let mut pcb_holes = None;
    let cutouts = if let Some(source_text) = source_text {
        let raw = extract(source_text, &[]).map_err(|e| format!("{e:?}"))?;
        let mappings: Vec<_> = raw
            .primitives
            .iter()
            .filter_map(|primitive| {
                let purpose = if primitive.layer.as_deref() == Some("Eco2.User") {
                    MechanicalPurpose::PlateCutout
                } else if matches!(
                    &primitive.geometry,
                    MechanicalShape::Drill {
                        plated: Some(false),
                        ..
                    }
                ) {
                    MechanicalPurpose::ElectricalPcbMountingHole
                } else {
                    return None;
                };
                Some(PurposeMapping {
                    source_id: Some(primitive.id.clone()),
                    kind: None,
                    layer: None,
                    purpose,
                })
            })
            .collect();
        let geometry = extract(source_text, &mappings).map_err(|e| format!("{e:?}"))?;
        source_geometry =
            Some(profile_source(source_text, &mappings).map_err(|e| format!("{e:?}"))?);
        pcb_holes = Some(pcb_mounting_holes(&geometry).map_err(|e| format!("{e:?}"))?);
        plate_cutout_contours(&geometry, 0.005).map_err(|e| format!("{e:?}"))?
    } else if let Some((width, _, _)) = square_cutout {
        vec![crate::geometry2d::centered_rect(Vec2 { x: width, y: width }).to_vec()]
    } else {
        Vec::new()
    };
    if cutouts.is_empty() {
        return Err("Bundled profile has no mapped plate contours".into());
    }
    let supported_thickness = if let Some((_, _, range)) = square_cutout {
        Some(range)
    } else if family == Some(MechanicalSwitchFamily::Mx) {
        Some(Vec2 { x: 1.4, y: 1.6 })
    } else {
        None
    };
    let manufacturer_source = match family {
        Some(MechanicalSwitchFamily::Mx) => {
            "Cherry MX datasheet: https://datasheet.octopart.com/MX1A-11NW-Cherry-datasheet-34676.pdf; 5.0 mm nominal mounting datum; 1.5 mm nominal plate"
        }
        Some(MechanicalSwitchFamily::ChocV1) => {
            "Kailh PG1350 drawing CPG135001D01-16: https://m.kailhswitch.com/Content/upload/pdf/202215927/CPG135001D01-16.pdf?rnd=121; 3.5 mm mounting datum; 1.3 mm nominal plate"
        }
        Some(MechanicalSwitchFamily::ChocV2) => {
            "Kailh PG1353 drawing CPG135301D03: https://www.kailhswitch.com/Content/upload/pdf/202015927/PG135301D03.pdf; 5.0 mm mounting datum; 1.5 mm nominal plate"
        }
        Some(MechanicalSwitchFamily::GateronLowProfile) => {
            "BoardStudio KS-27 / KS-33 fit baseline: 4.0 mm mounting datum, 1.2 mm nominal plate"
        }
        None => "",
    };
    Ok(MechanicalPartProfile {
        source_geometry,
        pcb_holes,
        clearance_volumes: None,
        openings: None,
        clearances: None,
        switch_family: family,
        socket: None,
        definition_id,
        source: if is_library_geometry {
            format!(
                "marbastlib@6b0a9a73f579e377816d60b58eac2b3252de7868:footprints/marbastlib-mx.pretty/{name}.kicad_mod:CERN-OHL-P-2.0:Eco2.User; chord deviation <=0.005mm; {manufacturer_source}; PCB-mount stabilizers only"
            )
        } else {
            format!("{manufacturer_source}; Board Studio standard 14 x 14 mm plate opening")
        },
        cutouts,
        plate_to_pcb,
        supported_thickness,
    })
}

pub fn resolve_target<'a>(
    doc: &'a ProjectDoc,
    target: &boardstudio_model::mechanical::change::MechanicalTarget,
) -> Result<(String, Option<&'a PhysicalBoardInstance>), String> {
    match target {
        boardstudio_model::mechanical::change::MechanicalTarget::Board { board_id } => {
            Ok((board_id.clone(), None))
        }
        boardstudio_model::mechanical::change::MechanicalTarget::Instance { instance_id } => {
            let hardware = doc
                .hardware
                .as_ref()
                .ok_or_else(|| "Physical instances are unavailable".to_owned())?;
            let instance = hardware
                .instances
                .iter()
                .find(|instance| instance.id == *instance_id)
                .ok_or("The selected physical instance is unavailable")?;
            Ok((instance.board_id.clone(), Some(instance)))
        }
    }
}

/// Default rim-top Z (above `pcb_top`) of a recessed tray, framing the switch
/// plate (`+5.0`) and keycap skirts with a `+3.0 mm` bezel.
pub const TRAY_RECESSED_RIM_TOP_MM: f64 = 8.0;

/// Coaxial driver-access diameter cut into the switch plate above each tray
/// standoff so top-entry M2 screws clear an `Ø4.2` head.
pub const TRAY_PLATE_DRIVER_HOLE_MM: f64 = 4.4;

/// A monolithic printed/CNC tray tub: the plate drops inside the cavity and no
/// shell-to-shell closure exists. Stacked (sheet + middle-frame) and integrated
/// trays keep their legacy shared-silhouette stack behavior.
pub fn is_monolithic_tray(config: &MechanicalConfiguration) -> bool {
    config.architecture.is_tray()
}

/// Push one [`BodyOp::SubtractPrism`] cut onto a body. Op ids suffix the
/// running op count (`{hint}:{n}`) so repeated cuts stay unique within the
/// body. All Stage-3 producers (ports, attachment pockets, module access
/// openings, component cutouts) cut ops-only: bodies always carry stock
/// `Extrude` ops by the time cuts apply, so no legacy `CaseOpening` fallback
/// exists here.
pub fn push_subtract_prism(
    body: &mut CaseBody,
    id_hint: &str,
    ring: ExactRing,
    z_min: f64,
    z_max: f64,
    semantic: Option<FeatureSemantic>,
) {
    let id = format!("{id_hint}:{}", body.ops.len());
    body.ops.push(BodyOp::SubtractPrism {
        id,
        ring,
        z_min,
        z_max,
        semantic,
    });
}

/// Legacy-opening policy for [`push_prism_cut`] when the target body carries
/// no exact-shell ops yet.
///
/// 1B-XD COORDINATOR: delete this enum with [`push_prism_cut`] once lane 1B-1
/// rewrites `top_windows.rs` to emit `BodyOp`s directly (the last caller via
/// `compilers/shared.rs`). All lane-1B-3 call sites use [`push_subtract_prism`].
pub enum LegacyCutDedup<'a> {
    /// Append the opening unconditionally (top-window cuts, attachment pockets).
    Append,
    /// Skip the append when an equal opening is already present
    /// (seam-straddled ports, module access openings).
    SkipIfPresent,
    /// Replace an existing opening equal to the pre-fit original, else append
    /// (fitted ports keep a single entry per wall).
    ReplaceOriginal(&'a CaseOpening),
}

/// Record one prism cut on a body: a [`BodyOp::SubtractPrism`] op when the
/// body already carries ops, else a legacy [`CaseOpening`] tagged in
/// `feature_semantics`. Op ids suffix the running op count (`{hint}:{n}`) so
/// repeated cuts stay unique within the body. Shared by top-window cuts,
/// attachment pockets, port cuts, and module access openings. A `None`
/// semantic leaves legacy openings untagged (module access openings carry no
/// `feature_semantics` entry).
///
/// 1B-XD COORDINATOR: deprecated dual-mode shim kept only for `top_windows.rs`
/// (lane 1B-1, via `compilers/shared.rs`). Delete with [`LegacyCutDedup`].
pub fn push_prism_cut(
    body: &mut CaseBody,
    id_hint: &str,
    ring: ExactRing,
    opening: CaseOpening,
    // Ops-path `SubtractPrism` semantic and legacy-path `feature_semantics`
    // tag are separate: module access openings tag only the ops path.
    // Callers validate opening geometry upstream (ports via
    // `straddled_bodies`, attachments via spec checks); no guard here.
    semantic: Option<FeatureSemantic>,
    legacy_semantic: Option<FeatureSemantic>,
    dedup: LegacyCutDedup<'_>,
) {
    if !body.ops.is_empty() {
        let id = format!("{id_hint}:{}", body.ops.len());
        body.ops.push(BodyOp::SubtractPrism {
            id,
            ring,
            z_min: opening.z,
            z_max: opening.z + opening.height,
            semantic,
        });
        return;
    }
    let tag = |body: &mut CaseBody, position: usize| {
        if let Some(semantic) = legacy_semantic {
            body.feature_semantics
                .insert(format!("opening:{position}"), semantic);
        }
    };
    let openings = body.openings.get_or_insert_with(Vec::new);
    match dedup {
        LegacyCutDedup::Append => {
            let position = openings.len();
            openings.push(opening);
            tag(body, position);
        }
        LegacyCutDedup::SkipIfPresent => {
            if !openings.contains(&opening) {
                let position = openings.len();
                openings.push(opening);
                tag(body, position);
            }
        }
        LegacyCutDedup::ReplaceOriginal(original) => {
            if let Some(position) = openings.iter().position(|existing| existing == original) {
                openings[position] = opening;
                tag(body, position);
            } else {
                let position = openings.len();
                openings.push(opening);
                tag(body, position);
            }
        }
    }
}
