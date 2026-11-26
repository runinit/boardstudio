//! One reviewed circuit plan feeds the inspector, PCB handoff and firmware.
use crate::hash::sha256_hex;
use crate::model::*;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub use boardstudio_model::electrical::*;
fn diagnostic(
    items: &mut Vec<ElectricalDiagnostic>,
    code: &str,
    message: impl Into<String>,
    key: Option<&str>,
) {
    items.push(ElectricalDiagnostic {
        code: code.into(),
        severity: "error".into(),
        message: message.into(),
        key_id: key.map(str::to_string),
    });
}
fn definition<'a>(doc: &'a ProjectDoc, part: &Part) -> Option<&'a PartDefinition> {
    doc.definitions
        .iter()
        .find(|item| item.id == part.definition_id)
}
fn pins(definition: &PartDefinition, terminal: &str, part: &str) -> Vec<Pin> {
    let ids = definition
        .terminals
        .get(terminal)
        .cloned()
        .unwrap_or_else(|| {
            definition
                .pads
                .iter()
                .filter(|pad| pad.id == terminal)
                .map(|pad| pad.id.clone())
                .collect()
        });
    ids.into_iter()
        .filter(|id| {
            definition
                .pads
                .iter()
                .any(|pad| pad.id == *id && (pad.plated != Some(false) || pad.drill.is_none()))
        })
        .map(|pad_id| Pin {
            part_id: part.into(),
            pad_id,
        })
        .collect()
}
fn terminal(definition: &PartDefinition, row: bool) -> &str {
    if let Some(press) = definition
        .input_profile
        .as_ref()
        .and_then(|p| p.press.as_ref())
    {
        return if row { &press.row } else { &press.column };
    }
    definition
        .matrix_terminals
        .as_ref()
        .map(|terminals| {
            if row {
                terminals.row.as_str()
            } else {
                terminals.column.as_str()
            }
        })
        .unwrap_or(if row { "one" } else { "two" })
}
fn diode_terminals(definition: &PartDefinition) -> Option<(&str, &str)> {
    // Only known semantic terminals qualify; pad numbers never establish polarity.
    for (anode, cathode) in [("anode", "cathode"), ("A", "K"), ("from", "to")] {
        let known_source = definition
            .generator
            .as_ref()
            .is_some_and(|generator| generator.source == "ceoloide/diode_tht_sod123");
        if anode == "from" && !known_source {
            continue;
        }
        if !pins(definition, anode, "").is_empty() && !pins(definition, cathode, "").is_empty() {
            return Some((anode, cathode));
        }
    }
    None
}
fn add_net(nets: &mut BTreeMap<String, Net>, prefix: &str, suffix: &str, pins: Vec<Pin>) {
    let id = format!("{prefix}{suffix}");
    nets.entry(id.clone())
        .or_insert_with(|| Net {
            id,
            name: suffix.replace('/', "_").to_uppercase(),
            pins: vec![],
        })
        .pins
        .extend(pins);
}
fn signature<T: Serialize>(value: &T) -> String {
    sha256_hex(&serde_json::to_vec(value).unwrap_or_default())
}

struct MatrixKey<'a> {
    part: &'a Part,
    definition: &'a PartDefinition,
    matrix: &'a Matrix,
    diode: Option<(&'a Part, &'a PartDefinition)>,
}

/// Discover the logical key population before any pin allocation occurs.
/// Keeping this separate makes the electrical planner operate on one stable,
/// board-scoped view of the layout.
fn discover_keys<'a>(
    doc: &'a ProjectDoc,
    board: &Board,
    mode: ElectricalMode,
    diagnostics: &mut Vec<ElectricalDiagnostic>,
) -> Vec<MatrixKey<'a>> {
    let mut keys = vec![];
    for matrix in &doc.matrices {
        if matrix.board_id.as_ref().is_some_and(|id| id != &board.id) {
            continue;
        }
        let prefix = format!("matrix/{}/", matrix.id);
        let mut members = BTreeMap::new();
        for row in 0..matrix.rows {
            for column in 0..matrix.columns {
                if matrix
                    .cells
                    .iter()
                    .any(|cell| cell.row == row && cell.column == column && !cell.enabled)
                {
                    continue;
                }
                members.insert((row, column), format!("{prefix}r{row}c{column}"));
            }
        }
        for column in 0..matrix.columns {
            for row in 0..matrix.rows {
                let Some(id) = members.get(&(row, column)) else {
                    continue;
                };
                let Some(part) = doc
                    .parts
                    .iter()
                    .find(|part| part.id == *id && board.part_ids.contains(&part.id))
                else {
                    continue;
                };
                let Some(definition) = definition(doc, part) else {
                    continue;
                };
                if crate::inputs::profile(definition).press.is_some()
                    && crate::inputs::scan_mode(doc, part) != crate::inputs::PressScanMode::Matrix
                {
                    continue;
                }
                let companions = doc
                    .parts
                    .iter()
                    .filter(|candidate| {
                        candidate.id.starts_with(&format!("{id}/"))
                            && board.part_ids.contains(&candidate.id)
                    })
                    .filter_map(|candidate| {
                        let definition = doc
                            .definitions
                            .iter()
                            .find(|definition| definition.id == candidate.definition_id)?;
                        diode_terminals(definition).map(|_| (candidate, definition))
                    })
                    .collect::<Vec<_>>();
                if mode == ElectricalMode::Matrix && companions.len() != 1 {
                    diagnostic(
                        diagnostics,
                        "matrix-diode-required",
                        format!(
                            "{} needs exactly one diode with known polarity",
                            part.reference
                        ),
                        Some(id),
                    );
                }
                if pins(definition, terminal(definition, true), id).is_empty()
                    || pins(definition, terminal(definition, false), id).is_empty()
                {
                    diagnostic(
                        diagnostics,
                        "switch-terminals-missing",
                        format!("{} needs two named switch terminals", part.reference),
                        Some(id),
                    );
                }
                keys.push(MatrixKey {
                    part,
                    definition,
                    matrix,
                    diode: companions.first().copied(),
                });
            }
        }
    }
    keys
}

fn allocate_pins<'a>(
    functions: &[String],
    capabilities: &[&'a crate::electrical_profiles::PinCapability],
    locks: &BTreeMap<String, String>,
    baseline: Option<&ElectricalHandoffBaseline>,
    previous: &BTreeMap<String, String>,
    diagnostics: &mut Vec<ElectricalDiagnostic>,
) -> (
    BTreeMap<String, &'a crate::electrical_profiles::PinCapability>,
    BTreeSet<&'a str>,
) {
    let mut allocated = BTreeMap::new();
    let mut used = BTreeSet::new();
    for function in functions {
        if let (Some(lock), Some(protected)) = (
            locks.get(function),
            baseline.and_then(|item| item.assignments.get(function)),
        ) {
            let requested = capabilities
                .iter()
                .find(|pin| pin.terminal == lock || pin.firmware_gpio == lock);
            if !requested
                .is_some_and(|pin| pin.terminal == protected || pin.firmware_gpio == protected)
            {
                diagnostic(
                    diagnostics,
                    "protected-pin-change",
                    format!(
                        "{function} was handed off on {protected}; review a remap before changing it"
                    ),
                    None,
                );
            }
        }
        let pinned = locks
            .get(function)
            .or_else(|| baseline.and_then(|item| item.assignments.get(function)));
        if let Some(value) = pinned {
            match capabilities
                .iter()
                .find(|pin| pin.terminal == value || pin.firmware_gpio == value)
                .copied()
            {
                Some(pin) if used.insert(pin.firmware_gpio) => {
                    allocated.insert(function.clone(), pin);
                }
                Some(_) => diagnostic(
                    diagnostics,
                    "conflicting-lock",
                    format!("{function} conflicts with another assignment to {value}"),
                    None,
                ),
                None => diagnostic(
                    diagnostics,
                    "unavailable-locked-pin",
                    format!(
                        "{function} requires {value}; review the pin assignment before changing it"
                    ),
                    None,
                ),
            }
        }
    }
    for function in functions {
        if allocated.contains_key(function)
            || locks.contains_key(function)
            || baseline.is_some_and(|item| item.assignments.contains_key(function))
        {
            continue;
        }
        if let Some(previous_pin) = previous.get(function)
            && let Some(pin) = capabilities
                .iter()
                .find(|pin| pin.terminal == previous_pin && !used.contains(pin.firmware_gpio))
                .copied()
        {
            used.insert(pin.firmware_gpio);
            allocated.insert(function.clone(), pin);
        }
    }
    for function in functions {
        if allocated.contains_key(function)
            || locks.contains_key(function)
            || baseline.is_some_and(|item| item.assignments.contains_key(function))
        {
            continue;
        }
        if let Some(pin) = capabilities
            .iter()
            .find(|pin| !used.contains(pin.firmware_gpio))
            .copied()
        {
            used.insert(pin.firmware_gpio);
            allocated.insert(function.clone(), pin);
        } else {
            diagnostic(
                diagnostics,
                "insufficient-controller-pins",
                format!(
                    "No available GPIO for {function}. Choose a larger controller or change wiring mode explicitly."
                ),
                None,
            );
        }
    }
    (allocated, used)
}

fn finalize_nets(
    mut nets: BTreeMap<String, Net>,
    prefix: &str,
    manual_nets: &[Net],
    diagnostics: &mut Vec<ElectricalDiagnostic>,
) -> Vec<Net> {
    for net in nets.values_mut() {
        net.pins
            .sort_unstable_by(|a, b| (&a.part_id, &a.pad_id).cmp(&(&b.part_id, &b.pad_id)));
        net.pins.dedup();
        for pin in &net.pins {
            if let Some(manual) = manual_nets
                .iter()
                .find(|other| !other.id.starts_with(prefix) && other.pins.contains(pin))
            {
                diagnostic(
                    diagnostics,
                    "manual-net-conflict",
                    format!(
                        "{} already belongs to manual net {}; review it before automatic wiring",
                        pin.part_id, manual.name
                    ),
                    Some(&pin.part_id),
                );
            }
        }
    }
    nets.into_values()
        .filter(|net| !net.pins.is_empty())
        .collect()
}

fn resolve_jumpers(
    doc: &ProjectDoc,
    board: &Board,
    config: Option<&ElectricalBoardConfiguration>,
    instance: Option<&PhysicalBoardInstance>,
    controller_id: Option<&String>,
    diagnostics: &mut Vec<ElectricalDiagnostic>,
) -> (
    Vec<crate::electrical_jumpers::JumperRecipe>,
    BTreeMap<String, String>,
) {
    let mut recipes = vec![];
    let mut aliases = BTreeMap::new();
    for part in doc
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
    {
        let Some(definition) = definition(doc, part) else {
            continue;
        };
        let mut populated = part.clone();
        if instance.is_some_and(|item| item.flipped) {
            populated.side = if part.side == Side::Front {
                Side::Back
            } else {
                Side::Front
            };
            populated
                .generator_parameters
                .get_or_insert_with(Default::default)
                .insert(
                    "side".into(),
                    serde_json::json!(if populated.side == Side::Front {
                        "F"
                    } else {
                        "B"
                    }),
                );
        }
        if let Some(recipe) = crate::electrical_jumpers::describe(&populated, definition) {
            diagnostics.extend(recipe.diagnostics.iter().map(|item| ElectricalDiagnostic {
                code: item.code.clone(),
                severity: item.severity.clone(),
                message: format!("{}: {}", part.reference, item.message),
                key_id: Some(part.id.clone()),
            }));
            if controller_id == Some(&part.id) {
                aliases.extend(recipe.terminal_aliases.clone());
            }
            if let Some(config) = config {
                for site in &recipe.sites {
                    if let Some(state) = config.jumper_states.get(&site.id)
                        && (*state == crate::electrical_profiles::JumperState::Bridged)
                            != site.close
                    {
                        diagnostic(
                            diagnostics,
                            "jumper-state-conflict",
                            format!(
                                "{}: jumper {} disagrees with the selected population face",
                                part.reference, site.id
                            ),
                            Some(&part.id),
                        );
                    }
                }
            }
            recipes.push(recipe);
        } else if part.generator_flag(definition, "reversible", false)
            && definition
                .generator
                .as_ref()
                .is_some_and(|generator| generator.source.contains("nice_view"))
        {
            diagnostic(
                diagnostics,
                "jumper-profile-required",
                format!("{} needs a reviewed jumper recipe", part.reference),
                Some(&part.id),
            );
        }
    }
    (recipes, aliases)
}

fn required_signals<'a>(
    peripherals: &[crate::electrical_peripherals::PeripheralRequirement],
    mode: ElectricalMode,
    rows: usize,
    columns: usize,
    keys: impl Iterator<Item = &'a MatrixKey<'a>>,
) -> Vec<String> {
    let mut functions = peripherals
        .iter()
        .flat_map(|peripheral| {
            peripheral
                .gpio_terminals
                .iter()
                .map(|(_, function)| function.clone())
        })
        .collect::<BTreeSet<_>>();
    if mode == ElectricalMode::Matrix {
        functions.extend((0..rows).map(|row| format!("row/{row}")));
        functions.extend((0..columns).map(|column| format!("column/{column}")));
    } else {
        functions.extend(keys.map(|key| key.part.id.clone()));
    }
    functions.into_iter().collect()
}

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

pub fn materialize(document: &mut ProjectDoc, plan: &ElectricalPlan) -> Result<(), String> {
    materialize_reviewed(document, plan, false)
}

pub fn materialize_reviewed(
    document: &mut ProjectDoc,
    plan: &ElectricalPlan,
    draft: bool,
) -> Result<(), String> {
    if plan.revision != document.revision {
        return Err("Wiring plan is stale; resolve the current board".into());
    }
    if plan.diagnostics.iter().any(|item| {
        item.severity == "error"
            && (!draft
                || matches!(
                    item.code.as_str(),
                    "manual-net-conflict"
                        | "conflicting-lock"
                        | "unavailable-locked-pin"
                        | "protected-pin-change"
                ))
    }) {
        return Err("Resolve wiring findings before applying the plan".into());
    }
    let board_id = plan
        .board_id
        .as_ref()
        .ok_or("Wiring plan has no PCB design")?;
    let board = document
        .boards
        .iter()
        .find(|board| board.id == *board_id)
        .ok_or("PCB design is missing")?;
    for net in &plan.nets {
        for pin in &net.pins {
            if !board.part_ids.contains(&pin.part_id)
                || !document
                    .parts
                    .iter()
                    .find(|part| part.id == pin.part_id)
                    .and_then(|part| definition(document, part))
                    .is_some_and(|definition| {
                        definition.pads.iter().any(|pad| {
                            pad.id == pin.pad_id
                                && (pad.plated != Some(false) || pad.drill.is_none())
                        })
                    })
            {
                return Err(format!(
                    "Wiring contains a missing or non-electrical pad: {}/{}",
                    pin.part_id, pin.pad_id
                ));
            }
        }
    }
    let prefix = format!("generated/electrical/{board_id}/");
    let removed = document
        .nets
        .iter()
        .filter(|net| net.id.starts_with(&prefix))
        .map(|net| net.id.clone())
        .collect::<BTreeSet<_>>();
    document.nets.retain(|net| !removed.contains(&net.id));
    for board in &mut document.boards {
        board.net_ids.retain(|id| !removed.contains(id));
    }
    document.nets.extend(plan.nets.clone());
    // Keep generated silkscreen in sync with the applied terminal nets.
    let board_index = document
        .boards
        .iter()
        .position(|board| board.id == *board_id)
        .ok_or("PCB design is missing")?;
    let board_parts = document.boards[board_index]
        .part_ids
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    sync_terminal_parameters_for_parts(document, &board_parts);

    document.boards[board_index]
        .net_ids
        .extend(plan.nets.iter().map(|net| net.id.clone()));
    let hardware = document.hardware.get_or_insert_with(Default::default);
    let entry = hardware.board_mut_or_insert(board_id);
    entry.assignments = handoff_assignments(plan);
    if plan.mode == ElectricalMode::Direct {
        entry.assignments.extend(
            plan.assignments
                .iter()
                .map(|assignment| (assignment.key_id.clone(), assignment.column_pin.clone())),
        );
    } else {
        entry.assignments.extend(
            plan.row_pins
                .iter()
                .enumerate()
                .map(|(i, pin)| (format!("row/{i}"), pin.clone()))
                .chain(
                    plan.column_pins
                        .iter()
                        .enumerate()
                        .map(|(i, pin)| (format!("column/{i}"), pin.clone())),
                ),
        );
    }
    entry.mode = plan.mode;
    entry.controller_part_id = plan.controller_part_id.clone();
    Ok(())
}

/// Synchronize generated terminal labels from existing nets for selected parts.
pub fn sync_terminal_parameters_for_parts(document: &mut ProjectDoc, part_ids: &BTreeSet<String>) {
    let ProjectDoc {
        parts,
        definitions,
        nets,
        ..
    } = document;
    for part in parts.iter_mut().filter(|part| part_ids.contains(&part.id)) {
        let Some(definition) = definitions.iter().find(|definition| {
            definition.id == part.definition_id && definition.generator.is_some()
        }) else {
            continue;
        };
        for (terminal, pads) in &definition.terminals {
            let net = nets.iter().find(|net| {
                net.pins
                    .iter()
                    .any(|pin| pin.part_id == part.id && pads.contains(&pin.pad_id))
            });
            let parameters = part
                .generator_parameters
                .get_or_insert_with(Default::default);
            if let Some(net) = net {
                parameters.insert(terminal.clone(), serde_json::json!(net.name));
            } else {
                parameters.remove(terminal);
            }
        }
    }
}

pub fn handoff_assignments(plan: &ElectricalPlan) -> BTreeMap<String, String> {
    // Protect fabricated signal assignments. A reversible population can map
    // those signals to different module GPIOs without changing the PCB copper.
    let mut pins = plan
        .peripheral_terminals
        .iter()
        .map(|(function, terminal)| {
            let canonical = plan
                .module_aliases
                .iter()
                .find(|(_, module)| *module == terminal)
                .map(|(source, _)| source)
                .unwrap_or(terminal);
            (function.clone(), canonical.clone())
        })
        .collect::<BTreeMap<_, _>>();
    if plan.mode == ElectricalMode::Direct {
        pins.extend(
            plan.assignments
                .iter()
                .filter(|assignment| !assignment.column_pin.is_empty())
                .map(|assignment| (assignment.key_id.clone(), assignment.column_pin.clone())),
        );
    } else {
        pins.extend(
            plan.row_pins
                .iter()
                .enumerate()
                .filter(|(_, pin)| !pin.is_empty())
                .map(|(i, pin)| (format!("row/{i}"), pin.clone()))
                .chain(
                    plan.column_pins
                        .iter()
                        .enumerate()
                        .filter(|(_, pin)| !pin.is_empty())
                        .map(|(i, pin)| (format!("column/{i}"), pin.clone())),
                ),
        );
    }
    pins
}

// A downloaded handoff is outside edit history. Undo cannot erase knowledge of it.
pub fn preserve_handoff(previous: &ProjectDoc, next: &mut ProjectDoc) {
    let Some(old) = &previous.hardware else {
        return;
    };
    for config in &old.boards {
        let Some(baseline) = &config.protected_handoff else {
            continue;
        };
        let hardware = next.hardware.get_or_insert_with(Default::default);
        hardware
            .board_mut_or_insert(&config.board_id)
            .protected_handoff = Some(baseline.clone());
    }
}
