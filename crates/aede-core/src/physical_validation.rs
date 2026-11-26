use super::*;
fn text(value: &str, max: usize) -> bool {
    value.len() <= max
        && value
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
}
fn date(value: &str) -> bool {
    value.is_empty() || value.len() == 10 && value.parse::<jiff::civil::Date>().is_ok()
}
fn money(value: &Option<Money>) -> bool {
    value.as_ref().is_none_or(|m| {
        m.minor <= 9_007_199_254_740_991
            && m.currency.len() == 3
            && m.currency.bytes().all(|b| b.is_ascii_uppercase())
    })
}
fn grade(value: &str) -> bool {
    [
        "", "M", "NM", "VG+", "VG", "G+", "G", "F", "P", "NA", "Generic", "None",
    ]
    .contains(&value)
}
/// Validate a complete personal inventory, including references which cannot be checked per row.
pub fn validate(rows: &[Record]) -> Result<(), StoreError> {
    if rows.len() > 50_000 {
        return Err(failure("physical collection capacity exceeded"));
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
            || i.title.trim().is_empty()
            || !text(&i.title, 512)
            || !text(&i.artist, 512)
        {
            return Err(failure("invalid physical copy identity"));
        }
        if ![
            "vinyl",
            "cassette",
            "cd",
            "sacd",
            "dvd",
            "bluray",
            "minidisc",
            "reel",
            "eight_track",
            "boxset",
            "book",
            "poster",
            "accessory",
            "other",
        ]
        .contains(&i.format.as_str())
            || ![
                "owned", "borrowed", "wanted", "for_sale", "sold", "gifted", "lost", "archived",
            ]
            .contains(&i.status.as_str())
        {
            return Err(failure("invalid physical format or ownership status"));
        }
        if [
            &i.edition,
            &i.label,
            &i.catalogue_number,
            &i.country,
            &i.matrix,
            &i.location,
        ]
        .iter()
        .any(|v| !text(v, 1024))
            || !text(&i.barcode, 64)
            || !text(&i.notes, 16_384)
            || i.year.is_some_and(|y| y == 0 || y > 9999)
            || i.tags.len() > 64
            || i.tags.iter().any(|v| v.trim().is_empty() || !text(v, 128))
            || i.details.len() > 48
            || i.details
                .iter()
                .any(|(k, v)| k.trim().is_empty() || !text(k, 128) || !text(v, 2048))
        {
            return Err(failure("physical copy fields exceed their limits"));
        }
        let c = &i.condition;
        if [&c.media, &c.sleeve, &c.case, &c.booklet]
            .iter()
            .any(|v| !grade(v))
            || ["Generic", "None"].contains(&c.media.as_str())
            || !text(&c.defects, 8192)
            || !date(&c.inspected)
            || [
                i.wear.edges,
                i.wear.ring,
                i.wear.creases,
                i.wear.fading,
                i.wear.scuffs,
            ]
            .iter()
            .any(|v| *v > 100)
        {
            return Err(failure("invalid physical condition or wear"));
        }
        if !date(&i.acquisition.date)
            || !date(&i.sold_at)
            || !text(&i.acquisition.source, 256)
            || !text(&i.acquisition.seller, 512)
            || [
                &i.acquisition.paid,
                &i.acquisition.shipping,
                &i.estimated,
                &i.asking,
                &i.sold,
            ]
            .iter()
            .any(|v| !money(v))
        {
            return Err(failure("invalid physical acquisition or amount"));
        }
        if i.musicbrainz
            .as_ref()
            .is_some_and(|v| !crate::musicbrainz::valid_id(v))
            || i.discogs
                .is_some_and(|v| v == 0 || v > 9_007_199_254_740_991)
            || i.digital_reference
                .as_ref()
                .is_some_and(|v| !v.starts_with("release:") || !text(v, 4096) || v.len() == 8)
        {
            return Err(failure("invalid physical edition link"));
        }
        if i.expected.len() > 128
            || i.expected.iter().any(|v| {
                v.label.trim().is_empty()
                    || !text(&v.label, 512)
                    || v.quantity == 0
                    || v.quantity > 1000
                    || v.present > v.quantity
            })
        {
            return Err(failure("invalid expected box contents"));
        }
        if r.loans.len() > 512
            || r.loans.iter().any(|l| {
                !text(&l.group, 100)
                    || l.borrower.trim().is_empty()
                    || !text(&l.borrower, 256)
                    || !text(&l.contact, 512)
                    || !text(&l.notes, 4096)
                    || l.started.is_empty()
                    || !date(&l.started)
                    || !date(&l.due)
                    || !l.due.is_empty() && l.due < l.started
                    || l.returned
                        .as_ref()
                        .is_some_and(|d| d.is_empty() || !date(d) || d < &l.started)
            })
            || r.loans.iter().filter(|l| l.returned.is_none()).count() > 1
        {
            return Err(failure("invalid physical loan history"));
        }
        let mut photos = BTreeSet::new();
        if r.photos.len() > 20
            || r.photos.iter().any(|p| {
                !valid_id(&p.id)
                    || !photos.insert(&p.id)
                    || !["jpg", "png"].contains(&p.extension.as_str())
                    || !text(&p.kind, 64)
                    || !text(&p.caption, 512)
                    || !text(&p.credit, 1024)
                    || p.source.as_ref().is_some_and(|s| {
                        !s.strip_prefix("https://coverartarchive.org/release/")
                            .or_else(|| {
                                s.strip_prefix("https://coverartarchive.org/release-group/")
                            })
                            .is_some_and(crate::musicbrainz::valid_id)
                    })
            })
        {
            return Err(failure("invalid physical photo metadata"));
        }
    }
    if counts.values().any(|n| *n > 10_000) {
        return Err(failure("physical collection owner capacity exceeded"));
    }
    let index: BTreeMap<_, _> = rows
        .iter()
        .map(|r| ((r.owner.as_str(), r.id.as_str()), r))
        .collect();
    for r in rows {
        let mut parent = r.item.parent.as_deref();
        let mut visited = BTreeSet::from([r.id.as_str()]);
        for depth in 0..=16 {
            let Some(id) = parent else { break };
            if depth == 16 || !visited.insert(id) {
                return Err(failure("physical containment cycle or depth exceeded"));
            }
            let ancestor = index
                .get(&(r.owner.as_str(), id))
                .ok_or(failure("physical parent not found in this account"))?;
            if let Some(loan) = r.loans.iter().find(|l| l.returned.is_none())
                && let Some(other) = ancestor.loans.iter().find(|l| l.returned.is_none())
                && (loan.group.is_empty()
                    || loan.group != other.group
                    || loan.borrower != other.borrower
                    || loan.started != other.started)
            {
                return Err(failure("overlapping physical loans"));
            }
            parent = ancestor.item.parent.as_deref();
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
