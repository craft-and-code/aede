use super::*;
/// Bounded text permitting line breaks and tabs.
pub fn text(value: &str, max: usize) -> bool {
    value.len() <= max
        && value
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
}
fn money(value: &Option<Money>) -> bool {
    value.as_ref().is_none_or(|m| {
        m.minor <= 9_007_199_254_740_991
            && m.currency.len() == 3
            && m.currency.bytes().all(|b| b.is_ascii_uppercase())
    })
}
/// Recognised condition grades, including unknown and not applicable.
pub fn grade(value: &str) -> bool {
    [
        "", "M", "NM", "VG+", "VG", "G+", "G", "F", "P", "NA", "Generic", "None",
    ]
    .contains(&value)
}

/// Ownership codes shared by all physical media.
pub fn valid_status(status: &str) -> bool {
    [
        "owned", "borrowed", "wanted", "for_sale", "sold", "gifted", "lost", "archived",
    ]
    .contains(&status)
}
/// Common private observations borrowed from the host item.
pub struct Observations<'a> {
    pub barcode: &'a str,
    pub notes: &'a str,
    pub tags: &'a [String],
    pub details: &'a BTreeMap<String, String>,
    pub acquisition: &'a Acquisition,
    pub estimated: &'a Option<Money>,
    pub asking: &'a Option<Money>,
    pub sold: &'a Option<Money>,
    pub sold_at: &'a str,
    pub year: Option<u16>,
}
/// Check bounds, acquisition and resale data in their original currencies.
pub fn validate_observations(
    i: Observations<'_>,
    date: fn(&str) -> bool,
) -> Result<(), &'static str> {
    i.validate_fields()?;
    i.validate_amounts(date)
}

impl Observations<'_> {
    /// Check the common fields before the host's condition grades.
    pub fn validate_fields(&self) -> Result<(), &'static str> {
        if !text(self.barcode, 64)
            || !text(self.notes, 16_384)
            || self.year.is_some_and(|y| y == 0 || y > 9999)
            || self.tags.len() > 64
            || self
                .tags
                .iter()
                .any(|v| v.trim().is_empty() || !text(v, 128))
            || self.details.len() > 48
            || self
                .details
                .iter()
                .any(|(k, v)| k.trim().is_empty() || !text(k, 128) || !text(v, 2048))
        {
            return Err("physical copy fields exceed their limits");
        }
        Ok(())
    }

    /// Check acquisition and sale facts independently of edition identifiers.
    pub fn validate_amounts(&self, date: fn(&str) -> bool) -> Result<(), &'static str> {
        if !date(&self.acquisition.date)
            || !date(self.sold_at)
            || !text(&self.acquisition.source, 256)
            || !text(&self.acquisition.seller, 512)
            || [
                &self.acquisition.paid,
                &self.acquisition.shipping,
                self.estimated,
                self.asking,
                self.sold,
            ]
            .iter()
            .any(|v| !money(v))
        {
            return Err("invalid physical acquisition or amount");
        }
        Ok(())
    }
}
/// Validate a complete personal inventory, including references which cannot be checked per row.
pub fn validate<I: InventoryItem>(rows: &[Record<I>]) -> Result<(), &'static str> {
    if rows.len() > MAX_COPIES {
        return Err("physical collection capacity exceeded");
    }
    let mut known = BTreeSet::new();
    let mut counts = BTreeMap::new();
    for r in rows {
        *counts.entry(&r.owner).or_insert(0usize) += 1;
        let i = &r.item;
        if r.owner.is_empty()
            || !text(&r.owner, 256)
            || !valid_id(&r.id)
            || !known.insert((&r.owner, &r.id))
            || r.revision == 0
            || r.revision > 9_007_199_254_740_991
            || r.created_at > r.updated_at
            || r.updated_at > 9_007_199_254_740_991
        {
            return Err("invalid physical copy identity");
        }
        i.validate_item()?;
        if i.expected().len() > 128
            || i.expected().iter().any(|v| {
                v.label.trim().is_empty()
                    || !text(&v.label, 512)
                    || v.quantity == 0
                    || v.quantity > 1000
                    || v.present > v.quantity
            })
        {
            return Err("invalid expected box contents");
        }
        if r.loans.len() > 512
            || r.loans.iter().any(|l| {
                !text(&l.group, 100)
                    || l.borrower.trim().is_empty()
                    || !text(&l.borrower, 256)
                    || !text(&l.contact, 512)
                    || !text(&l.notes, 4096)
                    || l.started.is_empty()
                    || !I::date(&l.started)
                    || !I::date(&l.due)
                    || !l.due.is_empty() && l.due < l.started
                    || l.returned
                        .as_ref()
                        .is_some_and(|d| d.is_empty() || !I::date(d) || d < &l.started)
            })
            || r.loans.iter().filter(|l| l.returned.is_none()).count() > 1
        {
            return Err("invalid physical loan history");
        }
        validate_photos(r)?;
    }
    if counts.values().any(|n| *n > 10_000) {
        return Err("physical collection owner capacity exceeded");
    }
    let index: BTreeMap<_, _> = rows
        .iter()
        .map(|r| ((r.owner.as_str(), r.id.as_str()), r))
        .collect();
    for r in rows {
        let mut parent = r.item.parent();
        let mut visited = BTreeSet::from([r.id.as_str()]);
        for depth in 0..=16 {
            let Some(id) = parent else { break };
            if depth == 16 || !visited.insert(id) {
                return Err("physical containment cycle or depth exceeded");
            }
            let ancestor = index
                .get(&(r.owner.as_str(), id))
                .ok_or("physical parent not found in this account")?;
            if let Some(loan) = r.loans.iter().find(|l| l.returned.is_none())
                && let Some(other) = ancestor.loans.iter().find(|l| l.returned.is_none())
                && (loan.group.is_empty()
                    || loan.group != other.group
                    || loan.borrower != other.borrower
                    || loan.started != other.started)
            {
                return Err("overlapping physical loans");
            }
            parent = ancestor.item.parent();
        }
    }
    Ok(())
}
/// GS1 check digits retain leading zeroes; internal labels are not silently treated as GTINs.
pub fn barcode(value: &str) -> bool {
    if ![8, 12, 13, 14].contains(&value.len()) || !value.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let sum: u32 = value
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 1 } else { 3 })
        .sum();
    sum.is_multiple_of(10)
}
pub(super) fn validate_photos<I: InventoryItem>(r: &Record<I>) -> Result<(), &'static str> {
    let mut photos = BTreeSet::new();
    if r.photos.len() > 20
        || r.photos.iter().any(|p| {
            !valid_id(&p.id)
                || !photos.insert(&p.id)
                || !["jpg", "png"].contains(&p.extension.as_str())
                || !text(&p.kind, 64)
                || !text(&p.caption, 512)
                || !text(&p.credit, 1024)
                || p.source.as_ref().is_some_and(|s| !I::valid_source(s))
        })
    {
        return Err("invalid physical photo metadata");
    }
    Ok(())
}
