use super::*;
use std::collections::{BTreeMap, BTreeSet};

fn role(signal: VikSignal) -> String {
    serde_json::to_value(signal)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}
fn rail_matches(signal: VikSignal, name: &str) -> bool {
    let normalized = name.trim().trim_start_matches('+').to_ascii_uppercase();
    match signal {
        VikSignal::Gnd => matches!(normalized.as_str(), "GND" | "GROUND" | "VSS"),
        VikSignal::V3v3 => matches!(normalized.as_str(), "3V3" | "3.3V" | "VDD_3V3"),
        VikSignal::V5 => matches!(normalized.as_str(), "5V" | "V5" | "VBUS"),
        _ => false,
    }
}

struct ConnectionTrackers<'a> {
    doc: &'a ProjectDoc,
    board_id: &'a str,
    board: Option<&'a Board>,
    controller: Option<&'a Part>,
    controller_def: Option<&'a PartDefinition>,
    profile: Option<crate::electrical_profiles::ElectricalProfile>,
    findings: Vec<Finding>,
    private_findings: Vec<Finding>,
    addresses: BTreeMap<(String, String, u8), String>,
    private: BTreeMap<String, (String, VikSignal, ModuleProtocol)>,
    currents: BTreeMap<String, (f64, Option<f64>, Vec<String>)>,
    pullups: BTreeMap<(String, String), Vec<(String, f64)>>,
    connector_assignments: BTreeMap<(String, VikSignal), (String, String)>,
}

impl<'a> ConnectionTrackers<'a> {
    fn new(doc: &'a ProjectDoc, board_id: &'a str) -> Self {
        let controller_id = doc
            .hardware
            .as_ref()
            .and_then(|h| h.board(board_id))
            .and_then(|b| b.controller_part_id.as_deref());
        let board = doc.boards.iter().find(|b| b.id == board_id);
        let controller = controller_id
            .and_then(|id| doc.parts.iter().find(|p| p.id == id))
            .or_else(|| {
                let mut p = doc.parts.iter().filter(|p| {
                    board.is_some_and(|b| b.part_ids.contains(&p.id))
                        && doc
                            .definitions
                            .iter()
                            .any(|d| d.id == p.definition_id && d.kind == PartKind::Controller)
                });
                let first = p.next();
                if p.next().is_none() { first } else { None }
            });
        let controller_def =
            controller.and_then(|p| doc.definitions.iter().find(|d| d.id == p.definition_id));
        let profile = controller_def
            .and_then(|d| d.generator.as_ref())
            .and_then(|g| crate::electrical_profiles::profile(&g.source));
        Self {
            doc,
            board_id,
            board,
            controller,
            controller_def,
            profile,
            findings: Vec::new(),
            private_findings: Vec::new(),
            addresses: BTreeMap::new(),
            private: BTreeMap::new(),
            currents: BTreeMap::new(),
            pullups: BTreeMap::new(),
            connector_assignments: BTreeMap::new(),
        }
    }

    fn module_def(&self, id: &str) -> Option<&'a ModuleDefinition> {
        self.doc.module_definitions.iter().find(|d| d.id == id)
    }

    fn wire(&self, terminal: &str) -> String {
        if let (Some(controller), Some(definition)) = (self.controller, self.controller_def)
            && let Some(pads) = definition.terminals.get(terminal)
        {
            if let Some(net) = self.doc.nets.iter().find(|net| {
                self.board
                    .is_some_and(|board| board.net_ids.contains(&net.id))
                    && net
                        .pins
                        .iter()
                        .any(|pin| pin.part_id == controller.id && pads.contains(&pin.pad_id))
            }) {
                return net.id.clone();
            }
            if let Some(pad) = pads.first() {
                return format!("controller/{}/{pad}", controller.id);
            }
        }
        format!("terminal/{terminal}")
    }

    fn record(
        &mut self,
        id: &str,
        code: &str,
        message: impl Into<String>,
        target_ids: Vec<String>,
        severity: Severity,
    ) {
        self.findings.push(Finding {
            id: format!("module/{id}/{code}"),
            scope: Scope::Pcb,
            severity,
            message: message.into(),
            target_ids,
        });
    }

    fn err(&mut self, id: &str, code: &str, message: impl Into<String>) {
        let targets = vec![id.to_string(), self.board_id.into()];
        self.record(id, code, message, targets, Severity::Error);
    }

    fn check_logic_voltage(&mut self, id: &str, def: &ModuleDefinition, require_finite: bool) {
        if def.electrical.logic_voltage.is_some_and(|voltage| {
            (require_finite && !voltage.is_finite()) || (voltage - 3.3).abs() > 0.01
        }) {
            self.err(
                id,
                "logic-voltage",
                "VIK signals require 3.3 V logic; a 5 V rail does not permit 5 V GPIO.",
            );
        }
    }

    fn check_i2c_pullup(
        &mut self,
        id: &str,
        def: &ModuleDefinition,
        scl_sda: Option<(String, String)>,
        rail_ok: bool,
    ) {
        let Some(resistance) = def
            .electrical
            .pullup_ohms
            .filter(|_| def.electrical.protocol == ModuleProtocol::I2c)
        else {
            return;
        };
        if !resistance.is_finite() || resistance <= 0.0 {
            self.err(
                id,
                "pullup-profile",
                "I²C pull-up resistance must be a finite positive value.",
            );
        } else if !def.gates.iter().any(|gate| gate.code == "pullup-supply")
            && rail_ok
            && let Some(bus) = scl_sda
        {
            self.pullups
                .entry(bus)
                .or_default()
                .push((id.to_string(), resistance));
        }
    }

    fn record_private_contact(
        &mut self,
        wire: String,
        id: &str,
        signal: VikSignal,
        protocol: ModuleProtocol,
        message: impl FnOnce(&str) -> String,
    ) {
        if protocol != ModuleProtocol::PassThrough
            && matches!(
                signal,
                VikSignal::Cs | VikSignal::Gpio1 | VikSignal::Gpio2 | VikSignal::Rgb
            )
            && let Some((owner, _, _)) = self
                .private
                .insert(wire, (id.to_string(), signal, protocol))
        {
            self.private_findings.push(Finding {
                id: format!("module/{id}/shared-private-contact"),
                scope: Scope::Pcb,
                severity: Severity::Error,
                message: message(&owner),
                target_ids: vec![owner, id.to_string(), self.board_id.into()],
            });
        }
    }

    fn record_i2c_address(
        &mut self,
        key: (String, String, u8),
        id: &str,
        message: impl FnOnce(&str) -> String,
    ) {
        if let Some(owner) = self.addresses.insert(key, id.to_string()) {
            let targets = vec![owner.clone(), id.to_string(), self.board_id.into()];
            self.record(id, "i2c-address", message(&owner), targets, Severity::Error);
        }
    }

    fn finalize_and_finish(mut self) -> Vec<Finding> {
        for ((scl, sda), devices) in std::mem::take(&mut self.pullups) {
            if devices.len() < 2 {
                continue;
            }
            let equivalent = 1.0 / devices.iter().map(|(_, ohms)| 1.0 / ohms).sum::<f64>();
            if !equivalent.is_finite() || equivalent <= 0.0 {
                continue;
            }
            let owner = devices[0].0.clone();
            let mut targets: Vec<_> = devices.iter().map(|(id, _)| id.clone()).collect();
            targets.push(self.board_id.into());
            self.record(
                &owner,
                "i2c-pullups",
                format!(
                    "{} enabled pull-up networks share SCL/SDA and produce approximately {:.0} Ω in parallel. Review the bus against the selected controller and devices.",
                    devices.len(),
                    equivalent
                ),
                targets,
                Severity::Warning,
            );
            let _ = (scl, sda);
        }
        self.findings.extend(self.private_findings);
        self.findings
    }

    fn check_mounted_signals(
        &mut self,
        instance: &MountedModule,
        def: &ModuleDefinition,
        connection: &ModuleConnection,
    ) {
        let mut used = BTreeSet::new();
        for signal in &def.electrical.required_signals {
            let role_name = role(*signal);
            let Some(terminal) = connection.assignments.get(signal).filter(|s| !s.is_empty())
            else {
                self.err(
                    &instance.id,
                    &format!("contact/{role_name}"),
                    format!(
                        "Assign the {role_name} contact to a real controller terminal or power rail."
                    ),
                );
                continue;
            };
            if matches!(signal, VikSignal::Gnd | VikSignal::V3v3 | VikSignal::V5) {
                if !self
                    .controller_def
                    .is_some_and(|d| d.terminals.get(terminal).is_some_and(|p| !p.is_empty()))
                {
                    self.err(
                        &instance.id,
                        &format!("rail/{role_name}"),
                        format!(
                            "Power terminal {terminal} is not exposed by the selected controller."
                        ),
                    );
                }
                let expected = if *signal == VikSignal::V5 {
                    5.0
                } else if *signal == VikSignal::V3v3 {
                    3.3
                } else {
                    0.0
                };
                if *signal != VikSignal::Gnd
                    && !connection
                        .rail_voltages
                        .get(signal)
                        .is_some_and(|v| v.is_finite() && (*v - expected).abs() < 0.01)
                {
                    self.err(
                        &instance.id,
                        &format!("rail-voltage/{role_name}"),
                        format!("Confirm the {expected} V supply separately from the 3.3 V signal logic."),
                    );
                }
                continue;
            }
            let capability = self
                .profile
                .as_ref()
                .and_then(|p| p.pins.iter().find(|p| p.terminal == terminal));
            let usable = capability.is_some_and(|p| {
                self.controller_def
                    .is_some_and(|d| d.terminals.contains_key(p.terminal))
            });
            let reserved = capability.is_some_and(|p| {
                self.profile
                    .as_ref()
                    .is_some_and(|profile| profile.reserved_gpios.contains(&p.firmware_gpio))
            });
            if !usable || reserved {
                self.err(
                    &instance.id,
                    &format!("gpio/{role_name}"),
                    format!("{terminal} is not an available reviewed controller GPIO."),
                );
            }
            let wire_id = self.wire(terminal);
            if !used.insert(wire_id.clone()) {
                self.err(
                    &instance.id,
                    "contact-alias",
                    format!("Two different VIK signals cannot use controller contact {terminal}."),
                );
            }
            self.record_private_contact(wire_id, &instance.id, *signal, def.electrical.protocol, |owner| {
                format!("{terminal} is also consumed by {owner}; splitter outputs do not provide independent CS or GPIO.")
            });
        }
    }

    fn check_mounted_connector_and_chain(
        &mut self,
        instance: &MountedModule,
        def: &ModuleDefinition,
        connection: &ModuleConnection,
    ) {
        for (signal, terminal) in &connection.assignments {
            if terminal.is_empty() {
                continue;
            }
            let key = (connection.host_connector_part_id.clone(), *signal);
            if let Some((previous, owner)) = self.connector_assignments.get(&key) {
                if previous != terminal {
                    let owner = owner.clone();
                    let previous = previous.clone();
                    let mut pair_targets = vec![
                        owner.clone(),
                        instance.id.clone(),
                        connection.host_connector_part_id.clone(),
                        self.board_id.into(),
                    ];
                    pair_targets.sort();
                    pair_targets.dedup();
                    self.record(
                        &instance.id,
                        &format!("host-contact-assignment/{}", role(*signal)),
                        format!(
                            "Modules {owner} and {} assign the same shared host connector's {} contact to different MCU terminals ({previous} and {terminal}).",
                            instance.id,
                            role(*signal)
                        ),
                        pair_targets,
                        Severity::Error,
                    );
                }
            } else {
                self.connector_assignments
                    .insert(key, (terminal.clone(), instance.id.clone()));
            }
        }
        for gate in def.gates.iter().filter(|gate| {
            matches!(
                gate.output,
                HardwareOutput::Footprint | HardwareOutput::Electrical
            )
        }) {
            self.err(
                &instance.id,
                &format!("gate/{}", gate.code),
                gate.message.clone(),
            );
        }
        let connector_def = self
            .doc
            .parts
            .iter()
            .find(|p| {
                p.id == connection.host_connector_part_id
                    && self.board.is_some_and(|b| b.part_ids.contains(&p.id))
            })
            .and_then(|p| {
                self.doc
                    .definitions
                    .iter()
                    .find(|d| d.id == p.definition_id)
            });
        if !connector_def.is_some_and(|d| {
            d.hardware_profile
                .as_ref()
                .is_some_and(|h| h.vik_role == Some(VikRole::Host))
        }) {
            self.err(
                &instance.id,
                "host-role",
                "Choose a VIK host connector on this PCB; a module-side connector has reversed numbering.",
            );
        }
        if !def
            .interfaces
            .iter()
            .any(|p| p.id == connection.module_port_id && p.role == VikRole::Module)
        {
            self.err(
                &instance.id,
                "module-role",
                "Connect a module-side input port, preserving all twelve reversed contact roles.",
            );
        }
        if connection.cable_type != "type-a-12-0.5" {
            self.err(
                &instance.id,
                "cable",
                "VIK requires a 12-contact, 0.5 mm pitch Type A FFC cable.",
            );
        }
        if let Some(upstream) = &connection.upstream_module_id {
            let parent = self
                .doc
                .modules
                .iter()
                .find(|m| m.id == *upstream && m.host_board_id == self.board_id && !m.detached);
            if upstream == &instance.id
                || !parent.is_some_and(|p| {
                    p.connection.as_ref().is_some_and(|c| {
                        c.host_connector_part_id == connection.host_connector_part_id
                            && c.assignments == connection.assignments
                    }) && self.module_def(&p.definition_id).is_some_and(|d| {
                        d.interfaces.iter().any(|port| {
                            Some(&port.id) == connection.upstream_port_id.as_ref()
                                && port.role == VikRole::Host
                        })
                    })
                })
            {
                self.err(
                    &instance.id,
                    "pass-through",
                    "A splitter output must share its parent's actual host contacts and select a host-side output port.",
                );
            }
            let mut seen = BTreeSet::from([instance.id.as_str()]);
            let mut next = Some(upstream.as_str());
            while let Some(id) = next {
                if !seen.insert(id) {
                    self.err(
                        &instance.id,
                        "connection-cycle",
                        "Module connections contain a cycle.",
                    );
                    break;
                }
                next = self
                    .doc
                    .modules
                    .iter()
                    .find(|m| m.id == id)
                    .and_then(|m| m.connection.as_ref())
                    .and_then(|c| c.upstream_module_id.as_deref());
            }
        }
    }

    fn check_mounted_module(
        &mut self,
        instance: &MountedModule,
        def: &ModuleDefinition,
        connection: &ModuleConnection,
    ) {
        self.check_mounted_connector_and_chain(instance, def, connection);
        self.check_logic_voltage(&instance.id, def, false);
        let rail_ok = connection
            .rail_voltages
            .get(&VikSignal::V3v3)
            .is_some_and(|voltage| voltage.is_finite() && (*voltage - 3.3).abs() < 0.01);
        let scl_sda = connection
            .assignments
            .get(&VikSignal::Scl)
            .zip(connection.assignments.get(&VikSignal::Sda))
            .map(|(scl, sda)| (self.wire(scl), self.wire(sda)));
        self.check_i2c_pullup(&instance.id, def, scl_sda, rail_ok);
        self.check_mounted_signals(instance, def, connection);
        if let Some(address) = def.electrical.i2c_address
            && let (Some(scl), Some(sda)) = (
                connection.assignments.get(&VikSignal::Scl),
                connection.assignments.get(&VikSignal::Sda),
            )
        {
            self.record_i2c_address((self.wire(scl), self.wire(sda), address), &instance.id, |owner| {
                format!("{owner} and {} share I2C address 0x{address:02X} on {scl}/{sda}. Use separate buses or explicit isolation.", instance.id)
            });
        }
        let current = self
            .currents
            .entry(connection.host_connector_part_id.clone())
            .or_insert((0.0, connection.supply_current_ma, vec![]));
        current.2.push(instance.id.clone());
        if let Some(ma) = def
            .electrical
            .current_ma
            .filter(|v| v.is_finite() && *v >= 0.0)
        {
            current.0 += ma;
        } else {
            self.record(
                &instance.id,
                "power-unverified",
                "Module current is unknown; the shared supply/cable budget is not qualified.",
                vec![instance.id.clone(), self.board_id.into()],
                Severity::Warning,
            );
        }
    }

    fn check_embedded_circuit(
        &mut self,
        instance: &crate::model::EmbeddedCircuit,
        def: &ModuleDefinition,
    ) {
        self.check_logic_voltage(&instance.id, def, true);
        let mut embedded_ports_confirmed = true;
        for signal in &def.electrical.required_signals {
            let name = role(*signal);
            let Some(net_id) = instance.ports.get(&name) else {
                self.err(
                    &instance.id,
                    &format!("port/{name}"),
                    format!("Required {name} signal is absent from the editable circuit."),
                );
                embedded_ports_confirmed = false;
                continue;
            };
            let host_net = (!net_id.starts_with("embedded/"))
                .then(|| {
                    self.board
                        .filter(|board| board.net_ids.contains(net_id))
                        .and_then(|_| self.doc.nets.iter().find(|net| net.id == *net_id))
                })
                .flatten();
            if let Some(expected) = host_net {
                if matches!(signal, VikSignal::Gnd | VikSignal::V3v3 | VikSignal::V5)
                    && !rail_matches(*signal, &expected.name)
                {
                    self.err(
                        &instance.id,
                        &format!("rail/{name}"),
                        format!(
                            "Joined {name} port to host net {} instead of its matching power rail.",
                            expected.name
                        ),
                    );
                    embedded_ports_confirmed = false;
                }
            } else {
                self.err(
                    &instance.id,
                    &format!("unjoined/{name}"),
                    format!("Join the circuit's {name} port to an existing host PCB net."),
                );
                embedded_ports_confirmed = false;
            }
        }
        for signal in &def.electrical.required_signals {
            let Some(net) = instance.ports.get(&role(*signal)) else {
                continue;
            };
            self.record_private_contact(net.clone(), &instance.id, *signal, def.electrical.protocol, |owner| {
                format!("Wire {net} is also consumed by {owner}; embedded and mounted devices do not have independent CS or GPIO on a joined net.")
            });
        }
        if let (Some(address), Some(scl), Some(sda)) = (
            def.electrical.i2c_address,
            instance.ports.get("scl"),
            instance.ports.get("sda"),
        ) {
            self.record_i2c_address((scl.clone(), sda.clone(), address), &instance.id, |owner| {
                format!("Devices {owner} and {} share fixed address 0x{address:02X}; use separate buses or isolation.", instance.id)
            });
        }
        let scl_sda = instance
            .ports
            .get("scl")
            .cloned()
            .zip(instance.ports.get("sda").cloned());
        self.check_i2c_pullup(
            &instance.id,
            def,
            scl_sda,
            embedded_ports_confirmed && def.electrical.required_signals.contains(&VikSignal::V3v3),
        );
    }
}

pub fn connection_findings(doc: &ProjectDoc, board_id: &str) -> Vec<Finding> {
    let instances: Vec<_> = super::active_instances(doc, board_id).collect();
    if instances.is_empty()
        && !doc
            .embedded_circuits
            .iter()
            .any(|circuit| circuit.host_board_id == board_id)
    {
        return Vec::new();
    }
    let mut trackers = ConnectionTrackers::new(doc, board_id);
    for instance in instances {
        if let (Some(def), Some(connection)) = (
            trackers.module_def(&instance.definition_id),
            &instance.connection,
        ) {
            trackers.check_mounted_module(instance, def, connection);
        }
    }
    for (_, (used, budget, targets)) in std::mem::take(&mut trackers.currents) {
        if budget.is_some_and(|v| !v.is_finite() || v < used || v <= 0.0) {
            let owner = targets[0].clone();
            trackers.record(
                &owner,
                "current-budget",
                format!("Combined known module current is {used:.1} mA and exceeds the assigned supply budget."),
                targets,
                Severity::Error,
            );
        }
    }
    // Embedded copies use actual joined net identities, rather than a bus label.
    for instance in doc
        .embedded_circuits
        .iter()
        .filter(|c| c.host_board_id == board_id)
    {
        if let Some(def) = trackers.module_def(&instance.definition_id) {
            trackers.check_embedded_circuit(instance, def);
        }
    }
    trackers.finalize_and_finish()
}

pub fn host_requirements(
    doc: &ProjectDoc,
    board_id: &str,
) -> Vec<boardstudio_model::electrical_peripherals::PeripheralRequirement> {
    let mut connections: BTreeMap<String, (BTreeSet<VikSignal>, ModuleConnection)> =
        BTreeMap::new();
    for m in super::active_instances(doc, board_id) {
        if let (Some(c), Some(d)) = (
            &m.connection,
            doc.module_definitions
                .iter()
                .find(|d| d.id == m.definition_id),
        ) {
            let entry = connections
                .entry(c.host_connector_part_id.clone())
                .or_insert((BTreeSet::new(), c.clone()));
            entry
                .0
                .extend(d.electrical.required_signals.iter().copied());
        }
    }
    connections
        .into_iter()
        .filter_map(|(part_id, (signals, c))| {
            let part = doc.parts.iter().find(|p| p.id == part_id)?;
            let def = doc
                .definitions
                .iter()
                .find(|d| d.id == part.definition_id)?;
            if def.hardware_profile.as_ref()?.vik_role != Some(VikRole::Host) {
                return None;
            }
            let mapping = placement::vik_signals(VikRole::Host);
            let mut gpio = Vec::new();
            let mut fixed = Vec::new();
            for signal in signals {
                let number = (mapping.iter().position(|s| *s == signal)? + 1).to_string();
                if matches!(signal, VikSignal::Gnd | VikSignal::V3v3 | VikSignal::V5) {
                    if let Some(terminal) = c.assignments.get(&signal) {
                        fixed.push((number, terminal.clone()));
                    }
                } else {
                    gpio.push((
                        number,
                        format!(
                            "vik/{}/{}/{}",
                            board_id,
                            c.host_connector_part_id,
                            role(signal)
                        ),
                    ));
                }
            }
            Some(
                boardstudio_model::electrical_peripherals::PeripheralRequirement {
                    part_id,
                    source: "vik-host".into(),
                    kind: "vik".into(),
                    gpio_terminals: gpio,
                    fixed_terminals: fixed,
                    rotary: None,
                    press_key_id: None,
                },
            )
        })
        .collect()
}

pub fn connection_locks(doc: &ProjectDoc, board_id: &str) -> BTreeMap<String, String> {
    super::active_instances(doc, board_id)
        .filter_map(|m| m.connection.as_ref())
        .flat_map(|c| {
            c.assignments
                .iter()
                .filter(|(signal, _)| {
                    !matches!(signal, VikSignal::Gnd | VikSignal::V3v3 | VikSignal::V5)
                })
                .map(move |(signal, pin)| {
                    (
                        format!(
                            "vik/{board_id}/{}/{}",
                            c.host_connector_part_id,
                            role(*signal)
                        ),
                        pin.clone(),
                    )
                })
        })
        .collect()
}
