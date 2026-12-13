//! Electrical plan resolver: controller capabilities, net construction, and plan assembly.
use super::allocation::{allocate_pins, finalize_nets};
use super::discovery::{discover_keys, required_signals, resolve_jumpers};
use super::helpers::{
    MatrixKey, add_net, definition, diagnostic, diode_terminals, pins, signature, terminal,
};
use crate::model::*;
use boardstudio_model::electrical::{
    ElectricalAssignment, ElectricalDiagnostic, ElectricalMode, ElectricalPlan,
    ElectricalPlanRequest,
};
use std::collections::{BTreeMap, BTreeSet};

struct ResolvedController<'a> {
    part: Option<&'a Part>,
    definition: Option<&'a PartDefinition>,
    profile: Option<crate::electrical_profiles::ElectricalProfile>,
    capabilities: Vec<&'static crate::electrical_profiles::PinCapability>,
}

impl ResolvedController<'_> {
    fn add_net(
        &self,
        nets: &mut BTreeMap<String, Net>,
        prefix: &str,
        function: &str,
        terminal: &str,
    ) {
        if let (Some(controller), Some(definition)) = (self.part, self.definition) {
            add_net(
                nets,
                prefix,
                function,
                pins(definition, terminal, &controller.id),
            );
        }
    }
}

struct ElectricalResolver<'a> {
    doc: &'a ProjectDoc,
    request: &'a ElectricalPlanRequest,
    board: &'a Board,
    config: Option<&'a ElectricalBoardConfiguration>,
    prefix: String,
    plan: ElectricalPlan,
}

impl<'a> ElectricalResolver<'a> {
    fn construct_peripheral_nets(
        &mut self,
        controller: &ResolvedController<'_>,
        allocated: &BTreeMap<String, &crate::electrical_profiles::PinCapability>,
        nets: &mut BTreeMap<String, Net>,
    ) {
        let plan = &mut self.plan;
        let has_power_switch = plan
            .peripherals
            .iter()
            .any(|peripheral| peripheral.kind == "power-switch");
        for peripheral in &plan.peripherals {
            let Some(part) = self
                .doc
                .parts
                .iter()
                .find(|part| part.id == peripheral.part_id)
            else {
                continue;
            };
            let Some(definition) = definition(self.doc, part) else {
                continue;
            };
            for (terminal, function) in &peripheral.gpio_terminals {
                let connections = pins(definition, terminal, &part.id);
                if connections.is_empty() {
                    diagnostic(
                        &mut plan.diagnostics,
                        "peripheral-terminal-missing",
                        format!("{} has no available {terminal} terminal", part.reference),
                        Some(&part.id),
                    );
                }
                add_net(nets, &self.prefix, function, connections);
                if let Some(pin) = allocated.get(function) {
                    controller.add_net(nets, &self.prefix, function, pin.terminal);
                    if controller.part.is_some() && controller.definition.is_some() {
                        plan.peripheral_pins
                            .insert(function.clone(), pin.firmware_gpio.into());
                    }
                }
            }
            for (terminal, destination) in &peripheral.fixed_terminals {
                let target = if destination == "BAT_P" && !has_power_switch {
                    "RAW"
                } else {
                    destination.as_str()
                };
                let function = format!("power/{}", target.to_lowercase());
                add_net(
                    nets,
                    &self.prefix,
                    &function,
                    pins(definition, terminal, &part.id),
                );
                if target != "BAT_P" {
                    controller.add_net(nets, &self.prefix, &function, target);
                }
            }
        }
    }

    fn construct_rgb_chain_nets(&mut self, rgb_parts: &[String], nets: &mut BTreeMap<String, Net>) {
        for pair in rgb_parts.windows(2) {
            let Some(previous) = self.doc.parts.iter().find(|part| part.id == pair[0]) else {
                continue;
            };
            let Some(next) = self.doc.parts.iter().find(|part| part.id == pair[1]) else {
                continue;
            };
            let (Some(previous_def), Some(next_def)) =
                (definition(self.doc, previous), definition(self.doc, next))
            else {
                continue;
            };
            let mut connections = pins(previous_def, "P2", &previous.id);
            connections.extend(pins(next_def, "P4", &next.id));
            if connections.len() < 2 {
                diagnostic(
                    &mut self.plan.diagnostics,
                    "rgb-terminal-missing",
                    "RGB chain needs reviewed DIN and DOUT pads",
                    Some(&previous.id),
                );
            }
            add_net(
                nets,
                &self.prefix,
                &format!("rgb-chain/{}", previous.id),
                connections,
            );
        }
    }

    fn construct_key_nets(
        &mut self,
        keys: &[MatrixKey<'_>],
        controller: &ResolvedController<'_>,
        columns: usize,
        allocated_and_locks: (
            &BTreeMap<String, &crate::electrical_profiles::PinCapability>,
            &BTreeMap<String, String>,
        ),
        nets: &mut BTreeMap<String, Net>,
    ) {
        let (allocated, locks) = allocated_and_locks;
        let plan = &mut self.plan;
        for (index, key) in keys.iter().enumerate() {
            let row = if plan.mode == ElectricalMode::Direct {
                0
            } else {
                index / columns.max(1)
            };
            let column = if plan.mode == ElectricalMode::Direct {
                index
            } else {
                index % columns.max(1)
            };
            let row_function = format!("row/{row}");
            let column_function = format!("column/{column}");
            let row_cap = allocated.get(&row_function);
            let col_cap = allocated.get(&column_function);
            let direct = allocated.get(&key.part.id);
            let switch_row = pins(key.definition, terminal(key.definition, true), &key.part.id);
            let switch_column = pins(
                key.definition,
                terminal(key.definition, false),
                &key.part.id,
            );
            if plan.mode == ElectricalMode::Direct {
                add_net(
                    nets,
                    &self.prefix,
                    &format!("direct/{}", key.part.id),
                    switch_column,
                );
                add_net(nets, &self.prefix, "power/gnd", switch_row);
                if let Some(pin) = direct {
                    controller.add_net(
                        nets,
                        &self.prefix,
                        &format!("direct/{}", key.part.id),
                        pin.terminal,
                    );
                    controller.add_net(nets, &self.prefix, "power/gnd", "GND");
                }
            } else {
                add_net(nets, &self.prefix, &column_function, switch_column);
                if let Some((diode, definition)) = key.diode
                    && let Some((anode, cathode)) = diode_terminals(definition)
                {
                    let (row_terminal, link_terminal) = if plan.diode_direction == "row2col" {
                        (anode, cathode)
                    } else {
                        (cathode, anode)
                    };
                    add_net(
                        nets,
                        &self.prefix,
                        &row_function,
                        pins(definition, row_terminal, &diode.id),
                    );
                    let mut link = switch_row;
                    link.extend(pins(definition, link_terminal, &diode.id));
                    add_net(nets, &self.prefix, &format!("link/{}", key.part.id), link);
                }
                if let Some(pin) = row_cap {
                    controller.add_net(nets, &self.prefix, &row_function, pin.terminal);
                }
                if let Some(pin) = col_cap {
                    controller.add_net(nets, &self.prefix, &column_function, pin.terminal);
                }
            }
            plan.assignments.push(ElectricalAssignment {
                key_id: key.part.id.clone(),
                matrix_id: key.matrix.id.clone(),
                row: row as u32,
                column: column as u32,
                row_pin: row_cap
                    .map(|pin| pin.terminal.to_string())
                    .unwrap_or_default(),
                column_pin: col_cap
                    .or(direct)
                    .map(|pin| pin.terminal.to_string())
                    .unwrap_or_default(),
                row_firmware_gpio: row_cap.map(|pin| pin.firmware_gpio.to_string()),
                column_firmware_gpio: col_cap.map(|pin| pin.firmware_gpio.to_string()),
                direct_gpio: direct.map(|pin| pin.firmware_gpio.to_string()),
                locked: locks.contains_key(&key.part.id)
                    || locks.contains_key(&row_function)
                    || locks.contains_key(&column_function),
            });
        }
    }

    fn resolve_controller(&mut self) -> ResolvedController<'a> {
        let selected = self
            .request
            .controller_part_id
            .as_ref()
            .or_else(|| self.config.and_then(|c| c.controller_part_id.as_ref()));
        let controllers = self
            .doc
            .parts
            .iter()
            .filter(|part| self.board.part_ids.contains(&part.id))
            .filter(|part| {
                definition(self.doc, part).is_some_and(|definition| {
                    definition.kind == PartKind::Controller
                        || definition
                            .generator
                            .as_ref()
                            .and_then(|generator| {
                                crate::electrical_profiles::profile(&generator.source)
                            })
                            .is_some_and(|profile| profile.kind == "controller")
                })
            })
            .collect::<Vec<_>>();
        let controller = selected
            .and_then(|id| controllers.iter().find(|part| part.id == *id).copied())
            .or_else(|| {
                if selected.is_none() && controllers.len() == 1 {
                    controllers.first().copied()
                } else {
                    None
                }
            });
        let controller_definition = controller.and_then(|part| definition(self.doc, part));
        let source = controller_definition
            .and_then(|definition| definition.generator.as_ref())
            .map(|generator| generator.source.as_str());
        let profile = source
            .and_then(crate::electrical_profiles::profile)
            .filter(|profile| profile.kind == "controller");
        if controller.is_none() {
            diagnostic(
                &mut self.plan.diagnostics,
                "missing-controller",
                "Place and select a controller on this PCB before resolving wiring",
                None,
            );
        } else if profile.is_none() {
            diagnostic(
                &mut self.plan.diagnostics,
                "unsupported-controller",
                "This controller needs a reviewed pin profile",
                None,
            );
        }
        self.plan.controller_part_id = controller.map(|part| part.id.clone());
        self.plan.controller_profile = source.map(str::to_string);
        if self
            .request
            .controller_profile
            .as_deref()
            .is_some_and(|requested| Some(requested) != source)
        {
            diagnostic(
                &mut self.plan.diagnostics,
                "controller-profile-mismatch",
                "The selected profile does not match the placed controller",
                None,
            );
        }
        let mut capabilities = vec![];
        if let (Some(controller), Some(definition), Some(profile)) =
            (controller, controller_definition, profile.as_ref())
        {
            let extras = controller.generator_flag(definition, "include_extra_pins", false);
            let reversible = controller.generator_flag(definition, "reversible", false);
            let reduced = controller.generator_flag(definition, "only_required_jumpers", false);
            if controller.generator_flag(definition, "invert_jumpers_position", false) {
                diagnostic(
                    &mut self.plan.diagnostics,
                    "unsupported-jumper-variant",
                    "Inverted MCU jumper positions are unsupported by this footprint",
                    Some(&controller.id),
                );
            }
            for pin in profile.pins {
                if pin.terminal.starts_with("P10") && pin.terminal.len() > 3 && !extras {
                    continue;
                }
                if pin.terminal == "P107"
                    && source.is_some_and(|source| source.contains("supermini"))
                    && reversible
                    && reduced
                {
                    continue;
                }
                if profile.reserved_gpios.contains(&pin.firmware_gpio)
                    || pins(definition, pin.terminal, &controller.id).is_empty()
                {
                    continue;
                }
                capabilities.push(pin);
            }
        }
        ResolvedController {
            part: controller,
            definition: controller_definition,
            profile,
            capabilities,
        }
    }

    fn resolve_keys_and_matrix_shape(&mut self) -> (Vec<MatrixKey<'a>>, usize, usize) {
        let keys = discover_keys(
            self.doc,
            self.board,
            self.plan.mode,
            &mut self.plan.diagnostics,
        );
        if keys.is_empty() {
            diagnostic(
                &mut self.plan.diagnostics,
                "no-keys",
                "Place a key layout on this PCB before resolving wiring",
                None,
            );
        }
        let directions = keys
            .iter()
            .map(|key| {
                match key
                    .matrix
                    .diode_direction
                    .unwrap_or(DiodeDirection::Row2col)
                {
                    DiodeDirection::Row2col => "row2col",
                    DiodeDirection::Col2row => "col2row",
                }
            })
            .collect::<BTreeSet<_>>();
        if directions.len() > 1 && self.plan.mode == ElectricalMode::Matrix {
            diagnostic(
                &mut self.plan.diagnostics,
                "mixed-diode-directions",
                "All clusters on one controller must use the same diode direction",
                None,
            );
        }
        self.plan.diode_direction = directions.first().unwrap_or(&"row2col").to_string();
        let count = keys.len();
        let (rows, columns) = if self.plan.mode == ElectricalMode::Direct {
            (0, count)
        } else {
            (1..=count.max(1))
                .map(|rows| (rows, count.div_ceil(rows)))
                .min_by_key(|(rows, cols)| (rows + cols, rows.abs_diff(*cols), *rows))
                .unwrap_or((1, count.max(1)))
        };
        (keys, rows, columns)
    }

    fn collect_peripherals_and_audit_parts(&mut self, keys: &[MatrixKey<'_>]) -> Vec<String> {
        self.plan.peripherals = crate::electrical_peripherals::describe(self.doc, &self.board.id);
        for finding in crate::modules::connection_findings(self.doc, &self.board.id) {
            self.plan.diagnostics.push(ElectricalDiagnostic {
                code: finding.id,
                severity: if finding.severity == Severity::Error {
                    "error"
                } else {
                    "warning"
                }
                .into(),
                message: finding.message,
                key_id: finding.target_ids.first().cloned(),
            });
        }
        let rgb_parts = self
            .plan
            .peripherals
            .iter()
            .filter(|peripheral| peripheral.kind == "rgb")
            .map(|peripheral| peripheral.part_id.clone())
            .collect::<Vec<_>>();
        for peripheral in self
            .plan
            .peripherals
            .iter_mut()
            .filter(|peripheral| peripheral.kind == "rgb")
            .skip(1)
        {
            peripheral.gpio_terminals.clear();
        }
        if self
            .plan
            .peripherals
            .iter()
            .filter(|peripheral| peripheral.kind == "display-i2c")
            .count()
            > 1
        {
            diagnostic(
                &mut self.plan.diagnostics,
                "i2c-address-conflict",
                "The SSD1306 displays share address 0x3C; configure distinct addresses before wiring",
                None,
            );
        }
        for part in self
            .doc
            .parts
            .iter()
            .filter(|part| self.board.part_ids.contains(&part.id))
        {
            let Some(definition) = definition(self.doc, part) else {
                continue;
            };
            if Some(&part.id) == self.plan.controller_part_id.as_ref()
                || keys.iter().any(|key| {
                    key.part.id == part.id
                        || key.diode.is_some_and(|(diode, _)| diode.id == part.id)
                })
                || self
                    .plan
                    .peripherals
                    .iter()
                    .any(|peripheral| peripheral.part_id == part.id)
                || self
                    .doc
                    .embedded_circuits
                    .iter()
                    .any(|circuit| circuit.part_ids.contains(&part.id))
                || definition.pads.iter().all(|pad| {
                    (pad.plated == Some(false) && pad.drill.is_some()) || pad.number.is_empty()
                })
            {
                continue;
            }
            diagnostic(
                &mut self.plan.diagnostics,
                "peripheral-profile-required",
                format!(
                    "{} needs a reviewed electrical profile before automatic handoff",
                    part.reference
                ),
                Some(&part.id),
            );
        }
        rgb_parts
    }

    fn apply_jumpers_and_module_aliases(
        &mut self,
        profile: Option<&crate::electrical_profiles::ElectricalProfile>,
        allocated: &BTreeMap<String, &crate::electrical_profiles::PinCapability>,
    ) {
        let instance_id = self.request.instance_id.as_ref();
        let instance = instance_id.and_then(|id| {
            self.doc
                .hardware
                .as_ref()?
                .instances
                .iter()
                .find(|instance| instance.id == *id && instance.board_id == self.board.id)
        });
        if instance_id.is_some() && instance.is_none() {
            diagnostic(
                &mut self.plan.diagnostics,
                "missing-physical-instance",
                "The selected physical assembly no longer belongs to this PCB",
                None,
            );
        }
        let (jumpers, aliases) = resolve_jumpers(
            self.doc,
            self.board,
            self.config,
            instance,
            self.plan.controller_part_id.as_ref(),
            &mut self.plan.diagnostics,
        );
        self.plan.jumpers = jumpers;
        self.plan.module_aliases = aliases;
        if let Some(profile) = profile {
            let gpio = |terminal: &str| {
                profile
                    .pins
                    .iter()
                    .find(|pin| {
                        pin.terminal
                            == self
                                .plan
                                .module_aliases
                                .get(terminal)
                                .map(String::as_str)
                                .unwrap_or(terminal)
                    })
                    .map(|pin| pin.firmware_gpio.to_string())
            };
            for assignment in &mut self.plan.assignments {
                if self.plan.mode == ElectricalMode::Direct {
                    assignment.direct_gpio = gpio(&assignment.column_pin);
                } else {
                    assignment.row_firmware_gpio = gpio(&assignment.row_pin);
                    assignment.column_firmware_gpio = gpio(&assignment.column_pin);
                }
            }
            for (function, pin) in allocated {
                if self.plan.peripheral_pins.contains_key(function)
                    && let Some(gpio) = gpio(pin.terminal)
                {
                    self.plan.peripheral_pins.insert(function.clone(), gpio);
                    self.plan.peripheral_terminals.insert(
                        function.clone(),
                        self.plan
                            .module_aliases
                            .get(pin.terminal)
                            .cloned()
                            .unwrap_or_else(|| pin.terminal.into()),
                    );
                }
            }
        }
    }

    fn populate_assigned_pins(
        &mut self,
        capabilities: &[&crate::electrical_profiles::PinCapability],
        allocated: &BTreeMap<String, &crate::electrical_profiles::PinCapability>,
        used: &BTreeSet<&str>,
        rows: usize,
        columns: usize,
    ) {
        let collect_pins = |prefix: &str, count: usize| {
            (0..count)
                .map(|index| {
                    allocated
                        .get(&format!("{prefix}/{index}"))
                        .map(|pin| pin.terminal.to_string())
                        .unwrap_or_default()
                })
                .collect()
        };
        self.plan.free_pins = capabilities
            .iter()
            .filter(|pin| !used.contains(pin.firmware_gpio))
            .map(|pin| pin.terminal.to_string())
            .collect();
        self.plan.row_pins = collect_pins("row", rows);
        self.plan.column_pins = if self.plan.mode == ElectricalMode::Matrix {
            collect_pins("column", columns)
        } else {
            vec![]
        };
    }
}

pub fn resolve(mut request: ElectricalPlanRequest) -> ElectricalPlan {
    if let Some(instance_id) = request.instance_id.as_ref() {
        request.document.physical_instance_id = request
            .document
            .hardware
            .as_ref()
            .and_then(|hardware| {
                hardware.instances.iter().find(|instance| {
                    &instance.id == instance_id
                        && request
                            .board_id
                            .as_ref()
                            .is_none_or(|board| &instance.board_id == board)
                })
            })
            .map(|instance| instance.id.clone());
    }
    let doc = &request.document;
    let board = request
        .board_id
        .as_ref()
        .and_then(|id| doc.boards.iter().find(|board| board.id == *id))
        .or_else(|| {
            if request.board_id.is_none() && doc.boards.len() == 1 {
                doc.boards.first()
            } else {
                None
            }
        });
    let mut plan = ElectricalPlan {
        instance_id: request.instance_id.clone(),
        jumpers: vec![],
        module_aliases: BTreeMap::new(),
        mode: request.mode,
        assignments: vec![],
        row_pins: vec![],
        column_pins: vec![],
        diagnostics: vec![],
        fingerprint: String::new(),
        board_id: board.map(|board| board.id.clone()),
        controller_part_id: None,
        controller_profile: None,
        revision: doc.revision,
        free_pins: vec![],
        nets: vec![],
        diode_direction: "row2col".into(),
        peripherals: vec![],
        peripheral_pins: BTreeMap::new(),
        peripheral_terminals: BTreeMap::new(),
    };
    let Some(board) = board else {
        diagnostic(
            &mut plan.diagnostics,
            "missing-board",
            "Select one PCB design to resolve wiring",
            None,
        );
        return plan;
    };
    let config = doc
        .hardware
        .as_ref()
        .and_then(|hardware| hardware.board(&board.id));
    let prefix = format!("generated/electrical/{}/", board.id);
    let mut resolver = ElectricalResolver {
        doc,
        request: &request,
        board,
        config,
        prefix: prefix.clone(),
        plan,
    };
    let resolved_controller = resolver.resolve_controller();
    let (keys, rows, columns) = resolver.resolve_keys_and_matrix_shape();
    let mut locks = config
        .map(|config| config.locks.clone())
        .unwrap_or_default();
    locks.extend(request.locks.clone());
    locks.extend(crate::modules::connection_locks(doc, &board.id));
    let baseline = config.and_then(|config| config.protected_handoff.as_ref());
    let rgb_parts = resolver.collect_peripherals_and_audit_parts(&keys);
    let functions = required_signals(
        &resolver.plan.peripherals,
        resolver.plan.mode,
        rows,
        columns,
        keys.iter(),
    );
    let (allocated, used) = allocate_pins(
        &functions,
        &resolved_controller.capabilities,
        &locks,
        baseline,
        &config
            .map(|item| item.assignments.clone())
            .unwrap_or_default(),
        &mut resolver.plan.diagnostics,
    );
    resolver.populate_assigned_pins(
        &resolved_controller.capabilities,
        &allocated,
        &used,
        rows,
        columns,
    );
    let mut nets = BTreeMap::new();
    resolver.construct_peripheral_nets(&resolved_controller, &allocated, &mut nets);
    resolver.construct_rgb_chain_nets(&rgb_parts, &mut nets);
    resolver.construct_key_nets(
        &keys,
        &resolved_controller,
        columns,
        (&allocated, &locks),
        &mut nets,
    );
    resolver.plan.nets = finalize_nets(nets, &prefix, &doc.nets, &mut resolver.plan.diagnostics);
    resolver.apply_jumpers_and_module_aliases(resolved_controller.profile.as_ref(), &allocated);
    resolver.plan.fingerprint = signature(&(
        resolver.plan.mode,
        &resolver.plan.board_id,
        &resolver.plan.controller_part_id,
        &resolver.plan.assignments,
        &resolver.plan.nets,
        &resolver.plan.diode_direction,
        &resolver.plan.instance_id,
        &resolver.plan.jumpers,
        &config.map(|config| &config.jumper_states),
    ));
    resolver.plan
}
