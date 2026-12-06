//! Inspect raw ZIP records before the library indexes (and deduplicates) names.
use std::collections::BTreeSet;

#[derive(Debug)]
pub(super) struct Entry {
    pub(super) name: String,
    pub(super) compressed_size: u64,
    pub(super) uncompressed_size: u64,
    pub(super) data_start: u64,
}

fn range(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8], String> {
    bytes
        .get(offset..offset.checked_add(length).ok_or("ZIP offset overflow")?)
        .ok_or_else(|| "Truncated ZIP record".into())
}
fn array<const N: usize>(bytes: &[u8], offset: usize) -> Result<[u8; N], String> {
    range(bytes, offset, N)?
        .try_into()
        .map_err(|_| "Truncated ZIP record".into())
}
fn word(bytes: &[u8], offset: usize) -> Result<u16, String> {
    Ok(u16::from_le_bytes(array(bytes, offset)?))
}
fn dword(bytes: &[u8], offset: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(array(bytes, offset)?))
}
fn qword(bytes: &[u8], offset: usize) -> Result<u64, String> {
    Ok(u64::from_le_bytes(array(bytes, offset)?))
}
fn index(value: u64) -> Result<usize, String> {
    usize::try_from(value).map_err(|_| "ZIP offset exceeds platform limits".into())
}
fn end(offset: usize, length: usize, limit: usize) -> Result<usize, String> {
    offset
        .checked_add(length)
        .filter(|end| *end <= limit)
        .ok_or_else(|| "ZIP record exceeds its bounds".into())
}

// Values in ZIP64 extras occur only for corresponding sentinel fields, in this order.
fn extended(extra: &[u8], mut fields: [Option<u64>; 4]) -> Result<[u64; 4], String> {
    let mut offset = 0;
    let mut seen_zip64 = false;
    while offset < extra.len() {
        let tag = word(extra, offset)?;
        let length = word(extra, offset + 2)? as usize;
        offset += 4;
        let payload = range(extra, offset, length)?;
        if tag == 1 {
            if seen_zip64 {
                return Err("Duplicate ZIP64 extra field".into());
            }
            let mut cursor = 0;
            for (position, field) in fields.iter_mut().enumerate() {
                if field.is_none() {
                    *field = Some(if position == 3 {
                        dword(payload, cursor)? as u64
                    } else {
                        qword(payload, cursor)?
                    });
                    cursor += if position == 3 { 4 } else { 8 };
                }
            }
            seen_zip64 = true;
        }
        offset += length;
    }
    match fields {
        [
            Some(uncompressed),
            Some(compressed),
            Some(local),
            Some(disk),
        ] => Ok([uncompressed, compressed, local, disk]),
        _ => Err("Missing ZIP64 extra field".into()),
    }
}

pub(super) fn inspect(bytes: &[u8], max_entries: usize) -> Result<Vec<Entry>, String> {
    let directory = resolve_directory(bytes, max_entries)?;
    let mut cursor = directory.start;
    let mut names = BTreeSet::new();
    let mut entries = Vec::with_capacity(directory.count);
    let mut spans = Vec::with_capacity(directory.count);
    for _ in 0..directory.count {
        let (entry, record_end) = parse_central_entry(bytes, cursor, directory.end, &mut names)?;
        let (data_start, entry_end) = validate_local_entry(bytes, &entry, directory.start)?;
        spans.push((entry.local, entry_end));
        entries.push(Entry {
            name: entry.name.to_owned(),
            compressed_size: entry.compressed,
            uncompressed_size: entry.uncompressed,
            data_start: data_start as u64,
        });
        cursor = record_end;
    }
    if cursor != directory.end {
        return Err("ZIP directory count or size mismatch".into());
    }
    validate_spans(&mut spans)?;
    Ok(entries)
}

struct Directory {
    start: usize,
    end: usize,
    count: usize,
}

fn resolve_directory(bytes: &[u8], max_entries: usize) -> Result<Directory, String> {
    if bytes.len() < 22 {
        return Err("ZIP end record not found".into());
    }
    let start = bytes.len().saturating_sub(22 + u16::MAX as usize);
    let eocd = (start..=bytes.len() - 22)
        .rev()
        .find(|&offset| {
            range(bytes, offset, 4).is_ok_and(|signature| signature == b"PK\x05\x06")
                && word(bytes, offset + 20)
                    .is_ok_and(|length| offset + 22 + length as usize == bytes.len())
        })
        .ok_or("ZIP end record not found")?;
    if word(bytes, eocd + 4)? != 0 || word(bytes, eocd + 6)? != 0 {
        return Err("Split ZIP archives are unsupported".into());
    }
    let disk_count = word(bytes, eocd + 8)? as u64;
    let count32 = word(bytes, eocd + 10)? as u64;
    let size32 = dword(bytes, eocd + 12)? as u64;
    let offset32 = dword(bytes, eocd + 16)? as u64;
    let required64 = disk_count == u16::MAX as u64
        || count32 == u16::MAX as u64
        || size32 == u32::MAX as u64
        || offset32 == u32::MAX as u64;
    let locator = eocd.checked_sub(20).filter(|&offset| {
        (required64 || offset32.checked_add(size32) != Some(eocd as u64))
            && range(bytes, offset, 4).is_ok_and(|signature| signature == b"PK\x06\x07")
    });
    let (count, directory_size, directory_offset, terminal_start) = if let Some(locator) = locator {
        if dword(bytes, locator + 4)? != 0 || dword(bytes, locator + 16)? != 1 {
            return Err("Split ZIP archives are unsupported".into());
        }
        let record = index(qword(bytes, locator + 8)?)?;
        if dword(bytes, record)? != 0x06064b50 {
            return Err("Invalid ZIP64 end record".into());
        }
        let size = index(qword(bytes, record + 4)?)?;
        if size < 44
            || end(
                record,
                size.checked_add(12).ok_or("ZIP64 size overflow")?,
                locator,
            )? != locator
        {
            return Err("Invalid ZIP64 end record bounds".into());
        }
        if dword(bytes, record + 16)? != 0 || dword(bytes, record + 20)? != 0 {
            return Err("Split ZIP archives are unsupported".into());
        }
        let count = qword(bytes, record + 32)?;
        let size = qword(bytes, record + 40)?;
        let offset = qword(bytes, record + 48)?;
        if qword(bytes, record + 24)? != count
            || (disk_count != u16::MAX as u64 && disk_count != count)
            || (count32 != u16::MAX as u64 && count32 != count)
            || (size32 != u32::MAX as u64 && size32 != size)
            || (offset32 != u32::MAX as u64 && offset32 != offset)
        {
            return Err("ZIP64 end records disagree".into());
        }
        (count, size, offset, record)
    } else {
        if required64 {
            return Err("ZIP64 locator missing".into());
        }
        if disk_count != count32 {
            return Err("ZIP entry counts disagree".into());
        }
        (count32, size32, offset32, eocd)
    };
    if count > max_entries as u64 {
        return Err("Project archive exceeds size limit".into());
    }
    let directory_start = index(directory_offset)?;
    let directory_end = end(directory_start, index(directory_size)?, terminal_start)?;
    if directory_end != terminal_start {
        return Err("ZIP central directory does not end at its end record".into());
    }
    Ok(Directory {
        start: directory_start,
        end: directory_end,
        count: count as usize,
    })
}

struct CentralEntry<'a> {
    name: &'a str,
    flags: u16,
    method: u16,
    crc: u32,
    compressed: u64,
    uncompressed: u64,
    local: usize,
}

fn parse_central_entry<'a>(
    bytes: &'a [u8],
    cursor: usize,
    directory_end: usize,
    names: &mut BTreeSet<&'a [u8]>,
) -> Result<(CentralEntry<'a>, usize), String> {
    end(cursor, 46, directory_end)?;
    if dword(bytes, cursor)? != 0x02014b50 {
        return Err("Invalid central directory record".into());
    }
    let flags = word(bytes, cursor + 8)?;
    let method = word(bytes, cursor + 10)?;
    if flags & !0x080e != 0 {
        return Err("Encrypted or unsupported ZIP flags".into());
    }
    if method != 0 && method != 8 {
        return Err("Unsupported ZIP compression method".into());
    }
    let crc = dword(bytes, cursor + 16)?;
    let compressed32 = dword(bytes, cursor + 20)?;
    let uncompressed32 = dword(bytes, cursor + 24)?;
    let name_length = word(bytes, cursor + 28)? as usize;
    let extra_length = word(bytes, cursor + 30)? as usize;
    let comment_length = word(bytes, cursor + 32)? as usize;
    let disk32 = word(bytes, cursor + 34)?;
    let local32 = dword(bytes, cursor + 42)?;
    let name_end = end(cursor + 46, name_length, directory_end)?;
    let extra_end = end(name_end, extra_length, directory_end)?;
    let record_end = end(extra_end, comment_length, directory_end)?;
    let raw_name = &bytes[cursor + 46..name_end];
    if !names.insert(raw_name) {
        return Err("Duplicate archive entry".into());
    }
    let name = std::str::from_utf8(raw_name).map_err(|_| "ZIP filename is not UTF-8")?;
    let [uncompressed, compressed, local, disk] = extended(
        &bytes[name_end..extra_end],
        [
            (uncompressed32 != u32::MAX).then_some(uncompressed32 as u64),
            (compressed32 != u32::MAX).then_some(compressed32 as u64),
            (local32 != u32::MAX).then_some(local32 as u64),
            (disk32 != u16::MAX).then_some(disk32 as u64),
        ],
    )?;
    let local = index(local)?;
    if disk != 0 {
        return Err("Split ZIP archives are unsupported".into());
    }
    if method == 0 && compressed != uncompressed {
        return Err("Stored ZIP sizes disagree".into());
    }
    let entry = CentralEntry {
        name,
        flags,
        method,
        crc,
        compressed,
        uncompressed,
        local,
    };
    Ok((entry, record_end))
}

fn validate_local_entry(
    bytes: &[u8],
    entry: &CentralEntry<'_>,
    directory_start: usize,
) -> Result<(usize, usize), String> {
    let local = entry.local;
    end(local, 30, directory_start)?;
    if dword(bytes, local)? != 0x04034b50 {
        return Err("Invalid local ZIP header".into());
    }
    if word(bytes, local + 6)? != entry.flags || word(bytes, local + 8)? != entry.method {
        return Err("Local ZIP flags or method disagree".into());
    }
    let local_name_end = end(
        local + 30,
        word(bytes, local + 26)? as usize,
        directory_start,
    )?;
    let data_start = end(
        local_name_end,
        word(bytes, local + 28)? as usize,
        directory_start,
    )?;
    if &bytes[local + 30..local_name_end] != entry.name.as_bytes() {
        return Err("Local and central ZIP names disagree".into());
    }
    let local_compressed = dword(bytes, local + 18)?;
    let local_uncompressed = dword(bytes, local + 22)?;
    let [local_uncompressed, local_compressed, ..] = extended(
        &bytes[local_name_end..data_start],
        [
            (local_uncompressed != u32::MAX).then_some(local_uncompressed as u64),
            (local_compressed != u32::MAX).then_some(local_compressed as u64),
            Some(0),
            Some(0),
        ],
    )?;
    let local_crc = dword(bytes, local + 14)?;
    let data_end = end(data_start, index(entry.compressed)?, directory_start)?;
    let descriptor = entry.flags & 8 != 0;
    let disagrees = |local, central| local != central && (!descriptor || local != 0);
    if disagrees(u64::from(local_crc), u64::from(entry.crc))
        || disagrees(local_compressed, entry.compressed)
        || disagrees(local_uncompressed, entry.uncompressed)
    {
        return Err("Local ZIP sizes or checksum disagree".into());
    }
    let entry_end = if descriptor {
        descriptor_end(
            bytes,
            data_end,
            directory_start,
            entry.crc,
            entry.compressed,
            entry.uncompressed,
        )?
    } else {
        data_end
    };
    Ok((data_start, entry_end))
}

fn validate_spans(spans: &mut [(usize, usize)]) -> Result<(), String> {
    spans.sort_unstable();
    if spans.windows(2).any(|pair| pair[1].0 < pair[0].1) {
        return Err("Overlapping ZIP entries".into());
    }
    Ok(())
}

fn descriptor_end(
    bytes: &[u8],
    offset: usize,
    limit: usize,
    crc: u32,
    compressed: u64,
    uncompressed: u64,
) -> Result<usize, String> {
    for signed in [true, false] {
        let start = if signed {
            if dword(bytes, offset).ok() != Some(0x08074b50) {
                continue;
            }
            offset + 4
        } else {
            offset
        };
        for wide in [true, false] {
            let length = if wide { 20 } else { 12 };
            let Ok(record_end) = end(start, length, limit) else {
                continue;
            };
            let (actual_compressed, actual_uncompressed) = if wide {
                (qword(bytes, start + 4)?, qword(bytes, start + 12)?)
            } else {
                (
                    dword(bytes, start + 4)? as u64,
                    dword(bytes, start + 8)? as u64,
                )
            };
            if dword(bytes, start)? == crc
                && actual_compressed == compressed
                && actual_uncompressed == uncompressed
            {
                return Ok(record_end);
            }
        }
    }
    Err("Invalid ZIP data descriptor".into())
}

#[cfg(test)]
#[path = "zip_directory_tests.rs"]
mod tests;
