//! Physical copies owned by one account, independent of catalogue or file identity.
//! Hosts supply media-specific observations, authentication, persistence and image bytes.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
mod lending;
mod validation;
pub use lending::{give_back, lend, related};
pub use validation::{
    Observations, barcode, grade, text, valid_status, validate, validate_observations,
};
/// Maximum size of one original JPEG or PNG.
pub const MAX_PHOTO_BYTES: usize = 6 * 1024 * 1024;
/// Maximum number of copies across accounts.
pub const MAX_COPIES: usize = 50_000;
/// Media-specific observations on a physical object.
pub trait InventoryItem: Clone + Default {
    /// ID of the containing object in the same inventory.
    fn parent(&self) -> Option<&str>;
    /// Ownership, independent of loans.
    fn status(&self) -> &str;
    /// Estimated value in minor units.
    fn estimated(&self) -> Option<&Money>;
    /// Packing list as observed by the owner.
    fn expected(&self) -> &[Expected];
    /// Check the object's editable fields, including its format.
    fn validate_item(&self) -> Result<(), &'static str>;
    /// Accept an empty value or an ISO calendar date.
    fn date(value: &str) -> bool;
    /// Only hosts supporting attributed provider images can allow a source.
    fn valid_source(_source: &str) -> bool {
        false
    }
}
/// One actual amount; currency determines minor-unit interpretation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Money {
    /// Exact nonnegative minor units; no binary floating-point money.
    pub minor: u64,
    /// Three-letter uppercase currency code.
    pub currency: String,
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
pub struct Record<I> {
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
    pub item: I,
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
/// Resolve a record only inside its initiating owner.
pub fn find<'a, I>(data: &'a [Record<I>], owner: &str, id: &str) -> Option<&'a Record<I>> {
    data.iter().find(|r| r.owner == owner && r.id == id)
}
/// Full-state validation precedes assignment, so stale/invalid changes cannot partially mutate data.
pub fn put<I: InventoryItem>(
    data: &mut Vec<Record<I>>,
    owner: &str,
    id: &str,
    expected: u64,
    item: I,
    now: u64,
) -> Result<Record<I>, &'static str> {
    if !valid_id(id) || owner.is_empty() || now > 9_007_199_254_740_991 {
        return Err("invalid physical identity");
    }
    let old = find(data, owner, id);
    if old.map_or(0, |r| r.revision) != expected {
        return Err("physical item changed; reload before saving");
    }
    if let Some(row) = old
        && row.item.status() != item.status()
        && !lending::lendable(&item)
        && row.loans.iter().any(|loan| loan.returned.is_none())
    {
        return Err("return the loan before changing physical ownership");
    }
    if old.is_none_or(|r| r.item.parent() != item.parent()) {
        let family = lending::family(data, owner, id);
        let destination = item.parent().map(|p| lending::family(data, owner, p));
        if data.iter().any(|r| {
            r.owner == owner
                && r.loans.iter().any(|l| l.returned.is_none())
                && (family.contains(&r.id)
                    || destination.as_ref().is_some_and(|ids| ids.contains(&r.id)))
        }) {
            return Err("return loans before moving physical contents");
        }
    }
    let mut row = old.cloned().unwrap_or(Record {
        owner: owner.into(),
        id: id.into(),
        revision: 0,
        created_at: now,
        updated_at: now,
        item: I::default(),
        loans: vec![],
        photos: vec![],
    });
    row.item = item;
    row.revision = expected
        .checked_add(1)
        .filter(|v| *v <= 9_007_199_254_740_991)
        .ok_or("physical revision exhausted")?;
    row.updated_at = now;
    let mut rows = data.clone();
    rows.retain(|r| r.owner != owner || r.id != id);
    rows.push(row.clone());
    validate(&rows)?;
    *data = rows;
    Ok(row)
}
/// Replace reserved photo/loan metadata only after validation of the complete owner graph.
pub fn replace<I: InventoryItem>(
    data: &mut Vec<Record<I>>,
    row: Record<I>,
) -> Result<(), &'static str> {
    let mut rows = data.clone();
    let target = rows
        .iter_mut()
        .find(|r| r.owner == row.owner && r.id == row.id)
        .ok_or("physical item not found")?;
    *target = row;
    validate(&rows)?;
    *data = rows;
    Ok(())
}
/// Explicit deletion never cascades through a box or discards an outstanding loan.
pub fn remove<I: InventoryItem>(
    data: &mut Vec<Record<I>>,
    owner: &str,
    id: &str,
    expected: u64,
) -> Result<(), &'static str> {
    let row = find(data, owner, id).ok_or("physical item not found")?;
    if row.revision != expected {
        return Err("physical item changed; reload before saving");
    }
    let family = lending::family(data, owner, id);
    if data
        .iter()
        .any(|r| r.owner == owner && r.item.parent() == Some(id))
        || data.iter().any(|r| {
            r.owner == owner
                && r.loans.iter().any(|l| l.returned.is_none())
                && family.contains(&r.id)
        })
    {
        return Err("detach contents and return loans before deleting");
    }
    data.retain(|r| r.owner != owner || r.id != id);
    Ok(())
}

/// Aggregate over an owner's unfiltered inventory.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Statistics {
    /// All individual objects, including components.
    pub copies: usize,
    /// Objects not contained in other objects.
    pub roots: usize,
    /// Outstanding copies including loaned components.
    pub loaned: usize,
    /// Objects with at least one missing expected component.
    pub incomplete: usize,
    /// Number of eligible estimates.
    pub valued: usize,
    /// Owned and for-sale root estimates in minor units, grouped by currency.
    pub values: BTreeMap<String, u64>,
}
/// Count each priced box once and reject totals outside exact JSON integers.
pub fn statistics<I: InventoryItem>(rows: &[Record<I>]) -> Result<Statistics, &'static str> {
    let mut stats = Statistics {
        copies: rows.len(),
        ..Statistics::default()
    };
    for r in rows {
        stats.loaned += usize::from(r.loans.iter().any(|l| l.returned.is_none()));
        stats.incomplete += usize::from(r.item.expected().iter().any(|e| e.present < e.quantity));
        if r.item.parent().is_some() {
            continue;
        }
        stats.roots += 1;
        if ["owned", "for_sale"].contains(&r.item.status())
            && let Some(value) = r.item.estimated()
        {
            let total = stats.values.entry(value.currency.clone()).or_default();
            *total = total
                .checked_add(value.minor)
                .filter(|v| *v <= 9_007_199_254_740_991)
                .ok_or("physical collection value overflow")?;
            stats.valued += 1;
        }
    }
    Ok(stats)
}
/// A single edit of private photo references. The host manages the originals.
pub enum PhotoEdit<'a> {
    /// Append a validated original.
    Add(Photo),
    /// Promote an existing photo.
    Primary(&'a str),
    /// Remove the reference, retaining other photos in order.
    Remove(&'a str),
}
/// A photo change is subject to the same revision and owner checks as any other edit.
pub fn edit_photo<I: InventoryItem>(
    data: &mut [Record<I>],
    owner: &str,
    id: &str,
    expected: u64,
    edit: PhotoEdit<'_>,
    now: u64,
) -> Result<Record<I>, &'static str> {
    let index = data
        .iter()
        .position(|r| r.owner == owner && r.id == id)
        .ok_or("physical item not found")?;
    let row = &data[index];
    if row.revision != expected {
        return Err("physical item changed; reload before saving");
    }
    let mut changed = row.clone();
    lending::revise(&mut changed, now)?;
    match edit {
        PhotoEdit::Add(photo) => changed.photos.push(photo),
        PhotoEdit::Primary(id) | PhotoEdit::Remove(id) => {
            let at = changed
                .photos
                .iter()
                .position(|p| p.id == id)
                .ok_or("physical photo not found")?;
            let photo = changed.photos.remove(at);
            if matches!(edit, PhotoEdit::Primary(_)) {
                changed.photos.insert(0, photo);
            }
        }
    }
    validation::validate_photos(&changed)?;
    if changed.updated_at < changed.created_at || changed.updated_at > 9_007_199_254_740_991 {
        return Err("invalid physical copy identity");
    }
    data[index] = changed.clone();
    data[index..].rotate_left(1);
    Ok(changed)
}
#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
