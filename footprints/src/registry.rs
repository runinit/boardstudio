//! The generator registry and the provider operations over it.
use std::collections::BTreeMap;

use boardstudio_contracts::{MountingTabInterface, PortInterface, SocketLayout, TopInterface};
use serde_json::Value;

use crate::context::{NetRef, RenderContext, Resolved};
use crate::error::{GeneratorError, Result};
use crate::nets::NetIndexer;
use crate::params::{ParamKind, ParamSpec, ParameterProblem, ParameterSchema};
use crate::sexpr::{Expr, parse_forms};
use crate::types::{GeneratorRef, MatrixTerminals, PartKind, PartRef, Side};

/// The one generator version this build understands.
pub const GENERATOR_VERSION: &str = "bundled-1";

/// How a generator produces its forms: legacy KiCad text that is parsed back,
/// or an `Expr` tree built directly (see `crate::build`).
#[derive(Clone, Copy)]
pub enum Body {
    Text(fn(&RenderContext<'_>) -> Result<String>),
    Forms(fn(&RenderContext<'_>) -> Result<Vec<Expr>>),
}

/// Source licence and attribution, kept from the ported file's header.
#[derive(Clone, Copy, Debug)]
pub struct License {
    pub spdx: &'static str,
    pub author: &'static str,
}

/// Which parameters hold the keycap envelope (width, height).
#[derive(Clone, Copy, Debug)]
pub struct KeycapParameters {
    pub width: &'static str,
    pub height: &'static str,
}

/// Everything about one generator, declared where the generator is written.
pub struct GeneratorSpec {
    /// Stable source ID such as `ceoloide/switch_mx`.
    pub source: &'static str,
    pub display_name: &'static str,
    pub kind: PartKind,
    /// Net parameters that carry the matrix row and column.
    pub matrix_terminals: Option<(&'static str, &'static str)>,
    pub keycap_parameters: Option<KeycapParameters>,
    pub parameters: &'static [ParamSpec],
    pub license: License,
    pub body: Body,
}

impl GeneratorSpec {
    /// The bundled switches share a keycap schema and matrix nets. The EC11
    /// encoder exposes its momentary switch on S1/S2 instead.
    pub(crate) const fn bundled(
        source: &'static str,
        display_name: &'static str,
        kind: PartKind,
        parameters: &'static [ParamSpec],
        license: License,
        body: Body,
    ) -> Self {
        let matrix_terminals = match kind {
            PartKind::Switch => Some(("from", "to")),
            PartKind::Encoder => Some(("S1", "S2")),
            _ => None,
        };
        let keycap_parameters = match kind {
            PartKind::Switch => Some(KeycapParameters {
                width: "keycap_width",
                height: "keycap_height",
            }),
            _ => None,
        };
        Self {
            source,
            display_name,
            kind,
            matrix_terminals,
            keycap_parameters,
            parameters,
            license,
            body,
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct RegistryError(pub String);

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RegistryError {}

pub struct Registry {
    specs: Vec<&'static GeneratorSpec>,
}

impl Registry {
    /// Validates every declaration: unique sources, a `side` string parameter with
    /// default `F`, defaults that match their types, and consistent terminals.
    pub fn new(specs: &[&'static GeneratorSpec]) -> std::result::Result<Self, RegistryError> {
        let mut sorted = specs.to_vec();
        sorted.sort_by_key(|spec| spec.source);
        for pair in sorted.windows(2) {
            if pair[0].source == pair[1].source {
                return Err(RegistryError(format!(
                    "duplicate generator {}",
                    pair[0].source
                )));
            }
        }
        for spec in &sorted {
            validate(spec).map_err(|reason| RegistryError(format!("{}: {reason}", spec.source)))?;
        }
        Ok(Self { specs: sorted })
    }

    pub fn get(&self, source: &str) -> Option<&'static GeneratorSpec> {
        self.specs
            .binary_search_by_key(&source, |spec| spec.source)
            .ok()
            .map(|index| self.specs[index])
    }

    pub fn contains(&self, source: &str) -> bool {
        self.get(source).is_some()
    }

    /// Specs in source order.
    pub fn specs(&self) -> &[&'static GeneratorSpec] {
        &self.specs
    }

    fn spec(&self, source: &str) -> Result<&'static GeneratorSpec> {
        self.get(source)
            .ok_or_else(|| GeneratorError::UnknownGenerator {
                source: source.to_owned(),
            })
    }

    /// The parameter schema in declaration order.
    pub fn parameters(&self, source: &str) -> Result<Vec<ParameterSchema>> {
        Ok(self
            .spec(source)?
            .parameters
            .iter()
            .map(|param| ParameterSchema {
                name: param.name.to_owned(),
                kind: param.kind,
                value: param.default.to_value(),
            })
            .collect())
    }

    /// Checks one map of saved parameters against a generator's declared schema, in name
    /// order, with the same rule render applies: a null value is absent, and any other value
    /// must be accepted by its declared kind. Names the generator does not declare are
    /// reported too, because render ignores them.
    pub fn check_parameters(
        &self,
        source: &str,
        parameters: &BTreeMap<String, Value>,
    ) -> Result<Vec<ParameterProblem>> {
        let spec = self.spec(source)?;
        let mut problems = Vec::new();
        for (name, value) in parameters {
            if value.is_null() {
                continue;
            }
            match spec.parameters.iter().find(|param| param.name == name) {
                None => problems.push(ParameterProblem::Undeclared {
                    parameter: name.clone(),
                    found: value.clone(),
                }),
                Some(param) if !param.kind.accepts(value) => {
                    problems.push(ParameterProblem::WrongType {
                        parameter: name.clone(),
                        expected: param.kind,
                        found: value.clone(),
                    });
                }
                Some(_) => {}
            }
        }
        Ok(problems)
    }

    /// Render a definition (and optionally a placed part) to KiCad forms.
    ///
    /// Parameters merge definition then part; `null` and missing values fall back
    /// to the declared default; a value of the wrong type is an error. Net
    /// parameters resolve eagerly in declaration order so net indices are
    /// allocated in a stable order.
    pub fn render(
        &self,
        definition_id: &str,
        generator: &GeneratorRef,
        part: Option<&PartRef>,
        nets: &mut dyn NetIndexer,
    ) -> Result<Vec<Expr>> {
        let spec = self.spec(&generator.source)?;
        if generator.version != GENERATOR_VERSION {
            return Err(GeneratorError::UnsupportedVersion {
                version: generator.version.clone(),
            });
        }
        let mut inputs: BTreeMap<&str, &Value> = generator
            .parameters
            .iter()
            .map(|(key, value)| (key.as_str(), value))
            .collect();
        if let Some(saved) = part.and_then(|part| part.generator_parameters.as_ref()) {
            inputs.extend(saved.iter().map(|(key, value)| (key.as_str(), value)));
        }
        let mut values = Vec::with_capacity(spec.parameters.len());
        for param in spec.parameters {
            let supplied = inputs
                .get(param.name)
                .copied()
                .filter(|value| !value.is_null());
            let value = match supplied {
                Some(value) if param.kind.accepts(value) => Some(value.clone()),
                Some(_) => {
                    return Err(GeneratorError::InvalidParameter {
                        generator: spec.source.to_owned(),
                        parameter: param.name.to_owned(),
                        expected: param.kind.describe(),
                    });
                }
                None => param.default.to_value(),
            };
            let resolved = if param.kind == ParamKind::Net {
                let name = match value {
                    Some(Value::String(name)) => name,
                    _ => String::new(),
                };
                let index = if name.is_empty() {
                    0
                } else {
                    nets.index(&name)?
                };
                Resolved::Net(NetRef { name, index })
            } else {
                Resolved::Value(value.unwrap_or(Value::Null))
            };
            values.push((param.name, resolved));
        }
        let (reference, at, rotation, mirrored) = match part {
            Some(part) => (
                part.reference.clone(),
                part.pose.at,
                part.pose.rotation,
                part.side == Side::Back,
            ),
            None => (
                "REF**".to_owned(),
                crate::types::Vec2 { x: 0.0, y: 0.0 },
                0.0,
                false,
            ),
        };
        let context = RenderContext {
            generator: spec.source,
            values,
            nets: std::cell::RefCell::new(nets),
            local_id: part
                .map_or(definition_id, |part| part.id.as_str())
                .to_owned(),
            reference,
            at,
            rotation,
            mirrored,
            misuse: std::cell::RefCell::new(None),
        };
        let forms = match spec.body {
            Body::Text(body) => parse_forms(&body(&context)?)?,
            Body::Forms(body) => body(&context)?,
        };
        context.take_misuse()?;
        Ok(forms)
    }

    pub fn matrix_terminals(&self, source: &str) -> Result<Option<MatrixTerminals>> {
        Ok(self
            .spec(source)?
            .matrix_terminals
            .map(|(row, column)| MatrixTerminals {
                row: row.to_owned(),
                column: column.to_owned(),
            }))
    }
}

/// Declarative exterior-access port interfaces for one generator.
///
/// Each edge-access generator declares its `port_interfaces` function alongside
/// its `SPEC`; every other generator has none, so the other specs stay
/// untouched. `parameters` are the definition's saved generator parameters
/// (empty for catalogue defaults), which matter for param-shifted anchors such
/// as the staggered reversible TRRS barrel.
pub fn port_interfaces(source: &str, parameters: &BTreeMap<String, Value>) -> Vec<PortInterface> {
    match source {
        "ceoloide/mcu_nice_nano" => {
            crate::generators::ceoloide::mcu_nice_nano::port_interfaces(parameters)
        }
        "ceoloide/mcu_supermini_nrf52840" => {
            crate::generators::ceoloide::mcu_supermini_nrf52840::port_interfaces(parameters)
        }
        "ceoloide/mcu_promicro" => {
            crate::generators::ceoloide::mcu_promicro::port_interfaces(parameters)
        }
        "ceoloide/trrs_pj320a" => {
            crate::generators::ceoloide::trrs_pj320a::port_interfaces(parameters)
        }
        "ceoloide/power_switch_smd_side" => {
            crate::generators::ceoloide::power_switch_smd_side::port_interfaces(parameters)
        }
        "ceoloide/reset_switch_smd_side" => {
            crate::generators::ceoloide::reset_switch_smd_side::port_interfaces(parameters)
        }
        "infused-kim/switch_power" => {
            crate::generators::infused_kim::switch_power::port_interfaces(parameters)
        }
        "infused-kim/switch_reset" => {
            crate::generators::infused_kim::switch_reset::port_interfaces(parameters)
        }
        _ => Vec::new(),
    }
}

/// Declarative PCB gasket-tab interfaces for one generator.
///
/// Only `boardstudio/gasket_tab` declares one; every other generator has none.
pub fn mounting_tab_interfaces(
    source: &str,
    parameters: &BTreeMap<String, Value>,
) -> Vec<MountingTabInterface> {
    match source {
        "boardstudio/gasket_tab" => {
            crate::generators::boardstudio::gasket_tab::mounting_tab_interfaces(parameters)
        }
        _ => Vec::new(),
    }
}

/// Declarative top-face interfaces for displays and top-actuated switches.
pub fn top_interfaces(source: &str, parameters: &BTreeMap<String, Value>) -> Vec<TopInterface> {
    match source {
        "ceoloide/display_nice_view" | "infused-kim/nice_view" => {
            crate::generators::ceoloide::display_nice_view::top_interfaces(parameters)
        }
        "ceoloide/display_ssd1306" => {
            crate::generators::ceoloide::display_ssd1306::top_interfaces(parameters)
        }
        "ceoloide/reset_switch_tht_top" => {
            crate::generators::ceoloide::reset_switch_tht_top::top_interfaces(parameters)
        }
        _ => Vec::new(),
    }
}

/// Universal MCU mounting contact groups for one generator (Wave 1A A2).
///
/// Only the ProMicro-family MCU generators declare exact groups; every other
/// source returns `None` so imported/custom footprints fall through to
/// through-hole auto-grouping in `boardstudio-model`. `parameters` are the
/// merged definition + part generator parameters (empty for catalogue
/// defaults), which matter for `include_extra_pins` / reversible extras.
pub fn socket_layout(source: &str, parameters: &BTreeMap<String, Value>) -> Option<SocketLayout> {
    match source {
        "ceoloide/mcu_nice_nano" => {
            crate::generators::ceoloide::mcu_nice_nano::socket_layout(parameters)
        }
        "ceoloide/mcu_supermini_nrf52840" => {
            crate::generators::ceoloide::mcu_supermini_nrf52840::socket_layout(parameters)
        }
        "ceoloide/mcu_promicro" => {
            crate::generators::ceoloide::mcu_promicro::socket_layout(parameters)
        }
        _ => None,
    }
}

fn validate(spec: &GeneratorSpec) -> std::result::Result<(), String> {
    let mut seen = Vec::new();
    for param in spec.parameters {
        if seen.contains(&param.name) {
            return Err(format!("parameter {} is declared twice", param.name));
        }
        seen.push(param.name);
        match (param.kind, param.default.to_value()) {
            (ParamKind::Net, None) => {}
            (kind, Some(value)) if kind.accepts(&value) => {}
            (ParamKind::Net, Some(_)) => {
                return Err(format!("net {} needs a string default", param.name));
            }
            (_, None) => return Err(format!("parameter {} needs a default", param.name)),
            (_, Some(_)) => {
                return Err(format!("default of {} does not match its type", param.name));
            }
        }
    }
    let side = spec.parameters.iter().find(|param| param.name == "side");
    match side.map(|param| (param.kind, param.default.to_value())) {
        Some((ParamKind::String, Some(Value::String(value)))) if value == "F" => {}
        _ => {
            return Err("every generator declares a string `side` parameter with default F".into());
        }
    }
    let kind_of = |name: &str| {
        spec.parameters
            .iter()
            .find(|param| param.name == name)
            .map(|param| param.kind)
    };
    if let Some((row, column)) = spec.matrix_terminals {
        for name in [row, column] {
            if kind_of(name) != Some(ParamKind::Net) {
                return Err(format!("matrix terminal {name} is not a net parameter"));
            }
        }
    }
    if let Some(keycap) = spec.keycap_parameters {
        for name in [keycap.width, keycap.height] {
            if kind_of(name) != Some(ParamKind::Number) {
                return Err(format!("keycap parameter {name} is not a number parameter"));
            }
        }
    }
    Ok(())
}
