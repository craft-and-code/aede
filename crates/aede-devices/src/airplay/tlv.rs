//! Bounded HAP TLV8 framing. Only adjacent 255-byte fragments may repeat a field.
use std::collections::BTreeMap;

pub(super) const MAX: usize = 16 * 1024;
pub(super) fn encode(fields: &[(u8, &[u8])]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut keys = std::collections::BTreeSet::new();
    for &(kind, data) in fields {
        if !keys.insert(kind) || data.len() > MAX {
            return Err("invalid AirPlay pairing fields".into());
        }
        if data.is_empty() {
            out.extend([kind, 0]);
        }
        for part in data.chunks(255) {
            out.extend([kind, part.len() as u8]);
            out.extend(part);
        }
        if out.len() > MAX {
            return Err("AirPlay pairing message is too large".into());
        }
    }
    Ok(out)
}
pub(super) fn decode(data: &[u8]) -> Result<BTreeMap<u8, Vec<u8>>, String> {
    if data.len() > MAX {
        return Err("AirPlay pairing message is too large".into());
    }
    let mut out = BTreeMap::<u8, Vec<u8>>::new();
    let mut cursor = 0;
    let mut previous = None;
    while cursor < data.len() {
        let header = data
            .get(cursor..cursor + 2)
            .ok_or("truncated AirPlay pairing header")?;
        let (kind, count) = (header[0], usize::from(header[1]));
        cursor += 2;
        let value = data
            .get(cursor..cursor + count)
            .ok_or("truncated AirPlay pairing value")?;
        cursor += count;
        if out.contains_key(&kind) && previous != Some((kind, 255)) {
            return Err("duplicate AirPlay pairing field".into());
        }
        out.entry(kind).or_default().extend(value);
        previous = Some((kind, count));
    }
    Ok(out)
}
pub(super) fn reply(data: &[u8], step: u8) -> Result<BTreeMap<u8, Vec<u8>>, String> {
    let fields = decode(data)?;
    if fields.contains_key(&7) {
        return Err(
            "AirPlay pairing was refused; check the television code and access settings".into(),
        );
    }
    if fields.get(&6).map(Vec::as_slice) != Some(&[step]) {
        return Err("unexpected AirPlay pairing step".into());
    }
    Ok(fields)
}
pub(super) fn field(
    fields: &BTreeMap<u8, Vec<u8>>,
    kind: u8,
    min: usize,
    max: usize,
) -> Result<&[u8], String> {
    fields
        .get(&kind)
        .filter(|v| (min..=max).contains(&v.len()))
        .map(Vec::as_slice)
        .ok_or_else(|| "invalid AirPlay pairing response".into())
}

#[cfg(test)]
#[path = "tlv_tests.rs"]
mod tests;
