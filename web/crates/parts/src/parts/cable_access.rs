//! USB-C cable opening editing for the Parts fit-profile editor.
//!
//! [`PortInterface`] stays the connector datum; [`CableAccessSpec`] adds the
//! pluggable plug-nose plus overmold/boot envelope. Bundled MCU USB ports
//! resolve the practical default automatically, imported/custom interfaces
//! opt in explicitly, and every interface accepts overrides. These pure
//! helpers project merged interfaces (authored definition list wins, else the
//! generator registry fallback), toggle opt-in, and edit overrides ahead of
//! the existing whole-definition profile save.

use boardstudio_core_mechanical_base::mechanical::ports::access::{
    effective_cable_access, is_usb_c_port,
};
use boardstudio_core_mechanical_base::mechanical::ports::registry_port_interfaces;
use boardstudio_model::model::{CableAccessSpec, Part, PartDefinition, PortInterface, Pose2, Side};

/// Merged port interfaces at library level: the authored definition list
/// wins, else the generator registry with catalogue-default parameters.
pub(crate) fn library_port_interfaces(definition: &PartDefinition) -> Vec<PortInterface> {
    if !definition.port_interfaces.is_empty() {
        return definition.port_interfaces.clone();
    }
    // The registry read only consults generator parameters; a library-level
    // stub carries none.
    let stub = Part {
        keycap: None,
        outline: None,
        id: String::new(),
        definition_id: definition.id.clone(),
        reference: String::new(),
        pose: Pose2 {
            at: boardstudio_model::model::Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
        },
        side: Side::Front,
        anchor: None,
        locked: None,
        properties: None,
        generator_parameters: None,
    };
    registry_port_interfaces(&stub, definition)
}

/// One interface with its USB recognition and effective cable spec.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CableInterfaceRow {
    pub(crate) interface: PortInterface,
    /// Whether the interface sweeps a cable corridor (explicit opt-in or
    /// bundled-MCU default).
    pub(crate) recognized: bool,
    pub(crate) effective: Option<CableAccessSpec>,
}

pub(crate) fn cable_rows(definition: &PartDefinition) -> Vec<CableInterfaceRow> {
    library_port_interfaces(definition)
        .into_iter()
        .map(|interface| {
            let recognized = is_usb_c_port(&interface, definition);
            let effective = recognized
                .then(|| effective_cable_access(&interface, definition))
                .flatten();
            CableInterfaceRow {
                interface,
                recognized,
                effective,
            }
        })
        .collect()
}

fn interface_mut<'a>(
    interfaces: &'a mut [PortInterface],
    id: &str,
) -> Option<&'a mut PortInterface> {
    interfaces.iter_mut().find(|interface| interface.id == id)
}

/// Opts an interface into (`Some`) or out of (`None`) pluggable cable
/// openings. Opting in seeds the nominal USB-C spec; opting a bundled-MCU
/// port out keeps it receptacle-only until re-enabled. Unknown ids leave the
/// list unchanged.
pub(crate) fn set_cable(
    interfaces: &[PortInterface],
    id: &str,
    cable: Option<CableAccessSpec>,
) -> Vec<PortInterface> {
    let mut next = interfaces.to_vec();
    if let Some(interface) = interface_mut(&mut next, id) {
        interface.cable_access = cable;
    }
    next
}

/// Edits one interface's cable override in place. `None` when the interface
/// is missing or carries no cable spec to edit.
pub(crate) fn update_cable(
    interfaces: &[PortInterface],
    id: &str,
    edit: impl FnOnce(&mut CableAccessSpec),
) -> Option<Vec<PortInterface>> {
    let mut next = interfaces.to_vec();
    let cable = interface_mut(&mut next, id)?.cable_access.as_mut()?;
    edit(cable);
    Some(next)
}

/// Validates every cable override on the draft list.
pub(crate) fn validate_interfaces(interfaces: &[PortInterface]) -> Result<(), String> {
    for interface in interfaces {
        if let Some(cable) = &interface.cable_access {
            cable
                .validate()
                .map_err(|reason| format!("Port {}: {reason}", interface.id))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn imported_usb() -> PartDefinition {
        serde_json::from_value(json!({
            "id": "imported", "name": "Imported", "kind": "controller",
            "courtyard": [], "pads": [],
            "portInterfaces": [{
                "id": "usb", "label": "USB",
                "at": {"x": 0.0, "y": 9.0}, "out": {"x": 0.0, "y": 1.0},
                "width": 10.0, "zBottom": 1.5, "height": 4.5,
            }],
        }))
        .unwrap()
    }

    #[test]
    fn imported_usb_opts_in_explicitly_with_overrides() {
        // Imported interfaces stay receptacle-only until opted in.
        let definition = imported_usb();
        let rows = cable_rows(&definition);
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].recognized);
        assert_eq!(rows[0].effective, None);
        // Opt-in seeds the nominal spec with the practical overmold default.
        let interfaces = library_port_interfaces(&definition);
        let opted = set_cable(&interfaces, "usb", Some(CableAccessSpec::usb_c_default()));
        validate_interfaces(&opted).expect("nominal spec validates");
        let mut definition = definition;
        definition.port_interfaces = opted.clone();
        let rows = cable_rows(&definition);
        assert!(rows[0].recognized);
        assert_eq!(rows[0].effective, Some(CableAccessSpec::usb_c_default()));
        assert_eq!(
            rows[0]
                .effective
                .expect("effective")
                .effective_overmold_mm(),
            (13.35, 7.5)
        );
        // Overrides edit in place; clearing the overmold restores the default.
        let wider = update_cable(&opted, "usb", |cable| {
            cable.overmold = Some(boardstudio_model::model::CableOvermoldSpec {
                width_mm: 15.0,
                height_mm: 8.0,
            });
            cable.max_recess_mm = 9.0;
        })
        .expect("override edits");
        validate_interfaces(&wider).expect("override validates");
        assert_eq!(
            wider[0]
                .cable_access
                .expect("cable")
                .effective_overmold_mm(),
            (15.0, 8.0)
        );
        let reset = update_cable(&wider, "usb", |cable| cable.overmold = None).expect("reset");
        assert_eq!(
            reset[0]
                .cable_access
                .expect("cable")
                .effective_overmold_mm(),
            (13.35, 7.5)
        );
        // Unknown ids and missing specs never mutate.
        assert_eq!(set_cable(&opted, "missing", None), opted);
        assert_eq!(update_cable(&interfaces, "usb", |_| {}), None);
        assert_eq!(update_cable(&opted, "missing", |_| {}), None);
        // Opt-out returns the interface to receptacle-only.
        let out = set_cable(&opted, "usb", None);
        assert_eq!(out[0].cable_access, None);
    }

    #[test]
    fn cable_validation_rejects_bad_envelopes() {
        let interfaces = library_port_interfaces(&imported_usb());
        let bad = update_cable(
            &set_cable(&interfaces, "usb", Some(CableAccessSpec::usb_c_default())),
            "usb",
            |cable| cable.plug_nose_width_mm = 99.0,
        )
        .expect("edited");
        assert!(validate_interfaces(&bad).is_err());
    }
}
