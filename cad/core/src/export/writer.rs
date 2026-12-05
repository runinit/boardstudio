use std::fmt::{self, Display, Write};

// A fixed timestamp keeps identical geometry and product identities byte-for-byte reproducible.
pub(super) const PREAMBLE: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('BoardStudio exact geometry'), '2;1');
FILE_NAME('', '1970-01-01T00:00:00', (''), (''), 'BoardStudio', 'BoardStudio', '');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
#1 = APPLICATION_CONTEXT('core data for automotive mechanical design processes');
#2 = (GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#6)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#3, #4, #5)) REPRESENTATION_CONTEXT('', '3D'));
#3 = (LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#4 = (NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#5 = (NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());
#6 = UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6), #3, 'distance_accuracy_value', '');
#7 = APPLICATION_PROTOCOL_DEFINITION('international standard', 'automotive_design', 2000, #1);
#8 = PRODUCT_CONTEXT('', #1, 'mechanical');
#9 = PRODUCT_DEFINITION_CONTEXT('part definition', #1, 'design');
";

pub(super) type StepResult<T> = Result<T, &'static str>;

pub(super) struct Writer {
    pub(super) text: String,
    pub(super) next: usize,
}

impl Writer {
    pub(super) fn entity(&mut self, record: fmt::Arguments<'_>) -> Ref {
        let id = self.next;
        self.next += 1;
        // String writes are infallible for these validated record formatters.
        self.text.push('#');
        let _ = write!(self.text, "{id}");
        self.text.push_str(" = ");
        let _ = self.text.write_fmt(record);
        self.text.push_str(";\n");
        Ref(id)
    }

    pub(super) fn product(&mut self, id: &str, name: &str) -> (Ref, Ref) {
        let id = step_string(id);
        let name = step_string(name);
        let product = self.entity(format_args!("PRODUCT('{id}', '{name}', '', (#8))"));
        let formation = self.entity(format_args!(
            "PRODUCT_DEFINITION_FORMATION('', '', {product})"
        ));
        let definition = self.entity(format_args!(
            "PRODUCT_DEFINITION('design', '', {formation}, #9)"
        ));
        let shape = self.entity(format_args!(
            "PRODUCT_DEFINITION_SHAPE('', '', {definition})"
        ));
        (definition, shape)
    }
}

pub(super) fn logical(value: bool) -> &'static str {
    if value { ".T." } else { ".F." }
}

#[derive(Clone, Copy)]
pub(super) struct Ref(pub(super) usize);

impl Display for Ref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("#")?;
        Display::fmt(&self.0, f)
    }
}

pub(super) struct List<'a, T>(pub(super) &'a [T]);

impl<T: Display> Display for List<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(")?;
        for (index, item) in self.0.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            item.fmt(f)?;
        }
        f.write_str(")")
    }
}

// Part 21 string escaping preserves caller identity in the product records.
pub(super) fn step_string(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\'' => encoded.push_str("''"),
            '\\' => encoded.push_str("\\\\"),
            ' '..='~' => encoded.push(c),
            _ if c.is_ascii() => {
                let _ = write!(encoded, "\\X\\{:02X}", c as u32);
            }
            _ => {
                let _ = write!(encoded, "\\X4\\{:08X}\\X0\\", c as u32);
            }
        }
    }
    encoded
}
