//! Read-only cards for canonical recordings, works, release groups and sourced people.
use super::*;
use aede_core::musicbrainz::{id_key, same_id};
use aede_core::sources::{SourcedWorkLink, SourcedWorkParentLink};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::cmp::Reverse;

const PREVIEW: usize = 100;

#[path = "catalog_member_participations.rs"]
mod member_participations;
#[path = "catalog_relation_browser.rs"]
pub(super) mod relations;
#[path = "catalog_music_search.rs"]
pub(crate) mod search;

#[cfg(test)]
#[path = "catalog_music_identity_test_support.rs"]
mod identity_test_support;
#[cfg(test)]
#[path = "catalog_music_identity_tests.rs"]
mod identity_tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MusicQuery {
    #[serde(rename = "ref")]
    reference: String,
    offset: Option<usize>,
    group: Option<String>,
    revision: Option<String>,
}

pub(super) async fn detail(
    State(state): State<ApiState>,
    query: Result<Query<MusicQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(query) = query.map_err(|rejection| invalid_query(rejection.body_text()))?;
    bounded_text(&query.reference, "ref", MAX_REFERENCE_BYTES)?;
    let offset = query.offset.unwrap_or_default();
    if offset > 1_000_000
        || query.revision.as_ref().is_some_and(|revision| {
            revision.len() != 16 || !revision.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        || (query.group.is_none() && query.revision.is_some())
    {
        return Err(invalid_query("invalid music group page"));
    }
    if query.group.is_some() && offset > 0 && query.revision.is_none() {
        return Err(invalid_query(
            "provide the revision of the previous music group page",
        ));
    }
    let requested = EntityRef::parse_token(&query.reference)
        .filter(|entity| {
            if query.offset.is_some() && query.group.is_none() {
                return entity.kind == EntityKind::Artist;
            }
            matches!(
                entity.kind,
                EntityKind::Recording | EntityKind::Work | EntityKind::ReleaseGroup
            ) || (entity.kind == EntityKind::Artist
                && entity
                    .key
                    .strip_prefix("mbid:")
                    .is_some_and(aede_core::musicbrainz::valid_id))
        })
        .ok_or_else(|| invalid_query("provide a reference for the requested music view"))?;
    crate::inspection::inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        if let Some(offset) = query.offset.filter(|_| query.group.is_none()) {
            let sources = crate::inspection::held_sources(state)?;
            let mut value = member_participations::page(catalog, &sources, &requested, offset)?;
            contributor_portraits::attach(state, &requested, &mut value);
            return Ok(value);
        }
        if requested.kind == EntityKind::ReleaseGroup {
            return page_groups(release_group(catalog, &requested)?, &query);
        }
        let sources = crate::inspection::held_sources(state)?;
        let value = match requested.kind {
            EntityKind::Recording => recording(catalog, &sources, &requested),
            EntityKind::Work => work(catalog, &sources, &requested),
            EntityKind::Artist => {
                let mut value = contributor(catalog, &sources, &requested)?;
                contributor_portraits::attach(state, &requested, &mut value);
                Ok(value)
            }
            _ => Err(missing()),
        }?;
        page_groups(value, &query)
    })
    .await
}

fn missing() -> ApiError {
    error(
        StatusCode::NOT_FOUND,
        "music_entity_not_found",
        "no matching musical entity in this catalogue",
    )
}

fn card(reference: &EntityRef, title: &str, mbid: Option<&str>, groups: Vec<Value>) -> Value {
    json!({"reference": reference.to_token(), "title":title, "mbid":mbid, "groups":groups})
}

fn group(kind: &str, rows: Vec<Value>) -> Value {
    let total = rows.len();
    json!({"kind":kind,"items":rows,"total":total})
}

/// All groups keep their first page; an explicit group advances independently.
fn page_groups(mut value: Value, query: &MusicQuery) -> Result<Value, ApiError> {
    use std::hash::{Hash, Hasher};
    let groups = value["groups"].as_array_mut().ok_or_else(missing)?;
    if query
        .group
        .as_ref()
        .is_some_and(|name| !groups.iter().any(|g| g["kind"].as_str() == Some(name)))
    {
        return Err(invalid_query("unknown group for this musical entity"));
    }
    for group in groups {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        group["items"].to_string().hash(&mut hash);
        let revision = format!("{:016x}", hash.finish());
        let selected = query.group.as_deref() == group["kind"].as_str();
        if selected
            && query
                .revision
                .as_ref()
                .is_some_and(|expected| !expected.eq_ignore_ascii_case(&revision))
        {
            return Err(error(
                StatusCode::CONFLICT,
                "music_group_changed",
                "musical group changed; reload its first page",
            ));
        }
        let offset = if selected {
            query.offset.unwrap_or(0)
        } else {
            0
        };
        let rows = group["items"].as_array_mut().ok_or_else(missing)?;
        let page = rows
            .drain(..)
            .skip(offset)
            .take(PREVIEW)
            .collect::<Vec<_>>();
        group["items"] = json!(page);
        group["offset"] = json!(offset);
        group["limit"] = json!(PREVIEW);
        group["revision"] = json!(revision);
    }
    Ok(value)
}

#[cfg(test)]
#[path = "catalog_music_pages_tests.rs"]
mod page_tests;

fn row(reference: &EntityRef, title: &str, detail: String) -> Value {
    json!({"reference":reference.to_token(),"title":title,"detail":detail})
}

fn named(catalog: &Catalog, kind: EntityKind, id: Id) -> Option<Value> {
    let reference = EntityRef::of(catalog, kind, id)?;
    let title = entity_name(catalog, kind, id)?;
    let details = match kind {
        EntityKind::Track => catalog
            .track(id)?
            .release_id
            .and_then(|id| catalog.release(id))
            .map(|release| release.title.clone())
            .unwrap_or_default(),
        EntityKind::Release => {
            let release = catalog.release(id)?;
            [&release.date, &release.media, &release.catalog_number]
                .into_iter()
                .filter_map(|value| value.as_deref())
                .filter(|value| !value.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        }
        EntityKind::Recording => catalog.recording(id)?.isrc.clone().unwrap_or_default(),
        _ => String::new(),
    };
    Some(row(&reference, title, details))
}

fn work_row(mbid: &str, title: &str) -> Value {
    row(
        &EntityRef {
            kind: EntityKind::Work,
            key: mbid.into(),
        },
        if title.trim().is_empty() { mbid } else { title },
        String::new(),
    )
}

fn work_titles<'a>(
    catalog: &'a Catalog,
    links: &'a [SourcedWorkLink],
    accepts: impl Fn(&str) -> bool,
) -> BTreeMap<Cow<'a, str>, &'a str> {
    let mut sourced = BTreeMap::new();
    for link in links.iter().filter(|link| link.trusted) {
        let direct = std::iter::once((false, &link.work.mbid, &link.work.title));
        let parents = link
            .work
            .parents
            .iter()
            .map(|parent| (true, &parent.mbid, &parent.title));
        for (is_parent, mbid, title) in direct.chain(parents) {
            if title.trim().is_empty() {
                continue;
            }
            let key = id_key(mbid);
            if !accepts(key.as_ref()) {
                continue;
            }
            let candidate = (is_parent, Reverse(link.fetched_at), title.as_str());
            let best = sourced.entry(key).or_insert(candidate);
            *best = (*best).min(candidate);
        }
    }
    let mut titles: BTreeMap<_, _> = sourced
        .into_iter()
        .map(|(id, (_, _, title))| (id, title))
        .collect();
    // A duplicated legacy identity cannot choose one local row's wording.
    let mut local = BTreeMap::<Cow<'a, str>, Option<&'a str>>::new();
    for work in &catalog.works {
        let key = id_key(&work.mbid);
        if !accepts(key.as_ref()) {
            continue;
        }
        local
            .entry(key)
            .and_modify(|title| *title = None)
            .or_insert(Some(work.title.as_str()));
    }
    titles.extend(local.into_iter().filter_map(|(id, title)| {
        title
            .filter(|title| !title.trim().is_empty())
            .map(|title| (id, title))
    }));
    titles
}

fn recordings(catalog: &Catalog, ids: impl Iterator<Item = Id>) -> Vec<Value> {
    ids.collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|id| named(catalog, EntityKind::Recording, id))
        .collect()
}

fn work(catalog: &Catalog, sources: &Sources, requested: &EntityRef) -> Result<Value, ApiError> {
    let links = sources.observed_work_links(catalog);
    let identity = requested.key.as_str();
    let observed = || {
        links
            .iter()
            .filter(|link| link.trusted && same_id(&link.work.mbid, identity))
    };
    let performances = || {
        observed()
            .filter(|link| link.asserts_performance())
            .map(|link| link.recording_id)
    };
    if let Some(ambiguous) = super::ambiguous_musicbrainz_identity(catalog, requested) {
        let local: BTreeSet<_> = catalog
            .works
            .iter()
            .filter(|work| same_id(&work.mbid, &requested.key))
            .flat_map(|work| work.recording_ids.iter().copied())
            .collect();
        let confirmed: BTreeSet<_> = performances().collect();
        // A source-only view must account for every ambiguous local row;
        // otherwise it would silently present a partial or empty result.
        if confirmed.is_empty() || !local.is_subset(&confirmed) {
            return Err(ambiguous);
        }
    }
    let family = sources.work_parent_links(catalog);
    let titles = work_titles(catalog, &links, |_| true);
    let direct = requested.resolve(catalog).and_then(|id| catalog.work(id));
    let parents = family
        .iter()
        .filter(|link| link.trusted && same_id(&link.child_mbid, identity));
    let children = family
        .iter()
        .filter(|link| link.trusted && same_id(&link.parent.mbid, identity));
    let title = titles
        .get(id_key(identity).as_ref())
        .copied()
        .or_else(|| {
            (direct.is_some()
                || observed().next().is_some()
                || parents.clone().next().is_some()
                || children.clone().next().is_some())
            .then_some(identity)
        })
        .ok_or_else(missing)?;
    let mut parent_rows = BTreeMap::<_, &str>::new();
    for link in parents {
        let mbid = link.parent.mbid.as_str();
        let retained = parent_rows.entry(id_key(mbid)).or_insert(mbid);
        *retained = (*retained).min(mbid);
    }
    let movement_rows = movements(children, &titles);
    let recordings = recordings(
        catalog,
        direct
            .into_iter()
            .flat_map(|work| work.recording_ids.iter().copied())
            .chain(performances()),
    );
    let mut value = card(
        requested,
        title,
        Some(identity),
        vec![
            group(
                "parents",
                parent_rows
                    .into_iter()
                    .map(|(key, id)| work_row(id, titles.get(key.as_ref()).copied().unwrap_or(id)))
                    .collect(),
            ),
            group("movements", movement_rows),
            group("recordings", recordings),
        ],
    );
    value["external_credits"] = json!(credit_rows(
        catalog,
        sources,
        requested.kind,
        direct.map(|work| work.id),
        |link| link
            .work
            .as_ref()
            .is_some_and(|work| same_id(&work.mbid, identity))
    ));
    Ok(value)
}

fn movements<'a>(
    links: impl Iterator<Item = &'a SourcedWorkParentLink>,
    titles: &BTreeMap<Cow<'_, str>, &str>,
) -> Vec<Value> {
    let priority = |link: &'a SourcedWorkParentLink| {
        (
            Reverse(link.fetched_at),
            link.parent.order.is_none(),
            link.parent.order,
            link.child_title.trim().is_empty(),
            link.child_title.as_str(),
            link.child_mbid.as_str(),
        )
    };
    let mut children = BTreeMap::new();
    for link in links {
        let entry = children.entry(id_key(&link.child_mbid)).or_insert(link);
        let current = *entry;
        if priority(link) < priority(current) {
            *entry = link;
        }
    }
    let mut children: Vec<_> = children.into_iter().collect();
    children.sort_by(|(left_id, left), (right_id, right)| {
        (
            left.parent.order.is_none(),
            left.parent.order,
            titles
                .get(left_id.as_ref())
                .copied()
                .unwrap_or(&left.child_mbid),
            left_id,
        )
            .cmp(&(
                right.parent.order.is_none(),
                right.parent.order,
                titles
                    .get(right_id.as_ref())
                    .copied()
                    .unwrap_or(&right.child_mbid),
                right_id,
            ))
    });
    children
        .into_iter()
        .map(|(key, link)| {
            let title = titles
                .get(key.as_ref())
                .copied()
                .unwrap_or(&link.child_mbid);
            work_row(&link.child_mbid, title)
        })
        .collect()
}

fn recording(
    catalog: &Catalog,
    sources: &Sources,
    requested: &EntityRef,
) -> Result<Value, ApiError> {
    let recording = requested
        .resolve(catalog)
        .and_then(|id| catalog.recording(id))
        .ok_or_else(|| {
            super::ambiguous_musicbrainz_identity(catalog, requested).unwrap_or_else(missing)
        })?;
    let links = sources.observed_work_links(catalog);
    let mut works = BTreeMap::<_, &str>::new();
    for link in links.iter().filter(|link| {
        link.trusted && link.recording_id == recording.id && link.asserts_performance()
    }) {
        let mbid = link.work.mbid.as_str();
        let retained = works.entry(id_key(mbid)).or_insert(mbid);
        *retained = (*retained).min(mbid);
    }
    works.extend(
        recording
            .work_ids
            .iter()
            .filter_map(|&id| catalog.work(id))
            .map(|work| (id_key(&work.mbid), work.mbid.as_str())),
    );
    let titles = work_titles(catalog, &links, |id| works.contains_key(id));
    let mut value = card(
        requested,
        &recording.title,
        recording.mbid.as_deref(),
        vec![
            group(
                "tracks",
                recording
                    .track_ids
                    .iter()
                    .filter_map(|&id| named(catalog, EntityKind::Track, id))
                    .collect(),
            ),
            group(
                "works",
                works
                    .into_iter()
                    .map(|(key, id)| work_row(id, titles.get(key.as_ref()).copied().unwrap_or(id)))
                    .collect(),
            ),
        ],
    );
    value["isrc"] = json!(recording.isrc);
    value["external_credits"] = json!(credit_rows(
        catalog,
        sources,
        requested.kind,
        Some(recording.id),
        |link| link.work.is_none() && link.recording_id == recording.id
    ));
    Ok(value)
}

fn credit_rows(
    catalog: &Catalog,
    sources: &Sources,
    kind: EntityKind,
    id: Option<Id>,
    accepts: impl Fn(&sources::SourcedCreditLink) -> bool,
) -> Vec<Value> {
    let links = sources.credit_links(catalog);
    super::credits::external_rows(
        catalog,
        sources,
        kind,
        id,
        links
            .iter()
            .filter(|link| link.trusted && !link.excluded && accepts(link))
            .map(|link| {
                (
                    &link.credit,
                    link.source.as_str(),
                    link.fetched_at,
                    link.work.as_ref(),
                )
            }),
    )
    .into_iter()
    .take(PREVIEW)
    .collect()
}

fn release_group(catalog: &Catalog, requested: &EntityRef) -> Result<Value, ApiError> {
    let release = requested
        .resolve(catalog)
        .and_then(|id| catalog.release_group(id))
        .ok_or_else(|| {
            super::ambiguous_musicbrainz_identity(catalog, requested).unwrap_or_else(missing)
        })?;
    let mut releases: Vec<_> = release
        .release_ids
        .iter()
        .filter_map(|&id| catalog.release(id))
        .collect();
    releases.sort_by_key(|release| (release.date.is_none(), release.date.as_deref(), release.id));
    releases.dedup_by_key(|release| release.id);
    Ok(card(
        requested,
        &release.title,
        Some(&release.mbid),
        vec![group(
            "editions",
            releases
                .into_iter()
                .filter_map(|release| named(catalog, EntityKind::Release, release.id))
                .collect(),
        )],
    ))
}

fn contributor(
    catalog: &Catalog,
    sources: &Sources,
    requested: &EntityRef,
) -> Result<Value, ApiError> {
    let mbid = requested.key.strip_prefix("mbid:").ok_or_else(missing)?;
    let Some(artist) = aede_core::contributors::sourced_by_mbid(catalog, sources, mbid) else {
        let name = member_name(catalog, sources, mbid).ok_or_else(missing)?;
        return Ok(card(requested, &name, Some(mbid), vec![]));
    };
    let mut editions: BTreeSet<_> = artist.release_ids.into_iter().collect();
    for &recording in &artist.recording_ids {
        editions.extend(
            catalog
                .tracks_of_recording(recording)
                .into_iter()
                .filter_map(|track| catalog.track(track)?.release_id),
        );
    }
    let links = sources.observed_work_links(catalog);
    let works = work_titles(catalog, &links, |_| true);
    let mut value = card(
        requested,
        &artist.name,
        Some(&artist.mbid),
        vec![
            group(
                "recordings",
                recordings(catalog, artist.recording_ids.into_iter()),
            ),
            group(
                "works",
                artist
                    .work_mbids
                    .iter()
                    .map(|id| {
                        let title = works.get(id_key(id).as_ref()).copied().unwrap_or(id);
                        work_row(id, title)
                    })
                    .collect(),
            ),
            group(
                "editions",
                editions
                    .into_iter()
                    .filter_map(|id| named(catalog, EntityKind::Release, id))
                    .collect(),
            ),
        ],
    );
    let mut roles: BTreeSet<_> = sources
        .credit_links(catalog)
        .into_iter()
        .filter(|link| link.trusted && !link.excluded && same_id(&link.credit.artist_mbid, mbid))
        .map(|link| link.credit.role)
        .collect();
    roles.extend(
        sources
            .edition_credit_links(catalog)
            .into_iter()
            .filter(|link| {
                link.trusted && !link.excluded && same_id(&link.credit.artist_mbid, mbid)
            })
            .map(|link| link.credit.role),
    );
    value["roles"] = json!(roles);
    Ok(value)
}

fn member_name(catalog: &Catalog, sources: &Sources, mbid: &str) -> Option<String> {
    sources
        .membership_links(catalog)
        .into_iter()
        .filter(|link| {
            link.trusted
                && link.source == sources::MUSICBRAINZ
                && same_id(&link.membership.mbid, mbid)
        })
        .max_by_key(|link| link.fetched_at)
        .map(|link| link.membership.name)
}

pub(crate) fn known_contributor(catalog: &Catalog, sources: &Sources, mbid: &str) -> bool {
    super::credit_artists::CreditArtists::new(catalog, sources)
        .exact(mbid)
        .is_some()
        || aede_core::contributors::sourced_by_mbid(catalog, sources, mbid).is_some()
        || member_name(catalog, sources, mbid).is_some()
}
