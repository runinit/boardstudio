//! Lint over every registered generator's parameter declarations (generator-parameters
//! ticket 05, ADR-0003 and ADR-0009).
//!
//! The lint is a plain function over one `GeneratorSpec`, so the negative tests feed it
//! deliberately wrong declarations that no registry holds.
//!
//! Three rules (unique names, a default of the declared kind, `side` as text defaulting to `F`)
//! are also enforced when the registry is built, which stops the whole program. The lint repeats
//! them so one run reports every problem at once, and a test shows the registry refuses the same
//! declarations. The two rules only the lint holds are the name rule and the numeric-text rule.
//!
//! Names are snake_case, with two exemptions that follow from the declaration, not from a list:
//! a `net` parameter may be a pad or pin name in capitals (`GND`, `P21`, `BAT_P`), because the
//! saved key is the pad's own name; and a text parameter `<NET>_label` is the label of that
//! net's pin. Renaming either is out of scope (generator-parameters map). The number of
//! parameters each exemption covers is pinned, so a new one is a reviewed change.
use boardstudio_footprints::bundled;
use boardstudio_footprints::params::{DefaultValue, ParamKind, ParamSpec};
use boardstudio_footprints::registry::GeneratorSpec;

/// An exception to a rule: `(generator, parameter, reason)`.
type Exception = (&'static str, &'static str, &'static str);

/// String parameters declared for a numeric-looking default or a dimension name. Empty: the
/// audit of the bundled generators found none. Each entry needs a reason; a new numeric string is
/// a mistyped number unless the reason says why it is text.
const NUMERIC_STRING: &[Exception] = &[];

/// Dimension words that a string parameter must not end with: a length, angle or scale declared
/// as text is a mistyped number.
const DIMENSION_WORDS: &[&str] = &[
    "size",
    "drill",
    "width",
    "height",
    "diameter",
    "radius",
    "thickness",
    "clearance",
    "offset",
    "scale",
    "rotation",
    "angle",
    "gap",
    "length",
    "spacing",
];

#[derive(Debug, PartialEq)]
enum Problem {
    DuplicateName(String),
    /// Not snake_case, and not a pad name on a `net` or a label of one.
    BadName(String),
    /// The default is missing or not accepted by the declared kind.
    DefaultRejected {
        parameter: String,
        kind: ParamKind,
    },
    /// A string declared for a number: its default reads as a number, or its name is a dimension.
    NumericString(String),
    /// `side` is missing, or is not a string whose default is `F`.
    SideNotFront,
}

/// How a parameter name is accepted.
#[derive(Debug, PartialEq)]
enum NameClass {
    Snake,
    /// A `net` parameter named for its pad or pin, in capitals.
    PadName,
    /// A text parameter `<NET>_label`, the label of a declared net's pin.
    PinLabel,
    Bad,
}

fn name_class(spec: &GeneratorSpec, param: &ParamSpec) -> NameClass {
    if is_snake_case(param.name) {
        return NameClass::Snake;
    }
    match param.kind {
        ParamKind::Net if is_pad_name(param.name) => NameClass::PadName,
        ParamKind::String => match param.name.strip_suffix("_label") {
            Some(stem)
                if spec.parameters.iter().any(|other| {
                    other.name == stem && other.kind == ParamKind::Net && is_pad_name(other.name)
                }) =>
            {
                NameClass::PinLabel
            }
            _ => NameClass::Bad,
        },
        _ => NameClass::Bad,
    }
}

/// Every problem of one declaration, before the exception list applies.
fn raw_problems(spec: &GeneratorSpec) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for param in spec.parameters {
        if seen.contains(&param.name) {
            problems.push(Problem::DuplicateName(param.name.into()));
        }
        seen.push(param.name);
        if name_class(spec, param) == NameClass::Bad {
            problems.push(Problem::BadName(param.name.into()));
        }
        if !default_fits(param) {
            problems.push(Problem::DefaultRejected {
                parameter: param.name.into(),
                kind: param.kind,
            });
        }
        if param.kind == ParamKind::String
            && (numeric_default(param.default) || dimension_name(param.name))
        {
            problems.push(Problem::NumericString(param.name.into()));
        }
    }
    let side_is_front = spec
        .parameters
        .iter()
        .find(|param| param.name == "side")
        .is_some_and(|param| {
            param.kind == ParamKind::String && param.default == DefaultValue::Str("F")
        });
    if !side_is_front {
        problems.push(Problem::SideNotFront);
    }
    problems
}

/// The problems of one declaration that the numeric-text exceptions do not cover.
fn lint(spec: &GeneratorSpec) -> Vec<Problem> {
    raw_problems(spec)
        .into_iter()
        .filter(|problem| match problem {
            Problem::NumericString(parameter) => NUMERIC_STRING
                .iter()
                .all(|(source, name, _)| !(*source == spec.source && name == parameter)),
            _ => true,
        })
        .collect()
}

/// Lowercase ASCII letters, digits and single underscores, starting with a letter.
fn is_snake_case(name: &str) -> bool {
    matches!(name.chars().next(), Some('a'..='z'))
        && !name.contains("__")
        && !name.ends_with('_')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Capital letters, digits and single underscores, starting with a capital: `GND`, `P21`, `BAT_P`.
fn is_pad_name(name: &str) -> bool {
    matches!(name.chars().next(), Some('A'..='Z'))
        && !name.contains("__")
        && !name.ends_with('_')
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Whether the default is present and of the declared kind. A net needs no default, or text.
fn default_fits(param: &ParamSpec) -> bool {
    match (param.kind, param.default.to_value()) {
        (ParamKind::Net, None) => true,
        (kind, Some(value)) => kind.accepts(&value),
        (_, None) => false,
    }
}

fn numeric_default(default: DefaultValue) -> bool {
    match default {
        DefaultValue::Str(text) => text
            .trim()
            .parse::<f64>()
            .is_ok_and(|number| number.is_finite()),
        _ => false,
    }
}

fn dimension_name(name: &str) -> bool {
    DIMENSION_WORDS.iter().any(|word| {
        name == *word
            || name
                .strip_suffix(word)
                .is_some_and(|rest| rest.ends_with('_'))
    })
}

#[test]
fn every_registered_generator_passes_the_parameter_lint() {
    let specs = bundled().specs();
    assert!(!specs.is_empty(), "the registry holds no generator");
    let mut failures = Vec::new();
    for spec in specs {
        for problem in lint(spec) {
            failures.push(format!("{}: {problem:?}", spec.source));
        }
    }
    assert!(
        failures.is_empty(),
        "{} problems:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
