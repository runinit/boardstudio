//! Socket field conversion for Case overrides and Parts library defaults.
use boardstudio_core_mechanical_base::mechanical::part_mount;
use boardstudio_model::model::{McuPinPreset, PcbSocketPreset, SocketKind};

/// Socket selector value: inherit the library default, legacy presets,
/// custom heights, and paired PCB/pin assemblies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketKindChoice {
    Inherit,
    Direct,
    MillMaxLow,
    PinHeader,
    Custom,
    AssemblyMillMax315,
    AssemblyLowProfile45,
    AssemblyFemaleHeader,
    AssemblyCustom,
}

/// Conditional field drafts carried alongside the selector so switching
/// choices never jumps the resolved height or drops the pin preset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SocketDraft {
    pub height_mm: f64,
    pub pin: McuPinPreset,
    pub housing_mm: f64,
    pub datum_mm: f64,
}

impl SocketDraft {
    fn seed(socket: SocketKind) -> Self {
        let standoff = socket.standoff_height_mm();
        let (pin, housing_mm, datum_mm) = match socket {
            SocketKind::Assembly { pcb, mcu_pin } => (
                mcu_pin,
                part_mount::housing_height_mm(socket),
                pcb.seating_datum_mm(),
            ),
            _ => (
                McuPinPreset::MachinedRoundPin,
                part_mount::HOUSING_MILLMAX315_MM,
                standoff,
            ),
        };
        Self {
            height_mm: standoff,
            pin,
            housing_mm,
            datum_mm,
        }
    }
}

/// Splits an accepted socket into its selector choice and field draft. `None`
/// inherits the library default; explicit `Direct` overrides a socketed
/// library part down to 0 mm without hardware.
pub fn socket_choice(socket: Option<SocketKind>) -> (SocketKindChoice, SocketDraft) {
    let Some(kind) = socket else {
        return (
            SocketKindChoice::Inherit,
            SocketDraft::seed(SocketKind::Direct),
        );
    };
    let choice = match kind {
        SocketKind::Direct => SocketKindChoice::Direct,
        SocketKind::MillMaxLow => SocketKindChoice::MillMaxLow,
        SocketKind::PinHeader => SocketKindChoice::PinHeader,
        SocketKind::Custom { .. } => SocketKindChoice::Custom,
        SocketKind::Assembly { pcb, .. } => match pcb {
            PcbSocketPreset::MillMax315 => SocketKindChoice::AssemblyMillMax315,
            PcbSocketPreset::LowProfile45 => SocketKindChoice::AssemblyLowProfile45,
            PcbSocketPreset::FemaleHeader254 => SocketKindChoice::AssemblyFemaleHeader,
            PcbSocketPreset::Custom { .. } => SocketKindChoice::AssemblyCustom,
        },
    };
    (choice, SocketDraft::seed(kind))
}

/// Translates a socket selector commit back to the stored value. `Inherit`
/// clears the part override; every other choice stores explicitly (including
/// `Direct`, which overrides a socketed library default).
pub fn socket_patch(choice: SocketKindChoice, draft: SocketDraft) -> Option<SocketKind> {
    match choice {
        SocketKindChoice::Inherit => None,
        SocketKindChoice::Direct => Some(SocketKind::Direct),
        SocketKindChoice::MillMaxLow => Some(SocketKind::MillMaxLow),
        SocketKindChoice::PinHeader => Some(SocketKind::PinHeader),
        SocketKindChoice::Custom => Some(SocketKind::Custom {
            height_mm: draft.height_mm,
        }),
        SocketKindChoice::AssemblyMillMax315 => Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::MillMax315,
            mcu_pin: draft.pin,
        }),
        SocketKindChoice::AssemblyLowProfile45 => Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::LowProfile45,
            mcu_pin: draft.pin,
        }),
        SocketKindChoice::AssemblyFemaleHeader => Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::FemaleHeader254,
            mcu_pin: draft.pin,
        }),
        SocketKindChoice::AssemblyCustom => Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::Custom {
                housing_height_mm: draft.housing_mm,
                seating_datum_mm: draft.datum_mm,
            },
            mcu_pin: draft.pin,
        }),
    }
}

/// Whether the choice carries a paired assembly (shows the mating-pin selector).
pub fn socket_choice_is_assembly(choice: SocketKindChoice) -> bool {
    matches!(
        choice,
        SocketKindChoice::AssemblyMillMax315
            | SocketKindChoice::AssemblyLowProfile45
            | SocketKindChoice::AssemblyFemaleHeader
            | SocketKindChoice::AssemblyCustom
    )
}

impl SocketKindChoice {
    /// A library definition has no parent to inherit from.
    pub fn from_socket(socket: Option<SocketKind>) -> (Self, SocketDraft) {
        socket_choice(Some(socket.unwrap_or(SocketKind::Direct)))
    }

    /// Keep untouched saved values (including explicit Direct) byte-stable.
    /// Switching a library default to Direct clears it.
    pub fn to_socket(self, draft: SocketDraft, original: Option<SocketKind>) -> Option<SocketKind> {
        if Self::from_socket(original) == (self, draft) {
            original
        } else {
            socket_patch(self, draft).filter(|kind| *kind != SocketKind::Direct)
        }
    }
}

pub fn pin_options() -> Vec<(McuPinPreset, String)> {
    vec![
        (
            McuPinPreset::MachinedRoundPin,
            "Machined round pins".to_owned(),
        ),
        (McuPinPreset::BarePin, "Bare pins".to_owned()),
        (
            McuPinPreset::SquareHeaderPin,
            "Square header + carrier".to_owned(),
        ),
        (McuPinPreset::SpringPin, "Spring pins".to_owned()),
        (McuPinPreset::DirectSolder, "Direct solder".to_owned()),
    ]
}

#[test]
fn socket_choice_and_patch_round_trip_presets_assemblies_and_custom() {
    use SocketKindChoice::*;
    use boardstudio_model::model::{McuPinPreset, PcbSocketPreset, SocketKind};
    let assembly = |pcb| {
        Some(SocketKind::Assembly {
            pcb,
            mcu_pin: McuPinPreset::SquareHeaderPin,
        })
    };
    for (socket, expected) in [
        (None, Inherit),
        (Some(SocketKind::Direct), Direct),
        (Some(SocketKind::MillMaxLow), MillMaxLow),
        (Some(SocketKind::PinHeader), PinHeader),
        (Some(SocketKind::Custom { height_mm: 3.5 }), Custom),
        (assembly(PcbSocketPreset::MillMax315), AssemblyMillMax315),
        (
            assembly(PcbSocketPreset::LowProfile45),
            AssemblyLowProfile45,
        ),
        (
            assembly(PcbSocketPreset::FemaleHeader254),
            AssemblyFemaleHeader,
        ),
        (
            assembly(PcbSocketPreset::Custom {
                housing_height_mm: 2.0,
                seating_datum_mm: 3.0,
            }),
            AssemblyCustom,
        ),
    ] {
        assert_eq!(socket_choice(socket).0, expected);
    }
    // `Inherit` clears the part override; explicit `Direct` overrides a
    // socketed library default down to 0 mm without hardware.
    let (_, draft) = socket_choice(None);
    assert_eq!(socket_patch(Inherit, draft), None);
    assert_eq!(socket_patch(Direct, draft), Some(SocketKind::Direct));
    // Drafts seed from the accepted socket so switching choices never jumps
    // the resolved height or drops the pin preset.
    let (_, custom) = socket_choice(Some(SocketKind::Custom { height_mm: 3.5 }));
    assert_eq!(custom.height_mm, 3.5);
    assert_eq!(
        socket_patch(Custom, custom),
        Some(SocketKind::Custom { height_mm: 3.5 })
    );
    let (_, seeded) = socket_choice(assembly(PcbSocketPreset::Custom {
        housing_height_mm: 2.0,
        seating_datum_mm: 3.0,
    }));
    assert_eq!(seeded.pin, McuPinPreset::SquareHeaderPin);
    assert_eq!((seeded.housing_mm, seeded.datum_mm), (2.0, 3.0));
    assert_eq!(
        socket_patch(AssemblyCustom, seeded),
        assembly(PcbSocketPreset::Custom {
            housing_height_mm: 2.0,
            seating_datum_mm: 3.0,
        })
    );
    for socket in [
        None,
        Some(SocketKind::Direct),
        Some(SocketKind::MillMaxLow),
        Some(SocketKind::PinHeader),
        Some(SocketKind::Custom { height_mm: 3.5 }),
        assembly(PcbSocketPreset::MillMax315),
        assembly(PcbSocketPreset::LowProfile45),
        assembly(PcbSocketPreset::FemaleHeader254),
        assembly(PcbSocketPreset::Custom {
            housing_height_mm: 2.0,
            seating_datum_mm: 3.0,
        }),
    ] {
        let (choice, draft) = socket_choice(socket);
        assert_eq!(socket_patch(choice, draft), socket);
    }
    assert!(socket_choice_is_assembly(AssemblyMillMax315));
    assert!(!socket_choice_is_assembly(Custom));
}

#[test]
fn unchanged_socket_draft_preserves_the_paired_hardware() {
    use boardstudio_model::model::{McuPinPreset, PcbSocketPreset, SocketKind};
    let original = Some(SocketKind::Assembly {
        pcb: PcbSocketPreset::MillMax315,
        mcu_pin: McuPinPreset::MachinedRoundPin,
    });
    let (choice, draft) = SocketKindChoice::from_socket(original);
    assert_eq!(choice.to_socket(draft, original), original);
    assert_eq!(
        choice.to_socket(
            SocketDraft {
                pin: McuPinPreset::BarePin,
                ..draft
            },
            original
        ),
        Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::MillMax315,
            mcu_pin: McuPinPreset::BarePin,
        })
    );
}

#[test]
fn library_direct_clears_a_default_but_preserves_an_untouched_explicit_direct() {
    let original = Some(SocketKind::Assembly {
        pcb: PcbSocketPreset::Custom {
            housing_height_mm: 2.375,
            seating_datum_mm: 3.125,
        },
        mcu_pin: McuPinPreset::SpringPin,
    });
    let (choice, draft) = SocketKindChoice::from_socket(original);
    assert_eq!(choice.to_socket(draft, original), original);
    assert_eq!(SocketKindChoice::Direct.to_socket(draft, original), None);
    for stored in [None, Some(SocketKind::Direct)] {
        let (choice, draft) = SocketKindChoice::from_socket(stored);
        assert_eq!(choice, SocketKindChoice::Direct);
        assert_eq!(choice.to_socket(draft, stored), stored);
    }
}
