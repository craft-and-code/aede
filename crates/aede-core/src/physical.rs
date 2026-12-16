//! Account-owned physical copies, independent of scanned files and external metadata.
use crate::{json::Json, store::StoreError, user::UserData};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[path = "physical_loans.rs"]
mod lending;
#[path = "physical_validation.rs"]
mod validation;
pub use lending::{give_back, lend, related};
#[path = "physical_assets.rs"]
pub mod assets;
pub use validation::{barcode, validate};
/// One actual amount; currency determines minor-unit interpretation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Money {
    /// Exact nonnegative minor units; no binary floating-point money.
    pub minor: u64,
    /// Three-letter uppercase currency code.
    pub currency: String,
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
/// Personal acquisition facts, separate from resale observations.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Acquisition {
    /// Known ISO acquisition date, otherwise empty.
    pub date: String,
    /// Retained source/provenance, independent of catalogue metadata.
    pub source: String,
    /// User-entered seller or shop.
    pub seller: String,
    /// Known acquisition amount, otherwise unknown.
    pub paid: Option<Money>,
    /// Known acquisition shipping amount.
    pub shipping: Option<Money>,
}
/// Expected packing-list component, which need not be physically present.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Expected {
    /// User-entered label or expected component description.
    pub label: String,
    /// Expected number of matching components.
    pub quantity: u16,
    /// Number actually present; cannot exceed the expectation.
    pub present: u16,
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
/// One acknowledged loan event; box members share the same group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loan {
    #[serde(default)]
    /// Stable box-loan group assigned by the lending operation.
    pub group: String,
    /// User-entered borrower display name.
    pub borrower: String,
    /// Optional private contact information.
    pub contact: String,
    /// ISO calendar loan-start date.
    pub started: String,
    /// ISO expected-return date, otherwise unspecified.
    pub due: String,
    /// Actual acknowledged return date, or outstanding.
    pub returned: Option<String>,
    /// Bounded personal prose, not executable markup.
    pub notes: String,
}
/// An immutable private original and its retained descriptive metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Photo {
    /// Immutable path-safe copy/photo identity.
    pub id: String,
    /// Photo role supplied by the owner or acquisition operation.
    pub kind: String,
    /// Bounded descriptive photo caption.
    pub caption: String,
    /// Validated container, jpg or png.
    pub extension: String,
    #[serde(default)]
    /// Retained source/provenance, independent of catalogue metadata.
    pub source: Option<String>,
    #[serde(default)]
    /// Retained attribution for a provider-acquired illustration.
    pub credit: String,
}
/// Stable identity and optimistic revision survive rescans and backup restoration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// Immutable personal owner; never selected by HTTP input.
    pub owner: String,
    /// Immutable path-safe copy/photo identity.
    pub id: String,
    /// Safe-integer optimistic concurrency counter.
    pub revision: u64,
    /// Creation timestamp in UTC seconds.
    pub created_at: u64,
    /// Last acknowledged change timestamp in UTC seconds.
    pub updated_at: u64,
    /// Editable observations about this individual copy.
    pub item: Item,
    /// Durable append-only loan/return history.
    pub loans: Vec<Loan>,
    /// Ordered immutable original-photo references.
    pub photos: Vec<Photo>,
}
/// Copy IDs are path-safe random account tokens; they are never product barcodes.
pub fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn failure(message: &'static str) -> StoreError {
    StoreError::Invalid(message)
}
/// Resolve a record only inside its initiating owner.
pub fn find<'a>(data: &'a UserData, owner: &str, id: &str) -> Option<&'a Record> {
    data.physical_items
        .iter()
        .find(|r| r.owner == owner && r.id == id)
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
    if !valid_id(id) || owner.is_empty() || now > 9_007_199_254_740_991 {
        return Err(failure("invalid physical identity"));
    }
    let old = find(data, owner, id);
    if old.map_or(0, |r| r.revision) != expected {
        return Err(failure("physical item changed; reload before saving"));
    }
    if old.is_none_or(|r| r.item.parent != item.parent) {
        let family = lending::family(&data.physical_items, owner, id);
        let destination = item
            .parent
            .as_ref()
            .map(|p| lending::family(&data.physical_items, owner, p));
        if data.physical_items.iter().any(|r| {
            r.owner == owner
                && r.loans.iter().any(|l| l.returned.is_none())
                && (family.contains(&r.id)
                    || destination.as_ref().is_some_and(|ids| ids.contains(&r.id)))
        }) {
            return Err(failure("return loans before moving physical contents"));
        }
    }
    let mut row = old.cloned().unwrap_or(Record {
        owner: owner.into(),
        id: id.into(),
        revision: 0,
        created_at: now,
        updated_at: now,
        item: Item::default(),
        loans: vec![],
        photos: vec![],
    });
    row.item = item;
    row.revision = expected
        .checked_add(1)
        .filter(|v| *v <= 9_007_199_254_740_991)
        .ok_or(failure("physical revision exhausted"))?;
    row.updated_at = now;
    let mut rows = data.physical_items.clone();
    rows.retain(|r| r.owner != owner || r.id != id);
    rows.push(row.clone());
    validate(&rows)?;
    data.physical_items = rows;
    Ok(row)
}
/// Replace reserved photo/loan metadata only after validation of the complete owner graph.
pub fn replace(data: &mut UserData, row: Record) -> Result<(), StoreError> {
    let mut rows = data.physical_items.clone();
    let target = rows
        .iter_mut()
        .find(|r| r.owner == row.owner && r.id == row.id)
        .ok_or(failure("physical item not found"))?;
    *target = row;
    validate(&rows)?;
    data.physical_items = rows;
    Ok(())
}
/// Explicit deletion never cascades through a box or discards an outstanding loan.
pub fn remove(data: &mut UserData, owner: &str, id: &str, expected: u64) -> Result<(), StoreError> {
    let row = find(data, owner, id).ok_or(failure("physical item not found"))?;
    if row.revision != expected {
        return Err(failure("physical item changed; reload before saving"));
    }
    let family = lending::family(&data.physical_items, owner, id);
    if data
        .physical_items
        .iter()
        .any(|r| r.owner == owner && r.item.parent.as_deref() == Some(id))
        || data.physical_items.iter().any(|r| {
            r.owner == owner
                && r.loans.iter().any(|l| l.returned.is_none())
                && family.contains(&r.id)
        })
    {
        return Err(failure("detach contents and return loans before deleting"));
    }
    data.physical_items
        .retain(|r| r.owner != owner || r.id != id);
    Ok(())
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
