//! `ceoloide/utility_router`: tracks and vias from a compact route string.
//!
//! Ported from `utility_router.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2025 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Author: @yanshay + @ceoloide improvements
//!
//! Routes are strings of `f`/`b` (set the layer), `(x,y)` positions, `v` (via and
//! switch layer) and `x` or `|` (lift the pen). Global nets (`<name>`) were never
//! supported. A position that is not valid JSON is an error; the source's own
//! "not a number" check could never fire, so unparsable numbers print as `NaN`.
use serde_json::Value;

use crate::Result;
use crate::context::RenderContext;
use crate::error::GeneratorError;
use crate::number::js_to_number;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::SexprWriter;
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    net("net", ""),
    num("width", 0.25),
    num("via_size", 0.6),
    num("via_drill", 0.3),
    bool("locked", false),
    arr("routes", "[]"),
    str("route", ""),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/utility_router",
    display_name: "utility router",
    kind: PartKind::Utility,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "MIT",
        author: "@yanshay + @ceoloide improvements",
    },
    body: crate::registry::Body::Text(body),
};

fn rejected(message: impl Into<String>) -> GeneratorError {
    GeneratorError::rejected(SPEC.source, None, message)
}

/// `(x y)`, `(x,y)` or `( x , y )` to numbers; missing numbers are NaN.
fn parse_position(text: &str) -> Result<[f64; 2]> {
    let mut json = String::with_capacity(text.len());
    let mut prev_comma = false;
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let ch = if c == ' ' { ',' } else { c };
        match ch {
            ',' if prev_comma => continue,
            '(' => {
                json.push('[');
                prev_comma = true;
                continue;
            }
            ',' if chars.get(i + 1) == Some(&')') => {}
            ')' => json.push(']'),
            other => json.push(other),
        }
        prev_comma = ch == ',';
    }
    let Value::Array(items) = serde_json::from_str::<Value>(&json)
        .map_err(|_| rejected(format!("Invalid position encountered: {json}")))?
    else {
        return Err(rejected(format!("Invalid position encountered: {json}")));
    };
    let num_at = |i: usize| match items.get(i) {
        Some(Value::Number(v)) => v.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => js_to_number(s),
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Null) => 0.0,
        _ => f64::NAN,
    };
    Ok([num_at(0), num_at(1)])
}

fn push_traces(w: &mut SexprWriter, p: &RenderContext<'_>, route: &str, net: u32) -> Result<()> {
    let chars: Vec<char> = route.chars().collect();
    let locked = Some(p.flag("locked"));
    let (width, via_size, via_drill) = (
        p.number("width"),
        p.number("via_size"),
        p.number("via_drill"),
    );
    let mut layer: Option<&str> = None;
    let mut start: Option<[f64; 2]> = None;
    let mut i = 0;
    while i < chars.len() {
        match chars[i].to_ascii_lowercase() {
            'f' => layer = Some("F.Cu"),
            'b' => layer = Some("B.Cu"),
            'v' => {
                let pos = start.ok_or_else(|| {
                    rejected("Can't place via when position is not set, use (x,y) to set position")
                })?;
                w.via(p, pos, [via_size, via_drill], locked, net);
                layer = match layer {
                    Some("F.Cu") => Some("B.Cu"),
                    Some("B.Cu") => Some("F.Cu"),
                    other => other,
                };
            }
            '(' => {
                let begin = i;
                while i + 1 < chars.len() && chars[i] != ')' {
                    i += 1;
                }
                let tuple: String = chars[begin..=i].iter().collect();
                let pos = parse_position(&tuple)?;
                if let Some(from) = start {
                    let l = layer.ok_or_else(|| rejected("Can't place segment before layer is set, use 'f' or 'b', to set starting layer"))?;
                    w.seg(p, from, pos, width, (l, locked), net);
                }
                start = Some(pos);
            }
            '<' => {
                return Err(rejected(format!(
                    "Global nets are not yet supported (character position {i}). See https://github.com/ergogen/ergogen/pull/109"
                )));
            }
            'x' | '|' => start = None,
            ' ' => {}
            _ => {
                return Err(rejected(format!(
                    "Unsupported character '{}' at position {i}.",
                    chars[i]
                )));
            }
        }
        i += 1;
    }
    Ok(())
}

fn body(p: &RenderContext<'_>) -> Result<String> {
    let net = p.net("net").index;
    let mut w = SexprWriter::kicad5(1024, 0.0);
    let route = p.text("route");
    if !route.is_empty() {
        push_traces(&mut w, p, route, net)?;
    }
    for entry in p.list("routes") {
        let Value::String(s) = entry else {
            return Err(GeneratorError::InvalidParameter {
                generator: SPEC.source.to_owned(),
                parameter: "routes".to_owned(),
                expected: "a list of text",
            });
        };
        push_traces(&mut w, p, s, net)?;
    }
    Ok(w.finish())
}
