//! One read-only view of every relationship Aède can justify.
//!
//! The catalog contains relationships derived from local tags while the
//! source layer deliberately keeps external relationships attributed and
//! reviewable.  They must not be merged as facts, but exports, annotations and
//! diagnostics need one vocabulary for referring to either kind of edge.  A
//! [`GraphEdge`] is that projection: it keeps provenance and trust while
//! giving the relationship a stable [`RelationRef`].

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Catalog, CreditAttribute, EntityKind, Id};
use crate::sources::{
    Confidence, CreditLink, ReviewDecision, Side, SourcedCreditLink, SourcedEditionCreditLink,
    Sources,
};
use crate::user::{EntityRef, ReferenceIndex};

/// Stable identity of one directed relationship.
///
/// Catalog vector positions never appear here. Endpoints use the same stable
/// references as personal annotations; provenance and the source relationship
/// identifier keep two independent assertions about the same pair distinct.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RelationRef {
    /// Where the directed relationship starts.
    pub source: EntityRef,
    /// Relationship type, such as `performance_of` or `credit:producer`.
    pub kind: String,
    /// Where it ends.
    pub target: EntityRef,
    /// Who asserted or derived it: `tags`, `musicbrainz`, `manual`…
    pub provenance: String,
    /// Stable row key, supplied by the source or derived for an unnumbered membership.
    pub source_id: Option<String>,
}

const MEMBERSHIP_PERIOD_PREFIX: &str = "aede:membership:";

impl RelationRef {
    /// The provider's own row identifier, when present.
    pub fn provider_source_id(&self) -> Option<&str> {
        self.source_id.as_deref().filter(|id| {
            !(self.kind.starts_with("membership:") && id.starts_with(MEMBERSHIP_PERIOD_PREFIX))
        })
    }

    /// Compact stable selector used by the CLI.
    ///
    /// FNV-1a is only a stable display hash, never security or identity. The
    /// CLI still refuses an ambiguous prefix.
    pub fn id(&self) -> String {
        let mut hash = 0xcbf29ce484222325u64;
        for part in [
            self.source.to_token(),
            self.kind.clone(),
            self.target.to_token(),
            self.provenance.clone(),
            self.source_id.clone().unwrap_or_default(),
        ] {
            for byte in part.bytes().chain(std::iter::once(0)) {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x100000001b3);
            }
        }
        format!("{hash:016x}")
    }
}

/// One local or externally sourced relationship ready for display or export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    /// Stable relationship identity.
    pub reference: RelationRef,
    /// Readable name of the source endpoint at projection time.
    pub source_name: String,
    /// Readable name of the target endpoint at projection time.
    pub target_name: String,
    /// Number of local observations summarized by this edge.
    pub weight: u32,
    /// Whether this edge may participate in navigation and queries.
    pub trusted: bool,
    /// A user excluded this specific credit; the original evidence remains.
    pub excluded: bool,
    /// Matching confidence for an external assertion.
    pub confidence: Option<Confidence>,
    /// Explicit source-review decision, if one exists.
    pub review: Option<ReviewDecision>,
    /// Time at which an external assertion was fetched.
    pub fetched_at: Option<u64>,
    /// Stable source identifier of the relationship type, when exposed.
    pub relationship_type_id: Option<String>,
    /// Direction supplied by the external source.
    pub direction: Option<String>,
    /// Exact name used on this relationship rather than the canonical name.
    pub credited_as: Option<String>,
    /// Instruments, qualifiers, and other relationship attributes.
    pub attributes: Vec<CreditAttribute>,
    /// Optional start of the relationship's validity period.
    pub began: Option<String>,
    /// Optional end of the relationship's validity period.
    pub ended: Option<String>,
    /// Whether the source explicitly says the relationship has ended.
    pub over: Option<bool>,
    /// Ordering key supplied by the source.
    pub order: Option<u32>,
}

/// Projects local and sourced relationships into one attributed graph view.
///
/// Repeated observations of the same relationship contribute to its weight.
/// Its display snapshot prefers trusted evidence, then the latest fetch; the
/// original source claims remain available in [`Sources`].
pub fn edges(catalog: &Catalog, sources: &Sources) -> Vec<GraphEdge> {
    let recordings = ReferenceIndex::new(catalog, BTreeSet::from([EntityKind::Recording]));
    let recording =
        |id| EntityRef::recording_with(catalog, id, |reference| recordings.resolve(reference));
    let mut edges = local_edges(catalog, &recording);
    edges.extend(work_edges(catalog, sources, &recording));
    edges.extend(work_parent_edges(catalog, sources));
    edges.extend(credit_edges(catalog, sources, &recording));
    edges.extend(edition_credit_edges(catalog, sources));
    edges.extend(membership_edges(catalog, sources));
    let mut by_reference: BTreeMap<RelationRef, GraphEdge> = BTreeMap::new();
    for edge in edges {
        match by_reference.entry(relation_key(&edge.reference)) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(edge);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let previous = entry.get_mut();
                let weight = previous.weight.saturating_add(edge.weight);
                let priority = (edge.trusted, edge.fetched_at);
                let previous_priority = (previous.trusted, previous.fetched_at);
                if priority > previous_priority
                    || (priority == previous_priority
                        && (&edge.source_name, &edge.target_name, &edge.reference)
                            < (
                                &previous.source_name,
                                &previous.target_name,
                                &previous.reference,
                            ))
                {
                    *previous = edge;
                }
                previous.weight = weight;
            }
        }
    }
    by_reference.into_values().collect()
}

fn endpoint_key(reference: &EntityRef) -> EntityRef {
    let key = match reference.kind {
        EntityKind::Artist => reference
            .key
            .strip_prefix("mbid:")
            .map(|id| format!("mbid:{}", crate::musicbrainz::id_key(id))),
        EntityKind::Recording | EntityKind::Work | EntityKind::ReleaseGroup => {
            Some(crate::musicbrainz::id_key(&reference.key).into_owned())
        }
        _ => None,
    };
    EntityRef::new(reference.kind, key.unwrap_or_else(|| reference.key.clone()))
}

fn relation_key(reference: &RelationRef) -> RelationRef {
    let mut key = reference.clone();
    key.source = endpoint_key(&reference.source);
    key.target = endpoint_key(&reference.target);
    if key.provenance == crate::sources::MUSICBRAINZ {
        key.source_id = key
            .source_id
            .map(|id| crate::musicbrainz::id_key(&id).into_owned());
    }
    key
}

fn local_edges(catalog: &Catalog, recording: &impl Fn(Id) -> Option<EntityRef>) -> Vec<GraphEdge> {
    let reference = |kind, id| match kind {
        EntityKind::Recording => recording(id),
        _ => EntityRef::of(catalog, kind, id),
    };
    let label = |reference: &EntityRef, id| match reference.kind {
        EntityKind::Recording => catalog
            .recording(id)
            .map(|row| row.title.clone())
            .unwrap_or_else(|| reference.key.clone()),
        _ => reference.display_name(catalog),
    };
    catalog
        .relations
        .iter()
        .filter_map(|relation| {
            let source = reference(relation.source_kind, relation.source_id)?;
            let target = reference(relation.target_kind, relation.target_id)?;
            Some(GraphEdge {
                source_name: label(&source, relation.source_id),
                target_name: label(&target, relation.target_id),
                reference: RelationRef {
                    source,
                    kind: relation.kind.clone(),
                    target,
                    provenance: relation.source.clone(),
                    source_id: None,
                },
                weight: relation.weight,
                trusted: true,
                excluded: false,
                confidence: None,
                review: None,
                fetched_at: None,
                relationship_type_id: None,
                direction: None,
                credited_as: None,
                attributes: Vec::new(),
                began: None,
                ended: None,
                over: None,
                order: None,
            })
        })
        .collect()
}

fn work_edges(
    catalog: &Catalog,
    sources: &Sources,
    recording: &impl Fn(Id) -> Option<EntityRef>,
) -> Vec<GraphEdge> {
    sources
        .work_links(catalog)
        .into_iter()
        .filter_map(|link| {
            let source = recording(link.recording_id)?;
            let source_name = catalog.recording(link.recording_id)?.title.clone();
            let target = EntityRef::new(EntityKind::Work, link.work.mbid.clone());
            let target_name = if link.work.title.is_empty() {
                link.work.mbid.clone()
            } else {
                link.work.title.clone()
            };
            Some(GraphEdge {
                reference: RelationRef {
                    source,
                    kind: link
                        .work
                        .relation_type
                        .clone()
                        .unwrap_or_else(|| "performance_of".into()),
                    target,
                    provenance: link.source,
                    source_id: link.work.relation_id.clone(),
                },
                source_name,
                target_name,
                weight: 1,
                trusted: link.trusted,
                excluded: false,
                confidence: Some(link.confidence),
                review: link.review,
                fetched_at: Some(link.fetched_at),
                relationship_type_id: link.work.relation_type_id.clone(),
                direction: link.work.direction.clone(),
                credited_as: None,
                attributes: link.work.attributes,
                began: None,
                ended: None,
                over: None,
                order: None,
            })
        })
        .collect()
}

fn work_parent_edges(catalog: &Catalog, sources: &Sources) -> Vec<GraphEdge> {
    sources
        .work_parent_links(catalog)
        .into_iter()
        .map(|link| GraphEdge {
            reference: RelationRef {
                source: EntityRef::new(EntityKind::Work, link.child_mbid),
                kind: "part_of_work".into(),
                target: EntityRef::new(EntityKind::Work, link.parent.mbid.clone()),
                provenance: link.source,
                source_id: link.parent.relation_id.clone(),
            },
            source_name: link.child_title,
            target_name: link.parent.title,
            weight: 1,
            trusted: link.trusted,
            excluded: false,
            confidence: Some(link.confidence),
            review: link.review,
            fetched_at: Some(link.fetched_at),
            relationship_type_id: link.parent.relation_type_id,
            direction: link.parent.direction,
            credited_as: None,
            attributes: link.parent.attributes,
            began: None,
            ended: None,
            over: None,
            order: link.parent.order,
        })
        .collect()
}

fn credit_edges(
    catalog: &Catalog,
    sources: &Sources,
    recording: &impl Fn(Id) -> Option<EntityRef>,
) -> Vec<GraphEdge> {
    sources
        .credit_links(catalog)
        .into_iter()
        .filter_map(|link| {
            let (source, source_name) =
                artist_endpoint(catalog, &link.credit.artist_mbid, &link.credit.artist_name);
            let (target, target_name) = match &link.work {
                Some(work) => (
                    EntityRef::new(EntityKind::Work, work.mbid.clone()),
                    if work.title.is_empty() {
                        work.mbid.clone()
                    } else {
                        work.title.clone()
                    },
                ),
                None => {
                    let target = recording(link.recording_id)?;
                    let name = catalog.recording(link.recording_id)?.title.clone();
                    (target, name)
                }
            };
            Some(GraphEdge {
                reference: RelationRef {
                    source,
                    kind: format!("credit:{}", link.credit.role),
                    target,
                    provenance: link.source,
                    source_id: link.credit.relation_id.clone(),
                },
                source_name,
                target_name,
                weight: 1,
                trusted: link.trusted,
                excluded: link.excluded,
                confidence: Some(link.confidence),
                review: link.review,
                fetched_at: Some(link.fetched_at),
                relationship_type_id: link.credit.role_id.clone(),
                direction: link.credit.direction.clone(),
                credited_as: link.credit.credited_as.clone(),
                attributes: link.credit.attributes.clone(),
                began: link.credit.began.clone(),
                ended: link.credit.ended.clone(),
                over: link.credit.over,
                order: link.credit.order,
            })
        })
        .collect()
}

fn edition_credit_edges(catalog: &Catalog, sources: &Sources) -> Vec<GraphEdge> {
    sources
        .edition_credit_links(catalog)
        .into_iter()
        .filter_map(|link| {
            let (source, source_name) =
                artist_endpoint(catalog, &link.credit.artist_mbid, &link.credit.artist_name);
            let target = EntityRef::of(catalog, EntityKind::Release, link.release_id)?;
            let target_name = target.display_name(catalog);
            Some(GraphEdge {
                reference: RelationRef {
                    source,
                    kind: format!("credit:{}", link.credit.role),
                    target,
                    provenance: link.source,
                    source_id: link.credit.relation_id,
                },
                source_name,
                target_name,
                weight: 1,
                trusted: link.trusted,
                excluded: link.excluded,
                confidence: Some(link.confidence),
                review: link.review,
                fetched_at: Some(link.fetched_at),
                relationship_type_id: link.credit.role_id,
                direction: link.credit.direction,
                credited_as: link.credit.credited_as,
                attributes: link.credit.attributes,
                began: link.credit.began,
                ended: link.credit.ended,
                over: link.credit.over,
                order: link.credit.order,
            })
        })
        .collect()
}

fn membership_edges(catalog: &Catalog, sources: &Sources) -> Vec<GraphEdge> {
    let mut links = sources.membership_links(catalog);
    // At equal trust and fetch time, prefer the observation from the member,
    // the source endpoint of the projected edge. Keep its original metadata.
    links.sort_by_key(|link| link.membership.side != Side::Group);
    let mut edges: Vec<_> = links
        .into_iter()
        .filter_map(|link| {
            let local = EntityRef::of(catalog, EntityKind::Artist, link.artist_id)?;
            let local_name = local.display_name(catalog);
            let (related, related_name) = link
                .related_artist_id
                .and_then(|id| {
                    let reference = EntityRef::of(catalog, EntityKind::Artist, id)?;
                    let name = reference.display_name(catalog);
                    Some((reference, name))
                })
                .unwrap_or_else(|| {
                    (
                        EntityRef::new(
                            EntityKind::Artist,
                            format!("mbid:{}", link.membership.mbid),
                        ),
                        link.membership.name.clone(),
                    )
                });
            let (source, source_name, target, target_name) = match link.membership.side {
                Side::Player => (related, related_name, local, local_name),
                Side::Group => (local, local_name, related, related_name),
            };
            let member = &link.membership;
            let source_id = member
                .relation_id
                .clone()
                .filter(|id| !id.trim().is_empty())
                .or_else(|| {
                    if member.began.is_none()
                        && member.ended.is_none()
                        && member.attributes.is_empty()
                    {
                        return None;
                    }
                    // Opposite views of the same spell share endpoints, dates and
                    // attributes. Keep a stable key even when there is no provider ID.
                    let attributes: std::collections::BTreeSet<_> =
                        member.attributes.iter().collect();
                    let period = serde_json::json!([
                        member.began.as_deref(),
                        member.ended.as_deref(),
                        attributes
                    ]);
                    Some(format!("{MEMBERSHIP_PERIOD_PREFIX}{period}"))
                });
            Some(GraphEdge {
                reference: RelationRef {
                    source,
                    kind: format!("membership:{}", link.membership.kind),
                    target,
                    provenance: link.source,
                    source_id,
                },
                source_name,
                target_name,
                weight: 1,
                trusted: link.trusted,
                excluded: false,
                confidence: Some(link.confidence),
                review: link.review,
                fetched_at: Some(link.fetched_at),
                relationship_type_id: link.membership.role_id.clone(),
                direction: link.membership.direction.clone(),
                credited_as: link.membership.credited_as.clone(),
                attributes: link
                    .membership
                    .attributes
                    .iter()
                    .map(|name| CreditAttribute {
                        id: None,
                        name: name.clone(),
                        value: None,
                        credited_as: None,
                    })
                    .collect(),
                began: link.membership.began.clone(),
                ended: link.membership.ended.clone(),
                over: link.membership.over,
                order: None,
            })
        })
        .collect();
    // Keep the original selector for an unambiguous period. When its two
    // explicit ended states disagree, split them without guessing which
    // state an observation with no flag described.
    let mut states = BTreeMap::new();
    for (edge, over) in edges.iter().filter_map(|edge| {
        edge.over
            .filter(|_| edge.reference.provider_source_id().is_none())
            .map(|over| (edge, over))
    }) {
        states
            .entry(relation_key(&edge.reference))
            .and_modify(|(first, conflicts)| *conflicts |= *first != over)
            .or_insert((over, false));
    }
    for edge in &mut edges {
        if let Some(over) = edge.over
            && edge.reference.provider_source_id().is_none()
            && states
                .get(&relation_key(&edge.reference))
                .is_some_and(|(_, conflicts)| *conflicts)
        {
            let key = edge
                .reference
                .source_id
                .as_deref()
                .unwrap_or(MEMBERSHIP_PERIOD_PREFIX);
            edge.reference.source_id = Some(format!("{key}:over:{over}"));
        }
    }
    edges
}

/// Stable selector for a recording/work credit, shared with exclusions.
pub(crate) fn credit_reference(catalog: &Catalog, link: &SourcedCreditLink) -> Option<RelationRef> {
    let (source, _) = artist_endpoint(catalog, &link.credit.artist_mbid, &link.credit.artist_name);
    let target = match &link.work {
        Some(work) => EntityRef::new(EntityKind::Work, work.mbid.clone()),
        None => EntityRef::of(catalog, EntityKind::Recording, link.recording_id)?,
    };
    Some(RelationRef {
        source,
        kind: format!("credit:{}", link.credit.role),
        target,
        provenance: link.source.clone(),
        source_id: link.credit.relation_id.clone(),
    })
}

/// Stable selector for an edition credit, never projected onto recordings.
pub(crate) fn edition_credit_reference(
    catalog: &Catalog,
    link: &SourcedEditionCreditLink,
) -> Option<RelationRef> {
    let (source, _) = artist_endpoint(catalog, &link.credit.artist_mbid, &link.credit.artist_name);
    Some(RelationRef {
        source,
        kind: format!("credit:{}", link.credit.role),
        target: EntityRef::of(catalog, EntityKind::Release, link.release_id)?,
        provenance: link.source.clone(),
        source_id: link.credit.relation_id.clone(),
    })
}

pub(crate) fn same_credit_relation(
    catalog: &Catalog,
    held: &RelationRef,
    current: &RelationRef,
) -> bool {
    let same_endpoint = |left: &EntityRef, right: &EntityRef| {
        endpoint_key(left) == endpoint_key(right)
            || (left.kind == right.kind
                && left
                    .resolve(catalog)
                    .is_some_and(|id| right.resolve(catalog) == Some(id)))
    };
    held.kind == current.kind
        && held.provenance == current.provenance
        && (held.source_id == current.source_id
            || (held.provenance == crate::sources::MUSICBRAINZ
                && held
                    .source_id
                    .as_deref()
                    .zip(current.source_id.as_deref())
                    .is_some_and(|(left, right)| crate::musicbrainz::same_id(left, right))))
        && same_endpoint(&held.source, &current.source)
        && same_endpoint(&held.target, &current.target)
}

pub(crate) fn canonical_credit_relation(
    catalog: &Catalog,
    mut relation: RelationRef,
) -> RelationRef {
    if relation.source.kind == EntityKind::Artist
        && let Some(artist_id) = relation.source.resolve(catalog)
        && let Some(mbid) = catalog
            .artist(artist_id)
            .and_then(|artist| artist.mbid.as_deref())
            .filter(|mbid| !mbid.trim().is_empty())
    {
        let canonical = EntityRef::new(EntityKind::Artist, format!("mbid:{mbid}"));
        // Shared homonyms can leave several local rows carrying the same MBID.
        if canonical.resolve(catalog) == Some(artist_id) {
            relation.source = canonical;
        }
    }
    relation
}

/// Artist endpoint used by graph credits and source-backed navigation.
/// A named credit without an identifier retains the graph's exact local-name policy.
pub fn credit_artist_reference(catalog: &Catalog, credit: &CreditLink) -> EntityRef {
    artist_endpoint(catalog, &credit.artist_mbid, &credit.artist_name).0
}

pub(crate) fn credit_artist_name_key(name: &str) -> String {
    crate::text::SearchText::new(name)
        .map(crate::text::SearchText::into_key)
        .unwrap_or_default()
}

fn artist_endpoint(catalog: &Catalog, mbid: &str, name: &str) -> (EntityRef, String) {
    if mbid.is_empty() {
        let key = credit_artist_name_key(name);
        let mut matches = catalog
            .artists
            .iter()
            .filter(|artist| !key.is_empty() && artist.key == key);
        if let Some(artist) = matches.next()
            && matches.next().is_none()
            && let Some(reference) = EntityRef::of(catalog, EntityKind::Artist, artist.id)
        {
            return (reference, artist.name.clone());
        }
        return (
            EntityRef::new(EntityKind::Artist, format!("manual:{key}")),
            name.to_string(),
        );
    }
    let external = EntityRef::new(EntityKind::Artist, format!("mbid:{mbid}"));
    if let Some(artist) = external.resolve(catalog).and_then(|id| catalog.artist(id))
        && let Some(reference) = EntityRef::of(catalog, EntityKind::Artist, artist.id)
    {
        return (reference, artist.name.clone());
    }
    (external, name.to_string())
}

/// Finds a relationship by its full ID or an unambiguous prefix.
pub fn select(edges: &[GraphEdge], selector: &str) -> Result<GraphEdge, String> {
    let selector = selector.trim().to_ascii_lowercase();
    if selector.is_empty() {
        return Err("a relation ID is required; run aede relations to list them".into());
    }
    let mut found = edges
        .iter()
        .filter(|edge| edge.reference.id().starts_with(&selector));
    let Some(edge) = found.next() else {
        return Err(format!(
            "no relation starts with \"{selector}\"; run aede relations for the current list"
        ));
    };
    if found.next().is_some() {
        return Err(format!(
            "relation ID \"{selector}\" is ambiguous; copy more characters from aede relations"
        ));
    }
    Ok(edge.clone())
}

#[cfg(test)]
#[path = "graph_tests.rs"]
mod tests;
