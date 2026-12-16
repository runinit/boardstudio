//! Typed parametric MCU socket hardware (Wave 3F, Workstream A4).
//!
//! Parametric socket strips, female contacts, mating pins, solder tails, and
//! retained carriers are generated from resolved mount contact groups for any
//! `(pitch, row count, pin count, gap)` — never from
//! per-pin-count static STEP files. The assembled 2x12 STEP recorded in
//! `ergogen/library/manifest/kicad.json` stays a verification reference only.
//!
//! Geometry is footprint-local: XY matches the part footprint pads (Y up, mm),
//! Z is relative to the mounting surface with positive values extending into
//! the assembly side. The renderer and KiCad mirror back-side placements the
//! same way they mirror pads, so one spec serves both faces.
//!
//! Counts, pitches, and lengths are exact design values; pin diameters and the
//! Mill-Max 315 seating datum are nominal visual/occupancy envelopes, not
//! manufacturing tolerances (see `part_mount.rs`).

use crate::case::{McuPinPreset, PcbSocketPreset};
use crate::primitives::{MAX_COORDINATE_MM, Vec2};
use serde::{Deserialize, Serialize};

/// Asset-ID prefix for parametric socket models. Distinct from the
/// `bundled-model:` vendor namespace: parametric IDs never resolve to a
/// static vendor file.
pub const PARAMETRIC_SOCKET_ASSET_PREFIX: &str = "parametric-socket:";
/// Export-relative KiCad model path prefix for generated socket geometry.
pub const PARAMETRIC_SOCKET_PATH_PREFIX: &str = "models/parametric/";
/// Generated socket models ship as ASCII STL (KiCad-readable, no static STEP).
pub const PARAMETRIC_SOCKET_PATH_SUFFIX: &str = ".stl";
/// KiCad project-relative prefix prepended to model paths in board files.
pub const KIPRJMOD_PREFIX: &str = "${KIPRJMOD}/";

/// Visual footprint (mm square) of one female receptacle contact inside its housing.
pub const FEMALE_CONTACT_MM: f64 = 0.9;
/// Diameter (mm) of one PCB-side socket solder tail.
pub const SOCKET_TAIL_DIAMETER_MM: f64 = 0.6;

/// Which side of the paired mounting assembly owns a hardware piece.
///
/// PCB-side pieces explode with the PCB; MCU-side pieces explode with the MCU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SocketHardwareOwner {
    Pcb,
    Mcu,
}

impl SocketHardwareOwner {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pcb => "pcb",
            Self::Mcu => "mcu",
        }
    }

    /// Explosion group for preview: PCB hardware rides with `pcb`, MCU
    /// hardware rides with its own part so Halves separate cleanly.
    pub fn explosion_id(self, part_id: &str) -> String {
        match self {
            Self::Pcb => "pcb".to_owned(),
            Self::Mcu => format!("mcu:{part_id}"),
        }
    }
}

/// Physical role of one mounting-hardware piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SocketHardwareKind {
    /// PCB-side plastic housing: one quad per split segment, or one square
    /// per position for `Individual` construction.
    PcbStrip,
    /// PCB-side female receptacle contact field (one box per contact).
    FemaleContact,
    /// PCB-side solder tails below the supporting board.
    SolderTail,
    /// MCU-side mating pin field (round/square/bare/spring by preset).
    McuPin,
    /// MCU-side retained square-header plastic carrier.
    McuCarrier,
}

impl SocketHardwareKind {
    pub fn owner(self) -> SocketHardwareOwner {
        match self {
            Self::PcbStrip | Self::FemaleContact | Self::SolderTail => SocketHardwareOwner::Pcb,
            Self::McuPin | Self::McuCarrier => SocketHardwareOwner::Mcu,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::PcbStrip => "pcb-strip",
            Self::FemaleContact => "female-contact",
            Self::SolderTail => "solder-tail",
            Self::McuPin => "mcu-pin",
            Self::McuCarrier => "mcu-carrier",
        }
    }
}

/// One fine-grained mounting-hardware piece in footprint-local geometry.
///
/// Strip/carrier pieces carry the oriented `polygon` housing outline
/// (typically a quad; preserves arbitrarily rotated continuous and split
/// housings) and no contacts; contact/pin/tail fields carry `contacts` and
/// no outline. `z_mm` is the piece base relative to the mounting surface
/// (`+` into the assembly).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SocketHardwarePiece {
    pub id: String,
    pub part_id: String,
    pub group_id: String,
    pub owner: SocketHardwareOwner,
    pub kind: SocketHardwareKind,
    /// Housing segment index for strip/carrier pieces; `None` for fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segment: Option<u32>,
    /// Footprint-local contact positions for field pieces; empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contacts: Vec<Vec2>,
    /// Oriented housing outline for strip/carrier pieces (CCW quad).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polygon: Option<Vec<Vec2>>,
    pub z_mm: f64,
    pub height_mm: f64,
    /// Populated positions (fields) or 1 (strip/carrier segments).
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_mm: Option<f64>,
    pub description: String,
}

/// True strip length (mm) of one housing outline: the longest edge. For an
/// axis-aligned outline this equals the bounding-box long side; for a rotated
/// strip it equals the along-row extent instead of an overstated box diagonal
/// or understated box side.
pub fn housing_outline_len(outline: &[Vec2]) -> f64 {
    if outline.len() < 2 {
        return 0.0;
    }
    outline
        .iter()
        .chain(outline.first())
        .collect::<Vec<_>>()
        .windows(2)
        .map(|edge| (edge[1].x - edge[0].x).hypot(edge[1].y - edge[0].y))
        .fold(0.0, f64::max)
}

impl SocketHardwarePiece {
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() || self.part_id.trim().is_empty() {
            return Err("Socket hardware piece needs an id and part id.".into());
        }
        if self.owner != self.kind.owner() {
            return Err(format!(
                "Socket hardware piece {} has mismatched owner and kind.",
                self.id
            ));
        }
        if !self.z_mm.is_finite() || !self.height_mm.is_finite() || self.height_mm < 0.0 {
            return Err(format!(
                "Socket hardware piece {} needs a finite Z span.",
                self.id
            ));
        }
        for contact in &self.contacts {
            if !contact.x.is_finite() || !contact.y.is_finite() {
                return Err(format!(
                    "Socket hardware piece {} has non-finite contacts.",
                    self.id
                ));
            }
        }
        if let Some(polygon) = &self.polygon
            && (polygon.len() < 3
                || polygon
                    .iter()
                    .any(|corner| !corner.x.is_finite() || !corner.y.is_finite()))
        {
            return Err(format!(
                "Socket hardware piece {} needs a finite polygon outline.",
                self.id
            ));
        }
        match self.kind {
            SocketHardwareKind::PcbStrip | SocketHardwareKind::McuCarrier => {
                if self.polygon.is_none() || !self.contacts.is_empty() {
                    return Err(format!(
                        "Socket hardware piece {} must carry a polygon and no contacts.",
                        self.id
                    ));
                }
            }
            SocketHardwareKind::FemaleContact
            | SocketHardwareKind::SolderTail
            | SocketHardwareKind::McuPin => {
                if self.contacts.is_empty() || self.polygon.is_some() {
                    return Err(format!(
                        "Socket hardware piece {} must carry contacts and no housing outline.",
                        self.id
                    ));
                }
            }
        }
        if let Some(pitch) = self.pitch_mm
            && (!pitch.is_finite() || pitch <= 0.0)
        {
            return Err(format!(
                "Socket hardware piece {} has an invalid pitch.",
                self.id
            ));
        }
        Ok(())
    }

    /// Housing outline for strip/carrier pieces: the oriented `polygon`.
    /// `None` for contact/pin/tail fields.
    pub fn housing_outline(&self) -> Option<Vec<Vec2>> {
        self.polygon.clone()
    }

    /// True strip length (mm) for strip/carrier pieces; `None` for fields.
    pub fn housing_length_mm(&self) -> Option<f64> {
        self.housing_outline().as_deref().map(housing_outline_len)
    }
}

/// One typed electronic mounting BOM row, separate from fabricated case bodies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MountingBomItem {
    pub part_id: String,
    pub reference: String,
    pub group_id: String,
    pub owner: SocketHardwareOwner,
    pub kind: SocketHardwareKind,
    /// Populated positions (fields) or segment count (strips/carriers).
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_mm: Option<f64>,
    /// Total strip/carrier length (mm) for strip rows; `None` for fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
    pub description: String,
}

impl MountingBomItem {
    pub fn validate(&self) -> Result<(), String> {
        if self.part_id.trim().is_empty() || self.description.trim().is_empty() {
            return Err("Mounting BOM items need a part id and description.".into());
        }
        if self.owner != self.kind.owner() {
            return Err("Mounting BOM item has mismatched owner and kind.".into());
        }
        if let Some(pitch) = self.pitch_mm
            && (!pitch.is_finite() || pitch <= 0.0)
        {
            return Err("Mounting BOM item has an invalid pitch.".into());
        }
        if let Some(length) = self.length_mm
            && (!length.is_finite() || length < 0.0)
        {
            return Err("Mounting BOM item has an invalid length.".into());
        }
        Ok(())
    }
}

/// Nominal visual solid for one mating pin: `round` selects a cylinder
/// (diameter) versus a square box (side). `None` solders directly (no pins).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct McuPinVisual {
    pub round: bool,
    pub width_mm: f64,
}

/// Nominal mating-pin envelope by preset (visual only, not toleranced).
pub fn mcu_pin_visual(style: McuPinPreset) -> Option<McuPinVisual> {
    match style {
        McuPinPreset::MachinedRoundPin => Some(McuPinVisual {
            round: true,
            width_mm: 0.64,
        }),
        McuPinPreset::BarePin => Some(McuPinVisual {
            round: true,
            width_mm: 0.5,
        }),
        McuPinPreset::SquareHeaderPin => Some(McuPinVisual {
            round: false,
            width_mm: 0.64,
        }),
        McuPinPreset::SpringPin => Some(McuPinVisual {
            round: true,
            width_mm: 0.7,
        }),
        McuPinPreset::DirectSolder => None,
    }
}

pub fn pin_style_token(style: McuPinPreset) -> Option<&'static str> {
    match style {
        McuPinPreset::MachinedRoundPin => Some("round"),
        McuPinPreset::BarePin => Some("bare"),
        McuPinPreset::SquareHeaderPin => Some("square"),
        McuPinPreset::SpringPin => Some("spring"),
        McuPinPreset::DirectSolder => None,
    }
}

pub fn pin_style_from_token(token: &str) -> Option<McuPinPreset> {
    match token {
        "round" => Some(McuPinPreset::MachinedRoundPin),
        "bare" => Some(McuPinPreset::BarePin),
        "square" => Some(McuPinPreset::SquareHeaderPin),
        "spring" => Some(McuPinPreset::SpringPin),
        _ => None,
    }
}

/// Human phrase for the PCB-side socket preset (BOM + handoff prose).
pub fn describe_pcb_preset(preset: PcbSocketPreset) -> String {
    match preset {
        PcbSocketPreset::MillMax315 => {
            "Mill-Max 315 series socket (2.54 mm pitch, 1.80 mm insulator)".to_owned()
        }
        PcbSocketPreset::LowProfile45 => "4.5 mm low-profile machined socket".to_owned(),
        PcbSocketPreset::FemaleHeader254 => "Standard 2.54 mm female pin header".to_owned(),
        PcbSocketPreset::Custom {
            housing_height_mm,
            seating_datum_mm,
        } => {
            format!("Custom socket (housing {housing_height_mm} mm, seating {seating_datum_mm} mm)")
        }
    }
}

/// Human phrase for the MCU-side mating pin preset (BOM + handoff prose).
pub fn describe_mcu_pin(pin: McuPinPreset) -> String {
    match pin {
        McuPinPreset::MachinedRoundPin => {
            "Machined round mating pins (Mill-Max 3302/3320 class, 0.64 mm)".to_owned()
        }
        McuPinPreset::BarePin => "Bare mating pins (diode-leg class)".to_owned(),
        McuPinPreset::SquareHeaderPin => "Square male pin header with retained carrier".to_owned(),
        McuPinPreset::SpringPin => "Spring mating pins".to_owned(),
        McuPinPreset::DirectSolder => "Direct solder (no mating pins)".to_owned(),
    }
}

/// Asset ID for one parametric socket model: `parametric-socket:<spec>`.
pub fn parametric_socket_asset_id(spec: &str) -> String {
    format!("{PARAMETRIC_SOCKET_ASSET_PREFIX}{spec}")
}

/// Export-relative KiCad model path: `models/parametric/<spec>.stl`.
pub fn parametric_socket_path(spec: &str) -> String {
    format!("{PARAMETRIC_SOCKET_PATH_PREFIX}{spec}{PARAMETRIC_SOCKET_PATH_SUFFIX}")
}

pub fn is_parametric_socket_asset_id(id: &str) -> bool {
    id.starts_with(PARAMETRIC_SOCKET_ASSET_PREFIX)
}

/// True for bare and `${KIPRJMOD}/`-prefixed parametric model paths.
pub fn is_parametric_socket_path(path: &str) -> bool {
    parametric_socket_spec_from_path(path).is_some()
}

pub fn parametric_socket_spec_from_asset_id(id: &str) -> Option<&str> {
    id.strip_prefix(PARAMETRIC_SOCKET_ASSET_PREFIX)
        .filter(|spec| !spec.is_empty())
}

/// Spec text from a KiCad model path, with or without `${KIPRJMOD}/`.
pub fn parametric_socket_spec_from_path(path: &str) -> Option<&str> {
    let bare = path.strip_prefix(KIPRJMOD_PREFIX).unwrap_or(path);
    bare.strip_prefix(PARAMETRIC_SOCKET_PATH_PREFIX)
        .and_then(|rest| rest.strip_suffix(PARAMETRIC_SOCKET_PATH_SUFFIX))
        .filter(|spec| !spec.is_empty())
}

/// Decoded geometry of one parametric socket model (footprint-local, Z
/// relative to the mounting surface). PCB models merge housing quads, female
/// contacts, and tails; MCU models merge the pin field and carrier quads.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedSocketSpec {
    pub owner: SocketHardwareOwner,
    pub pin_style: Option<McuPinPreset>,
    /// Every housing/carrier outline as an oriented CCW quad, in spec order.
    pub quads: Vec<Vec<Vec2>>,
    /// Quad Z base/height paired 1:1 with `quads`.
    pub quad_spans: Vec<(f64, f64)>,
    pub contacts: Vec<Vec2>,
    /// Female contact visual size (PCB) — zero when no contacts render.
    /// Contacts span the union of the housing quad spans.
    pub contact_size_mm: f64,
    /// Pin span (MCU `z0..z1`) or tail span (PCB `z0,height`).
    pub pin_span: Option<(f64, f64)>,
}

impl DecodedSocketSpec {
    /// Canonical spec string using `q` (oriented quad) housing fields.
    ///
    /// Contacts and quads sort deterministically so identical geometry shares
    /// one asset ID regardless of group order. Returns `None` (fail closed,
    /// never a corrupt spec) when contacts are empty, any coordinate is
    /// non-finite or out of range, a quad is not 4 points, spans mismatch,
    /// or an MCU model lacks its pin style/span.
    pub fn encode_spec(&self) -> Option<String> {
        if self.contacts.is_empty() || self.quads.len() != self.quad_spans.len() {
            return None;
        }
        for quad in &self.quads {
            if quad.len() != 4
                || quad
                    .iter()
                    .any(|corner| !in_spec_range(corner.x) || !in_spec_range(corner.y))
            {
                return None;
            }
        }
        for span in &self.quad_spans {
            if !span.0.is_finite() || !span.1.is_finite() {
                return None;
            }
        }
        if self
            .contacts
            .iter()
            .any(|at| !in_spec_range(at.x) || !in_spec_range(at.y))
        {
            return None;
        }
        let mut order: Vec<usize> = (0..self.quads.len()).collect();
        order.sort_by(|&left, &right| {
            let span_key = |index: usize| {
                let span = self.quad_spans[index];
                (
                    span.0.to_bits(),
                    span.1.to_bits(),
                    self.quads[index]
                        .iter()
                        .map(|corner| (corner.x.to_bits(), corner.y.to_bits()))
                        .collect::<Vec<_>>(),
                )
            };
            span_key(left).cmp(&span_key(right))
        });
        let mut contacts = self.contacts.clone();
        contacts.sort_by(|left, right| {
            left.x
                .total_cmp(&right.x)
                .then_with(|| left.y.total_cmp(&right.y))
        });
        let mut fields = vec!["v1".to_owned()];
        match self.owner {
            SocketHardwareOwner::Pcb => {
                fields.push("opcb".to_owned());
                let tails = self.pin_span.unwrap_or((0.0, 0.0));
                if !tails.0.is_finite() || !tails.1.is_finite() || tails.1 < 0.0 {
                    return None;
                }
                fields.push(format!(
                    "t{},{}",
                    format_float(tails.0),
                    format_float(tails.1)
                ));
            }
            SocketHardwareOwner::Mcu => {
                fields.push("omcu".to_owned());
                let token = pin_style_token(self.pin_style?)?;
                fields.push(format!("s{token}"));
                let span = self.pin_span?;
                if !span.0.is_finite() || !span.1.is_finite() {
                    return None;
                }
                fields.push(format!(
                    "p{},{}",
                    format_float(span.0),
                    format_float(span.1)
                ));
            }
        }
        for index in order {
            let quad = &self.quads[index];
            let span = self.quad_spans[index];
            let corners: Vec<f64> = quad.iter().flat_map(|at| [at.x, at.y]).collect();
            fields.push(format!(
                "q{},{}",
                format_float_list(&corners),
                format_float_list(&[span.0, span.1])
            ));
        }
        let flat: Vec<f64> = contacts.iter().flat_map(|at| [at.x, at.y]).collect();
        fields.push(format!("c{}", format_float_list(&flat)));
        let spec = fields.join("_");
        if spec.len() > 4096 { None } else { Some(spec) }
    }
}

/// One `_`-separated field of a spec body.
fn split_fields(spec: &str) -> Option<Vec<&str>> {
    if spec.is_empty()
        || spec.len() > 4096
        || !spec.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b',' | b'.' | b'-' | b'=')
        })
    {
        return None;
    }
    let fields: Vec<&str> = spec.split('_').collect();
    if fields.len() < 3 || fields[0] != "v1" {
        return None;
    }
    Some(fields)
}

fn in_spec_range(value: f64) -> bool {
    value.is_finite() && value.abs() <= MAX_COORDINATE_MM
}

fn parse_float(text: &str) -> Option<f64> {
    let value: f64 = text.parse().ok()?;
    in_spec_range(value).then_some(value)
}

fn parse_float_list(text: &str) -> Option<Vec<f64>> {
    text.split(',')
        .map(parse_float)
        .collect::<Option<Vec<f64>>>()
        .filter(|values| !values.is_empty())
}

fn format_float(value: f64) -> String {
    // Shortest round-trip; coordinates never reach exponent magnitudes.
    format!("{value}")
}

fn format_float_list(values: &[f64]) -> String {
    values
        .iter()
        .map(|value| format_float(*value))
        .collect::<Vec<_>>()
        .join(",")
}

/// Decode one spec body (without asset/path affixes).
pub fn decode_socket_spec(spec: &str) -> Result<DecodedSocketSpec, String> {
    let fields =
        split_fields(spec).ok_or_else(|| "Parametric socket spec is malformed.".to_owned())?;
    let owner = match fields[1] {
        "opcb" => SocketHardwareOwner::Pcb,
        "omcu" => SocketHardwareOwner::Mcu,
        _ => return Err("Parametric socket spec needs a pcb or mcu owner.".into()),
    };
    let mut pin_style = None;
    let mut quads: Vec<Vec<Vec2>> = Vec::new();
    let mut quad_spans = Vec::new();
    let mut contacts = Vec::new();
    let mut tails: Option<(f64, f64)> = None;
    let mut pin_span: Option<(f64, f64)> = None;
    let mut seen_contacts = false;
    for field in fields.iter().skip(2) {
        let (tag, body) = field.split_at(1.min(field.len()));
        match tag {
            "s" => {
                if owner != SocketHardwareOwner::Mcu || pin_style.is_some() {
                    return Err("Parametric socket spec misplaces its pin style.".into());
                }
                pin_style = Some(pin_style_from_token(body).ok_or_else(|| {
                    "Parametric socket spec has an unknown pin style.".to_owned()
                })?);
            }
            "t" => {
                if owner != SocketHardwareOwner::Pcb || tails.is_some() {
                    return Err("Parametric socket spec misplaces its tail span.".into());
                }
                let values = parse_float_list(body).ok_or_else(|| {
                    "Parametric socket spec has a malformed tail span.".to_owned()
                })?;
                if values.len() != 2 {
                    return Err("Parametric socket spec has a malformed tail span.".into());
                }
                tails = Some((values[0], values[1]));
            }
            "p" => {
                if owner != SocketHardwareOwner::Mcu || pin_span.is_some() {
                    return Err("Parametric socket spec misplaces its pin span.".into());
                }
                let values = parse_float_list(body)
                    .ok_or_else(|| "Parametric socket spec has a malformed pin span.".to_owned())?;
                if values.len() != 2 {
                    return Err("Parametric socket spec has a malformed pin span.".into());
                }
                pin_span = Some((values[0], values[1]));
            }
            "r" => {
                let values = parse_float_list(body)
                    .ok_or_else(|| "Parametric socket spec has a malformed rect.".to_owned())?;
                if values.len() != 6 {
                    return Err("Parametric socket spec has a malformed rect.".into());
                }
                if values[2] < values[0] || values[3] < values[1] {
                    return Err("Parametric socket spec rect must run min to max.".into());
                }
                quads.push(vec![
                    Vec2 {
                        x: values[0],
                        y: values[1],
                    },
                    Vec2 {
                        x: values[2],
                        y: values[1],
                    },
                    Vec2 {
                        x: values[2],
                        y: values[3],
                    },
                    Vec2 {
                        x: values[0],
                        y: values[3],
                    },
                ]);
                quad_spans.push((values[4], values[5]));
            }
            "q" => {
                let values = parse_float_list(body)
                    .ok_or_else(|| "Parametric socket spec has a malformed quad.".to_owned())?;
                if values.len() != 10 {
                    return Err("Parametric socket spec has a malformed quad.".into());
                }
                let (corners, _) = values.as_chunks::<2>();
                quads.push(
                    corners[..4]
                        .iter()
                        .map(|pair| Vec2 {
                            x: pair[0],
                            y: pair[1],
                        })
                        .collect(),
                );
                quad_spans.push((values[8], values[9]));
            }
            "c" => {
                if seen_contacts {
                    return Err("Parametric socket spec repeats its contacts.".into());
                }
                seen_contacts = true;
                let values = parse_float_list(body)
                    .ok_or_else(|| "Parametric socket spec has malformed contacts.".to_owned())?;
                if values.is_empty() || !values.len().is_multiple_of(2) {
                    return Err("Parametric socket spec has malformed contacts.".into());
                }
                let (pairs, _) = values.as_chunks::<2>();
                contacts = pairs
                    .iter()
                    .map(|pair| Vec2 {
                        x: pair[0],
                        y: pair[1],
                    })
                    .collect();
            }
            _ => return Err("Parametric socket spec has an unknown field.".into()),
        }
    }
    if !seen_contacts {
        return Err("Parametric socket spec needs contacts.".into());
    }
    match owner {
        SocketHardwareOwner::Pcb => {
            let tails =
                tails.ok_or_else(|| "Parametric PCB socket spec needs a tail span.".to_owned())?;
            if tails.1 < 0.0 {
                return Err("Parametric socket spec needs a nonnegative tail height.".into());
            }
            Ok(DecodedSocketSpec {
                owner,
                pin_style: None,
                quads,
                quad_spans,
                contacts,
                contact_size_mm: FEMALE_CONTACT_MM,
                pin_span: (tails.1 > 0.0).then_some(tails),
            })
        }
        SocketHardwareOwner::Mcu => {
            let style = pin_style
                .ok_or_else(|| "Parametric MCU socket spec needs a pin style.".to_owned())?;
            let span = pin_span
                .ok_or_else(|| "Parametric MCU socket spec needs a pin span.".to_owned())?;
            Ok(DecodedSocketSpec {
                owner,
                pin_style: Some(style),
                quads,
                quad_spans,
                contacts,
                contact_size_mm: 0.0,
                pin_span: Some(span),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn socket_quad() -> (Vec<Vec2>, f64, f64) {
        let min = Vec2 { x: -8.89, y: -14.0 };
        let max = Vec2 { x: -6.35, y: 14.0 };
        (
            vec![
                min,
                Vec2 { x: max.x, y: min.y },
                max,
                Vec2 { x: min.x, y: max.y },
            ],
            0.0,
            1.8,
        )
    }

    #[test]
    fn spec_round_trips_pcb_and_mcu_models() {
        let contacts = vec![Vec2 { x: -7.62, y: 12.7 }, Vec2 { x: -7.62, y: 10.16 }];
        let (quad, z0, height) = socket_quad();
        let pcb = DecodedSocketSpec {
            owner: SocketHardwareOwner::Pcb,
            pin_style: None,
            quads: vec![quad.clone()],
            quad_spans: vec![(z0, height)],
            contacts: contacts.clone(),
            contact_size_mm: FEMALE_CONTACT_MM,
            pin_span: Some((-2.6, 1.0)),
        }
        .encode_spec()
        .expect("pcb quad spec");
        assert!(is_parametric_socket_path(&parametric_socket_path(&pcb)));
        assert!(is_parametric_socket_asset_id(&parametric_socket_asset_id(
            &pcb
        )));
        assert_eq!(
            parametric_socket_spec_from_path(&parametric_socket_path(&pcb)),
            Some(pcb.as_str())
        );
        assert_eq!(
            parametric_socket_spec_from_path(&format!(
                "${{KIPRJMOD}}/{}",
                parametric_socket_path(&pcb)
            )),
            Some(pcb.as_str())
        );
        let decoded = decode_socket_spec(&pcb).unwrap();
        assert_eq!(decoded.owner, SocketHardwareOwner::Pcb);
        assert_eq!(decoded.quads, vec![quad.clone()]);
        assert_eq!(decoded.quad_spans, vec![(z0, height)]);
        // Contacts encode in canonical sorted order.
        assert_eq!(
            decoded.contacts,
            vec![Vec2 { x: -7.62, y: 10.16 }, Vec2 { x: -7.62, y: 12.7 }]
        );
        assert_eq!(decoded.pin_span, Some((-2.6, 1.0)));
        // A legacy `r` body still decodes to the same oriented quad.
        let legacy =
            decode_socket_spec("v1_opcb_t-2.6,1_r-8.89,-14,-6.35,14,0,1.8_c-7.62,12.7,-7.62,10.16")
                .unwrap();
        assert_eq!(legacy.quads, vec![quad.clone()]);
        assert_eq!(legacy.quad_spans, vec![(z0, height)]);

        let mcu = DecodedSocketSpec {
            owner: SocketHardwareOwner::Mcu,
            pin_style: Some(McuPinPreset::MachinedRoundPin),
            quads: vec![quad.clone()],
            quad_spans: vec![(z0, height)],
            contacts,
            contact_size_mm: 0.0,
            pin_span: Some((0.0, 5.0)),
        }
        .encode_spec()
        .expect("mcu quad spec");
        let decoded = decode_socket_spec(&mcu).unwrap();
        assert_eq!(decoded.owner, SocketHardwareOwner::Mcu);
        assert_eq!(decoded.pin_style, Some(McuPinPreset::MachinedRoundPin));
        assert_eq!(decoded.pin_span, Some((0.0, 5.0)));
        assert_eq!(decoded.quads, vec![quad]);
        assert_eq!(decoded.quad_spans, vec![(z0, height)]);
    }

    #[test]
    fn spec_codec_rejects_malformed_bodies() {
        assert!(decode_socket_spec("").is_err());
        assert!(decode_socket_spec("v1_opcb").is_err());
        assert!(decode_socket_spec("v1_omcu_sround_p0,5_c0").is_err());
        assert!(decode_socket_spec("v1_opcb_t0,1_c0,0_c1,1").is_err());
        assert!(decode_socket_spec("v1_opcb_t0,1_r0,0,1,1,0,1_cNaN,0").is_err());
        assert!(decode_socket_spec("v1_omcu_sround_p0,5_r1,1,0,0,0,1_c0,0").is_err());
        assert!(decode_socket_spec("v1_opcb_t0,1_c0,0;rm -rf").is_err());
        assert!(!is_parametric_socket_path("models/mcu.step"));
        assert!(!is_parametric_socket_path(
            "models/parametric/sock.step.bak"
        ));
        assert_eq!(parametric_socket_spec_from_path("models/other/x.stl"), None);
    }

    #[test]
    fn owners_kinds_and_visuals_stay_consistent() {
        assert_eq!(
            SocketHardwareKind::PcbStrip.owner(),
            SocketHardwareOwner::Pcb
        );
        assert_eq!(SocketHardwareKind::McuPin.owner(), SocketHardwareOwner::Mcu);
        assert_eq!(
            SocketHardwareOwner::Pcb.explosion_id("U1"),
            "pcb".to_owned()
        );
        assert_eq!(
            SocketHardwareOwner::Mcu.explosion_id("left/U1"),
            "mcu:left/U1".to_owned()
        );
        assert_eq!(
            mcu_pin_visual(McuPinPreset::MachinedRoundPin),
            Some(McuPinVisual {
                round: true,
                width_mm: 0.64
            })
        );
        assert_eq!(mcu_pin_visual(McuPinPreset::DirectSolder), None);
        for style in [
            McuPinPreset::MachinedRoundPin,
            McuPinPreset::BarePin,
            McuPinPreset::SquareHeaderPin,
            McuPinPreset::SpringPin,
        ] {
            let token = pin_style_token(style).unwrap();
            assert_eq!(pin_style_from_token(token), Some(style));
        }
        assert!(describe_pcb_preset(PcbSocketPreset::MillMax315).contains("Mill-Max 315"));
        assert!(describe_mcu_pin(McuPinPreset::SquareHeaderPin).contains("carrier"));
    }

    #[test]
    fn pieces_and_bom_items_validate_their_shapes() {
        let piece = SocketHardwarePiece {
            id: "U1:left:pcb-strip:0".into(),
            part_id: "U1".into(),
            group_id: "left".into(),
            owner: SocketHardwareOwner::Pcb,
            kind: SocketHardwareKind::PcbStrip,
            segment: Some(0),
            contacts: vec![],
            polygon: Some(vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 1.0, y: 0.0 },
                Vec2 { x: 1.0, y: 2.0 },
                Vec2 { x: 0.0, y: 2.0 },
            ]),
            z_mm: 0.0,
            height_mm: 1.8,
            count: 1,
            pitch_mm: Some(2.54),
            description: "strip".into(),
        };
        piece.validate().unwrap();
        assert_eq!(piece.housing_length_mm(), Some(2.0));
        let mut bad = piece.clone();
        bad.owner = SocketHardwareOwner::Mcu;
        assert!(bad.validate().is_err());
        bad = piece.clone();
        bad.polygon = None;
        assert!(bad.validate().is_err());
        // Contacts on a strip, or an outline on a field, both fail.
        bad = piece.clone();
        bad.contacts.push(Vec2 { x: 0.0, y: 0.0 });
        assert!(bad.validate().is_err());
        let mut field = piece.clone();
        field.kind = SocketHardwareKind::FemaleContact;
        field.contacts = vec![Vec2 { x: 0.0, y: 0.0 }];
        assert!(field.validate().is_err());
        field.polygon = None;
        field.validate().unwrap();

        let item = MountingBomItem {
            part_id: "U1".into(),
            reference: "U1".into(),
            group_id: "left".into(),
            owner: SocketHardwareOwner::Pcb,
            kind: SocketHardwareKind::PcbStrip,
            count: 1,
            pitch_mm: Some(2.54),
            length_mm: Some(30.48),
            description: "Mill-Max 315 series socket strip".into(),
        };
        item.validate().unwrap();
        let mut bad = item.clone();
        bad.length_mm = Some(-1.0);
        assert!(bad.validate().is_err());
    }

    /// Oriented 30-degree strip quad over a non-zero origin: along extent
    /// 12.7 mm, across extent 2.54 mm.
    fn oblique_quad() -> Vec<Vec2> {
        let (sin, cos) = 30.0_f64.to_radians().sin_cos();
        let dir = Vec2 { x: cos, y: sin };
        let normal = Vec2 { x: -sin, y: cos };
        let at = |along: f64, across: f64| Vec2 {
            x: 3.0 + dir.x * along + normal.x * across,
            y: -5.0 + dir.y * along + normal.y * across,
        };
        vec![
            at(-6.35, -1.27),
            at(6.35, -1.27),
            at(6.35, 1.27),
            at(-6.35, 1.27),
        ]
    }

    #[test]
    fn quad_specs_round_trip_oblique_housings_verbatim() {
        let quad = oblique_quad();
        // An axis box around the oblique quad understates the 12.7 mm strip
        // (max box side ~12.27 mm), so only the oriented outline is exact.
        let min_x = quad.iter().map(|at| at.x).fold(f64::INFINITY, f64::min);
        let max_x = quad.iter().map(|at| at.x).fold(f64::NEG_INFINITY, f64::max);
        let min_y = quad.iter().map(|at| at.y).fold(f64::INFINITY, f64::min);
        let max_y = quad.iter().map(|at| at.y).fold(f64::NEG_INFINITY, f64::max);
        assert!((max_x - min_x).max(max_y - min_y) < 12.7);
        assert!((housing_outline_len(&quad) - 12.7).abs() < 1e-9);

        let contacts = vec![Vec2 { x: 3.0, y: -5.0 }, Vec2 { x: 5.2, y: -3.73 }];
        let pcb = DecodedSocketSpec {
            owner: SocketHardwareOwner::Pcb,
            pin_style: None,
            quads: vec![quad.clone()],
            quad_spans: vec![(0.0, 1.8)],
            contacts: contacts.clone(),
            contact_size_mm: FEMALE_CONTACT_MM,
            pin_span: Some((-2.6, 1.0)),
        };
        let spec = pcb.encode_spec().expect("pcb quad spec");
        assert!(spec.contains("_q"), "{spec}");
        assert!(is_parametric_socket_path(&parametric_socket_path(&spec)));
        let decoded = decode_socket_spec(&spec).unwrap();
        assert_eq!(decoded.owner, SocketHardwareOwner::Pcb);
        assert_eq!(decoded.quads, vec![quad.clone()]);
        assert_eq!(decoded.quad_spans, vec![(0.0, 1.8)]);
        assert_eq!(decoded.contacts, contacts);
        assert_eq!(decoded.pin_span, Some((-2.6, 1.0)));
        // Canonical re-encoding is byte-stable.
        assert_eq!(decoded.encode_spec().as_deref(), Some(spec.as_str()));

        let mcu = DecodedSocketSpec {
            owner: SocketHardwareOwner::Mcu,
            pin_style: Some(McuPinPreset::SquareHeaderPin),
            quads: vec![quad.clone()],
            quad_spans: vec![(1.96, 2.54)],
            contacts,
            contact_size_mm: 0.0,
            pin_span: Some((0.0, 6.0)),
        };
        let spec = mcu.encode_spec().expect("mcu quad spec");
        let decoded = decode_socket_spec(&spec).unwrap();
        assert_eq!(decoded.quads, vec![quad]);
        assert_eq!(decoded.quad_spans, vec![(1.96, 2.54)]);
        assert_eq!(decoded.pin_style, Some(McuPinPreset::SquareHeaderPin));
    }

    #[test]
    fn quad_encoding_canonicalizes_order_and_fails_closed() {
        let quad = oblique_quad();
        let mut reversed = quad.clone();
        reversed.reverse();
        let base = DecodedSocketSpec {
            owner: SocketHardwareOwner::Pcb,
            pin_style: None,
            quads: vec![quad, reversed],
            quad_spans: vec![(0.0, 1.8), (0.0, 1.8)],
            contacts: vec![Vec2 { x: 5.2, y: -3.73 }, Vec2 { x: 3.0, y: -5.0 }],
            contact_size_mm: FEMALE_CONTACT_MM,
            pin_span: None,
        };
        let mut swapped = base.clone();
        swapped.quads.reverse();
        swapped.contacts.reverse();
        assert_eq!(base.encode_spec(), swapped.encode_spec());

        let mut bad = base.clone();
        bad.contacts.clear();
        assert_eq!(bad.encode_spec(), None);
        let mut bad = base.clone();
        bad.quads.push(vec![Vec2 { x: 0.0, y: 0.0 }]);
        assert_eq!(bad.encode_spec(), None);
        let mut bad = base.clone();
        bad.quads[0][0].x = f64::NAN;
        assert_eq!(bad.encode_spec(), None);
        let mut bad = base.clone();
        bad.owner = SocketHardwareOwner::Mcu;
        assert_eq!(bad.encode_spec(), None);
        let mut bad = base.clone();
        bad.owner = SocketHardwareOwner::Mcu;
        bad.pin_style = Some(McuPinPreset::DirectSolder);
        bad.pin_span = Some((0.0, 1.0));
        assert_eq!(bad.encode_spec(), None);

        assert!(decode_socket_spec("v1_opcb_t0,1_q0,0,1,1_c0,0").is_err());
        assert!(decode_socket_spec("v1_opcb_t0,1_q0,0,1,0,1,1,0,1,0,1,2_c0,0").is_err());
    }
}
