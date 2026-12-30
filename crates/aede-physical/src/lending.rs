//! A box loan records its current components, permitting individually acknowledged returns.
use super::*;
fn subtree<I: InventoryItem>(rows: &[Record<I>], owner: &str, id: &str) -> BTreeSet<String> {
    let mut children = BTreeMap::<&str, Vec<&str>>::new();
    for row in rows.iter().filter(|r| r.owner == owner) {
        if let Some(parent) = row.item.parent() {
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
pub(super) fn family<I: InventoryItem>(
    rows: &[Record<I>],
    owner: &str,
    id: &str,
) -> BTreeSet<String> {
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
        current = index.get(id).and_then(|r| r.item.parent());
    }
    out
}
/// Whether two copies overlap as a container and component, within the same owner.
pub fn related<I: InventoryItem>(rows: &[Record<I>], owner: &str, a: &str, b: &str) -> bool {
    find(rows, owner, a).is_some() && family(rows, owner, a).contains(b)
}

pub(super) fn lendable(item: &impl InventoryItem) -> bool {
    matches!(item.status(), "owned" | "for_sale")
}
pub(super) fn revise<I: InventoryItem>(row: &mut Record<I>, now: u64) -> Result<(), &'static str> {
    row.revision = row
        .revision
        .checked_add(1)
        .filter(|v| *v <= 9_007_199_254_740_991)
        .ok_or("physical revision exhausted")?;
    row.updated_at = now;
    Ok(())
}
/// Lending a box atomically lends its current components; an overlapping loan is never overwritten.
pub fn lend<I: InventoryItem>(
    data: &mut Vec<Record<I>>,
    owner: &str,
    id: &str,
    expected: u64,
    mut loan: Loan,
    now: u64,
) -> Result<Record<I>, &'static str> {
    let root = find(data, owner, id).ok_or("physical item not found")?;
    if root.revision != expected {
        return Err("physical item changed; reload before saving");
    }
    if !lendable(&root.item) || loan.returned.is_some() {
        return Err("only an owned available copy can be lent");
    }
    let family = family(data, owner, id);
    if data.iter().any(|r| {
        r.owner == owner && family.contains(&r.id) && r.loans.iter().any(|l| l.returned.is_none())
    }) {
        return Err("a physical item or component is already on loan");
    }
    let ids = subtree(data, owner, id);
    loan.group = format!("{id}:{expected}");
    let mut rows = data.clone();
    for row in rows
        .iter_mut()
        .filter(|r| r.owner == owner && ids.contains(&r.id))
    {
        if !lendable(&row.item) {
            return Err("only owned available components can be lent");
        }
        if row
            .loans
            .iter()
            .filter_map(|l| l.returned.as_ref())
            .any(|end| end > &loan.started)
        {
            return Err("physical loan periods overlap");
        }
        revise(row, now)?;
        row.loans.push(loan.clone());
    }
    validate(&rows)?;
    *data = rows;
    find(data, owner, id)
        .cloned()
        .ok_or("physical item not found")
}
/// Returning a component leaves the rest outstanding; returning the box acknowledges the whole remainder.
pub fn give_back<I: InventoryItem>(
    data: &mut Vec<Record<I>>,
    owner: &str,
    id: &str,
    expected: u64,
    date: String,
    now: u64,
) -> Result<Record<I>, &'static str> {
    let root = find(data, owner, id).ok_or("physical item not found")?;
    if root.revision != expected {
        return Err("physical item changed; reload before saving");
    }
    let group = root
        .loans
        .iter()
        .rev()
        .find(|l| l.returned.is_none())
        .ok_or("physical item is not on loan")?
        .group
        .clone();
    let ids = subtree(data, owner, id);
    let mut rows = data.clone();
    for row in rows
        .iter_mut()
        .filter(|r| r.owner == owner && ids.contains(&r.id))
    {
        if let Some(loan) = row
            .loans
            .iter_mut()
            .find(|l| l.group == group && l.returned.is_none())
        {
            loan.returned = Some(date.clone());
            revise(row, now)?;
        } else if !group.is_empty()
            && row
                .loans
                .iter()
                .any(|l| l.group == group && l.returned.as_ref().is_some_and(|d| d > &date))
        {
            return Err("a box cannot be returned before its components");
        }
    }
    // Old standalone loans have no group. Never infer a relationship between them.
    if !group.is_empty() {
        close_containers(&mut rows, owner, root.item.parent(), &group, now)?;
    }
    validate(&rows)?;
    *data = rows;
    find(data, owner, id)
        .cloned()
        .ok_or("physical item not found")
}

// A returned sub-box counts as one child of the next enclosing box. Only
// follow this branch and this loan group, even when sibling boxes are on loan.
fn close_containers<I: InventoryItem>(
    rows: &mut [Record<I>],
    owner: &str,
    parent: Option<&str>,
    group: &str,
    now: u64,
) -> Result<(), &'static str> {
    let mut next = parent.map(str::to_owned);
    while let Some(id) = next {
        let mut latest = None;
        for child in rows
            .iter()
            .filter(|r| r.owner == owner && r.item.parent() == Some(&id))
        {
            let Some(loan) = child.loans.last().filter(|l| l.group == group) else {
                continue;
            };
            let Some(date) = loan.returned.as_ref() else {
                return Ok(());
            };
            latest = latest.max(Some(date));
        }
        let Some(returned) = latest.cloned() else {
            break;
        };
        let row = rows
            .iter_mut()
            .find(|r| r.owner == owner && r.id == id)
            .ok_or("physical parent not found in this account")?;
        let Some(loan) = row
            .loans
            .last_mut()
            .filter(|l| l.group == group && l.returned.is_none())
        else {
            break;
        };
        loan.returned = Some(returned);
        revise(row, now)?;
        next = row.item.parent().map(str::to_owned);
    }
    Ok(())
}
