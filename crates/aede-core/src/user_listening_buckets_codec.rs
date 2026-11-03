//! Strict optional native bucket tables in the existing personal-store representation.
use super::*;
use crate::json::Json;
fn number(row: &Json, key: &str) -> Result<u64, StoreError> {
    row.field_u64(key)
        .filter(|value| *value <= MAX)
        .ok_or_else(invalid)
}
fn table<'a>(root: &'a Json, key: &str) -> Result<&'a [Json], StoreError> {
    root.get(key)
        .map_or(Ok(&[]), |value| value.as_arr().ok_or_else(invalid))
}
pub(crate) fn read(root: &Json) -> Result<(Vec<NativeBucket>, Vec<NativeCoverage>), StoreError> {
    let buckets = table(root, "native_buckets")?
        .iter()
        .map(|row| {
            Ok(NativeBucket {
                owner: row.field_str("owner").ok_or_else(invalid)?,
                start_at: number(row, "start_at")?,
                ms: number(row, "ms")?,
                visits: number(row, "visits")?,
            })
        })
        .collect::<Result<_, StoreError>>()?;
    let coverage = table(root, "native_coverage")?
        .iter()
        .map(|row| {
            Ok(NativeCoverage {
                owner: row.field_str("owner").ok_or_else(invalid)?,
                since: match row.get("since") {
                    Some(Json::Null) => None,
                    Some(_) => Some(number(row, "since")?),
                    None => return Err(invalid()),
                },
                updated_at: number(row, "updated_at")?,
            })
        })
        .collect::<Result<_, StoreError>>()?;
    Ok((buckets, coverage))
}
pub(crate) fn write(data: &UserData, root: &mut Json) {
    if !data.native_buckets.is_empty() {
        root.set(
            "native_buckets",
            Json::Arr(
                data.native_buckets
                    .iter()
                    .map(|row| {
                        let mut out = Json::obj();
                        out.set("owner", row.owner.as_str().into());
                        out.set("start_at", row.start_at.into());
                        out.set("ms", row.ms.into());
                        out.set("visits", row.visits.into());
                        out
                    })
                    .collect(),
            ),
        );
    }
    if !data.native_coverage.is_empty() {
        root.set(
            "native_coverage",
            Json::Arr(
                data.native_coverage
                    .iter()
                    .map(|row| {
                        let mut out = Json::obj();
                        out.set("owner", row.owner.as_str().into());
                        out.set("since", row.since.map_or(Json::Null, Json::from));
                        out.set("updated_at", row.updated_at.into());
                        out
                    })
                    .collect(),
            ),
        );
    }
}
