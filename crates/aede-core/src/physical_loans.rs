//! A box loan records its current components, permitting individually acknowledged returns.
use super::*;
fn subtree(rows: &[Record], owner: &str, id: &str) -> BTreeSet<String> {
    let mut children = BTreeMap::<&str, Vec<&str>>::new();
    for row in rows.iter().filter(|r| r.owner == owner) {
        if let Some(parent) = row.item.parent.as_deref() {
            children.entry(parent).or_default().push(&row.id);
        }
    }
    let mut out = BTreeSet::new();
    let mut pending = vec![id];
    while let Some(current) = pending.pop() {
        if out.insert(current.to_string())
            && let Some(items) = children.get(current)
        {
            pending.extend(items);
        }
    }
    out
}
pub(super) fn family(rows: &[Record], owner: &str, id: &str) -> BTreeSet<String> {
    let mut out = subtree(rows, owner, id);
    let index: BTreeMap<_, _> = rows
        .iter()
        .filter(|r| r.owner == owner)
        .map(|r| (r.id.as_str(), r))
        .collect();
    let mut current = Some(id);
    for _ in 0..=16 {
        let Some(id) = current else { break };
        out.insert(id.to_string());
        current = index.get(id).and_then(|r| r.item.parent.as_deref());
    }
    out
}
/// Whether two copies overlap as a container and component, within the same owner.
pub fn related(rows: &[Record], owner: &str, a: &str, b: &str) -> bool {
    family(rows, owner, a).contains(b)
}
fn revise(row: &mut Record, now: u64) -> Result<(), StoreError> {
    row.revision = row
        .revision
        .checked_add(1)
        .filter(|v| *v <= 9_007_199_254_740_991)
        .ok_or(failure("physical revision exhausted"))?;
    row.updated_at = now;
    Ok(())
}
/// Lending a box atomically lends its current components; an overlapping loan is never overwritten.
pub fn lend(
    data: &mut UserData,
    owner: &str,
    id: &str,
    expected: u64,
    mut loan: Loan,
    now: u64,
) -> Result<Record, StoreError> {
    let root = find(data, owner, id).ok_or(failure("physical item not found"))?;
    if root.revision != expected {
        return Err(failure("physical item changed; reload before saving"));
    }
    if !["owned", "for_sale"].contains(&root.item.status.as_str()) || loan.returned.is_some() {
        return Err(failure("only an owned available copy can be lent"));
    }
    let family = family(&data.physical_items, owner, id);
    if data.physical_items.iter().any(|r| {
        r.owner == owner && family.contains(&r.id) && r.loans.iter().any(|l| l.returned.is_none())
    }) {
        return Err(failure("a physical item or component is already on loan"));
    }
    let ids = subtree(&data.physical_items, owner, id);
    loan.group = format!("{id}:{expected}");
    let mut rows = data.physical_items.clone();
    for row in rows
        .iter_mut()
        .filter(|r| r.owner == owner && ids.contains(&r.id))
    {
        revise(row, now)?;
        row.loans.push(loan.clone());
    }
    validate(&rows)?;
    data.physical_items = rows;
    find(data, owner, id)
        .cloned()
        .ok_or(failure("physical item not found"))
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
    let root = find(data, owner, id).ok_or(failure("physical item not found"))?;
    if root.revision != expected {
        return Err(failure("physical item changed; reload before saving"));
    }
    let group = root
        .loans
        .iter()
        .rev()
        .find(|l| l.returned.is_none())
        .ok_or(failure("physical item is not on loan"))?
        .group
        .clone();
    let ids = subtree(&data.physical_items, owner, id);
    let mut rows = data.physical_items.clone();
    for row in rows
        .iter_mut()
        .filter(|r| r.owner == owner && ids.contains(&r.id))
    {
        if let Some(loan) = row
            .loans
            .iter_mut()
            .rev()
            .find(|l| l.returned.is_none() && l.group == group)
        {
            loan.returned = Some(date.clone());
            revise(row, now)?;
        }
    }
    if let Some((box_id, _)) = group.split_once(':') {
        let outstanding = rows.iter().any(|r| {
            r.owner == owner
                && r.id != box_id
                && r.loans
                    .iter()
                    .any(|l| l.group == group && l.returned.is_none())
        });
        if !outstanding
            && let Some(row) = rows.iter_mut().find(|r| r.owner == owner && r.id == box_id)
            && let Some(loan) = row
                .loans
                .iter_mut()
                .find(|l| l.group == group && l.returned.is_none())
        {
            loan.returned = Some(date);
            revise(row, now)?;
        }
    }
    validate(&rows)?;
    data.physical_items = rows;
    find(data, owner, id)
        .cloned()
        .ok_or(failure("physical item not found"))
}
