use super::super::records::{SourceRecords, simple_record};
use std::collections::HashMap;
use step_p21::ast::Record;

// shortcut: refuse mapping nesting beyond 128 levels; use an iterative walk if real inputs need more.
pub(super) const MAX_MAPPING_DEPTH: usize = 128;

pub(in crate::step) struct Scene<'a> {
    pub(in crate::step) records: &'a SourceRecords<'a>,
    pub(in crate::step) items: &'a HashMap<u64, Vec<u64>>,
    pub(in crate::step) units: &'a HashMap<u64, f64>,
    pub(in crate::step) solids: &'a [u64],
}

impl<'a> Scene<'a> {
    pub(super) fn simple(&self, id: u64) -> Result<&Record, String> {
        simple_record(self.records, id)
    }
}
