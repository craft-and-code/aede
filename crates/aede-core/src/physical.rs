//! Account-owned physical copies, independent of scanned files and external metadata.
use crate::{json::Json, store::StoreError, user::UserData};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[path = "physical_assets.rs"]
pub mod assets;
#[path = "physical_validation.rs"]
mod validation;
pub use aede_physical::{
    Acquisition, Expected, Loan, Money, Photo, PhotoEdit, barcode, statistics, valid_id,
};
/// Music-specific physical copy in the personal store.
pub type Record = aede_physical::Record<Item>;
/// Check containment using the music inventory's concrete record type.
pub fn related(rows: &[Record], owner: &str, a: &str, b: &str) -> bool {
    aede_physical::related(rows, owner, a, b)
}
/// Validate the full personal inventory before persistence.
pub fn validate(rows: &[Record]) -> Result<(), StoreError> {
    aede_physical::validate(rows).map_err(failure)
}
/// Apply a revision-checked change to a private photo reference.
pub fn edit_photo(
    data: &mut UserData,
    owner: &str,
    id: &str,
    expected: u64,
    edit: PhotoEdit<'_>,
    now: u64,
) -> Result<Record, StoreError> {
    aede_physical::edit_photo(&mut data.physical_items, owner, id, expected, edit, now)
        .map_err(failure)
}
/// Media and packaging are intentionally graded independently.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Condition {
    /// Observed grade of the playable support.
    pub media: String,
    /// Observed sleeve or J-card grade.
    pub sleeve: String,
    /// Independent replaceable case grade.
    pub case: String,
    /// Independent booklet grade.
    pub booklet: String,
    /// User observations of wear or playback defects.
    pub defects: String,
    /// Whether the owner actually checked playback.
    pub tested: bool,
    /// ISO calendar inspection date, or unknown when empty.
    pub inspected: String,
}
/// Synthetic presentation parameters never modify a grade or the source picture.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wear {
    /// Edge/corner alpha intensity, from zero through one hundred.
    pub edges: u8,
    /// Sleeve ring-wear alpha intensity.
    pub ring: u8,
    /// Paper-crease alpha intensity.
    pub creases: u8,
    /// Colour-fading alpha intensity.
    pub fading: u8,
    /// Plastic-scuff alpha intensity.
    pub scuffs: u8,
}
/// Editable observations about a copy, not claims that a physical pressing matches a rip.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Item {
    /// User-observed artist caption, never a catalogue key.
    pub artist: String,
    /// Required user-observed object title.
    pub title: String,
    /// Validated physical format code.
    pub format: String,
    /// Observed pressing/edition description.
    pub edition: String,
    /// Raw observed code, preserving leading zeroes.
    pub barcode: String,
    /// Known edition year without an invented month/day.
    pub year: Option<u16>,
    /// User-entered label or expected component description.
    pub label: String,
    /// Label catalogue number, preserved as text.
    pub catalogue_number: String,
    /// Observed edition country.
    pub country: String,
    /// Observed matrix/runout identifiers.
    pub matrix: String,
    /// Private physical storage location.
    pub location: String,
    /// Bounded personal prose, not executable markup.
    pub notes: String,
    /// Bounded personal classification labels.
    pub tags: Vec<String>,
    /// Ownership/lifecycle code, independent of loan history.
    pub status: String,
    /// Containing copy in the same owner graph, if any.
    pub parent: Option<String>,
    /// Independent assessments of media and packaging.
    pub condition: Condition,
    /// Reversible synthetic illustration settings.
    pub wear: Wear,
    /// User-recorded acquisition details.
    pub acquisition: Acquisition,
    /// Packing-list observations, independent of actual child copies.
    pub expected: Vec<Expected>,
    /// Bounded additional copy-specific observations.
    pub details: BTreeMap<String, String>,
    /// Explicitly confirmed MusicBrainz release identifier.
    pub musicbrainz: Option<String>,
    /// Explicitly confirmed Discogs release identifier.
    pub discogs: Option<u64>,
    /// Optional exact release reference on this Aède source.
    pub digital_reference: Option<String>,
    /// The owner’s own estimate, never overwritten by provider quotes.
    pub estimated: Option<Money>,
    /// The owner’s desired resale amount.
    pub asking: Option<Money>,
    /// Actual recorded sale amount.
    pub sold: Option<Money>,
    /// Known ISO sale date, otherwise empty.
    pub sold_at: String,
}
fn failure(message: &'static str) -> StoreError {
    StoreError::Invalid(message)
}
/// Resolve a record only inside its initiating owner.
pub fn find<'a>(data: &'a UserData, owner: &str, id: &str) -> Option<&'a Record> {
    aede_physical::find(&data.physical_items, owner, id)
}
/// Full-state validation precedes assignment, so stale/invalid changes cannot partially mutate data.
pub fn put(
    data: &mut UserData,
    owner: &str,
    id: &str,
    expected: u64,
    item: Item,
    now: u64,
) -> Result<Record, StoreError> {
    aede_physical::put(&mut data.physical_items, owner, id, expected, item, now).map_err(failure)
}
/// Replace reserved photo/loan metadata only after validation of the complete owner graph.
pub fn replace(data: &mut UserData, row: Record) -> Result<(), StoreError> {
    aede_physical::replace(&mut data.physical_items, row).map_err(failure)
}
/// Explicit deletion never cascades through a box or discards an outstanding loan.
pub fn remove(data: &mut UserData, owner: &str, id: &str, expected: u64) -> Result<(), StoreError> {
    aede_physical::remove(&mut data.physical_items, owner, id, expected).map_err(failure)
}
/// Lending a box atomically lends its current components; an overlapping loan is never overwritten.
pub fn lend(
    data: &mut UserData,
    owner: &str,
    id: &str,
    expected: u64,
    loan: Loan,
    now: u64,
) -> Result<Record, StoreError> {
    aede_physical::lend(&mut data.physical_items, owner, id, expected, loan, now).map_err(failure)
}
/// Returning a component leaves the rest outstanding; returning the box acknowledges the whole remainder.
pub fn give_back(
    data: &mut UserData,
    owner: &str,
    id: &str,
    expected: u64,
    date: String,
    now: u64,
) -> Result<Record, StoreError> {
    aede_physical::give_back(&mut data.physical_items, owner, id, expected, date, now)
        .map_err(failure)
}
pub(crate) fn value_json(value: serde_json::Value) -> Json {
    match value {
        serde_json::Value::Null => Json::Null,
        serde_json::Value::Bool(v) => Json::Bool(v),
        serde_json::Value::Number(v) => match v.as_u64() {
            Some(integer) => Json::from(integer),
            None => Json::Num(v.as_f64().unwrap_or(f64::NAN)),
        },
        serde_json::Value::String(v) => Json::Str(v),
        serde_json::Value::Array(v) => Json::Arr(v.into_iter().map(value_json).collect()),
        serde_json::Value::Object(v) => {
            Json::Obj(v.into_iter().map(|(k, v)| (k, value_json(v))).collect())
        }
    }
}
pub(crate) fn write(rows: &[Record], root: &mut Json) {
    // All numeric fields are validated as exactly representable integers; these structs have no fallible custom serializer.
    if !rows.is_empty() {
        root.set("physical_items", value_json(serde_json::json!(rows)));
    }
}
pub(crate) fn read(root: &Json) -> Result<Vec<Record>, StoreError> {
    let Some(value) = root.get("physical_items") else {
        return Ok(vec![]);
    };
    let rows: Vec<Record> = serde_json::from_str(&value.to_string_compact())
        .map_err(|_| failure("invalid physical collection"))?;
    validate(&rows)?;
    Ok(rows)
}
/// Backup merging preserves a conflicting local copy, including its complete loan/photo history.
pub(crate) fn merge(into: &mut Vec<Record>, incoming: Vec<Record>) {
    let known: BTreeSet<_> = into
        .iter()
        .map(|r| (r.owner.clone(), r.id.clone()))
        .collect();
    into.extend(
        incoming
            .into_iter()
            .filter(|r| !known.contains(&(r.owner.clone(), r.id.clone()))),
    );
}
#[cfg(test)]
#[path = "physical_tests.rs"]
mod tests;
