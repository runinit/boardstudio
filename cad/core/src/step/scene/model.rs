use super::super::records::{SourceRecords, simple_record, source_records};
use std::collections::HashMap;
use step_p21::ast::{Exchange, Record};

// shortcut: refuse mapping nesting beyond 128 levels; use an iterative walk if real inputs need more.
pub(super) const MAX_MAPPING_DEPTH: usize = 128;

pub(in crate::step) struct Scene<'a> {
    pub(super) records: SourceRecords<'a>,
    pub(super) items: &'a HashMap<u64, Vec<u64>>,
    pub(super) units: &'a HashMap<u64, f64>,
    pub(super) solids: &'a [u64],
}

impl<'a> Scene<'a> {
    pub(in crate::step) fn new(
        exchange: &'a Exchange,
        items: &'a HashMap<u64, Vec<u64>>,
        units: &'a HashMap<u64, f64>,
        solids: &'a [u64],
    ) -> Self {
        let records = source_records(exchange);
        Self {
            records,
            items,
            units,
            solids,
        }
    }

    pub(super) fn simple(&self, id: u64) -> Result<&Record, String> {
        simple_record(&self.records, id)
    }
}
