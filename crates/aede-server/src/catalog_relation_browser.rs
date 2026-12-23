//! A bounded neighbourhood of an exact musical identity, with navigable evidence.
use super::*;

const GROUP_LIMIT: usize = 50;
const COLLABORATORS: usize = 16;

#[cfg(test)]
#[path = "catalog_relation_identity_tests.rs"]
mod identity_tests;

pub(in crate::catalog_commands) async fn detail(
    State(state): State<ApiState>,
    query: Result<Query<SelectionQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(query) = query.map_err(|rejection| invalid_query(rejection.body_text()))?;
    if query.metadata_only.is_some() || query.full_relations.is_some() {
        return Err(invalid_query(
            "metadata_only and full_relations are not supported for relations",
        ));
    }
    let token = query
        .reference
        .as_deref()
        .ok_or_else(|| invalid_query("provide ref"))?;
    bounded_text(token, "ref", MAX_REFERENCE_BYTES)?;
    let requested = EntityRef::parse_token(token)
        .filter(|r| r.kind != EntityKind::Genre && query.name.is_none())
        .ok_or_else(|| invalid_query("provide one supported musical reference"))?;
    crate::inspection::inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let sources = if matches!(requested.kind, EntityKind::Label | EntityKind::ReleaseGroup) {
            Sources::default()
        } else {
            crate::inspection::held_sources(state)?
        };
        project(catalog, &sources, &requested)
    })
    .await
}

#[derive(Default)]
struct Links {
    items: Vec<Value>,
    truncated: bool,
}

impl Links {
    fn add(
        &mut self,
        row: &Value,
        reason: &str,
        detail: Option<&str>,
        source: Option<&str>,
        evidence: &[Value],
    ) {
        let (Some(reference), Some(title)) = (row["reference"].as_str(), row["title"].as_str())
        else {
            return;
        };
        self.items.push(json!({
            "reference":reference, "title":title, "reason":reason,
            "detail":detail.or_else(|| row["detail"].as_str()).or_else(|| row["album_title"].as_str()).unwrap_or_default(),
            "source":source, "evidence":evidence,
        }));
    }

    fn named(
        &mut self,
        catalog: &Catalog,
        kind: EntityKind,
        ids: impl IntoIterator<Item = Id>,
        reason: &str,
    ) {
        for (i, id) in ids.into_iter().enumerate() {
            if i == GROUP_LIMIT {
                self.truncated = true;
                break;
            }
            if let Some(row) = named(catalog, kind, id) {
                self.add(&row, reason, None, None, &[]);
            }
        }
    }

    fn rows(&mut self, page: &Value, reason: &str) {
        if let Some(rows) = page["items"].as_array() {
            self.truncated |= page["total"].as_u64().unwrap_or_default() > GROUP_LIMIT as u64;
            for row in rows.iter().take(GROUP_LIMIT) {
                let detail = row["roles"]
                    .as_array()
                    .or_else(|| row["qualifiers"].as_array())
                    .map(|values| {
                        row["album_title"]
                            .as_str()
                            .into_iter()
                            .chain(values.iter().filter_map(Value::as_str))
                            .collect::<Vec<_>>()
                            .join(" · ")
                    });
                self.add(row, reason, detail.as_deref(), None, &[]);
            }
        }
    }

    fn credits(&mut self, rows: &Value, reason: &str) {
        if let Some(rows) = rows.as_array() {
            let mut count = 0;
            for credit in rows {
                let reference = credit["reference"]
                    .as_str()
                    .or_else(|| credit["contributor"]["reference"].as_str());
                let Some(reference) = reference else { continue };
                if count == GROUP_LIMIT {
                    self.truncated = true;
                    break;
                }
                count += 1;
                let title = credit["credited_as"]
                    .as_str()
                    .or_else(|| credit["name"].as_str());
                let instruments = credit["attributes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|attribute| {
                        attribute["credited_as"]
                            .as_str()
                            .or_else(|| attribute["name"].as_str())
                    });
                let detail = credit["role"]
                    .as_str()
                    .into_iter()
                    .chain(instruments)
                    .collect::<Vec<_>>()
                    .join(" · ");
                let work = &credit["work"];
                let reason = if reason == "recording_credits" && work.is_object() {
                    "work_credits"
                } else {
                    reason
                };
                let evidence = if work["reference"].is_string() {
                    std::slice::from_ref(work)
                } else {
                    &[]
                };
                self.add(
                    &json!({"reference":reference,"title":title}),
                    reason,
                    Some(&detail),
                    credit["source"].as_str(),
                    evidence,
                );
            }
        }
    }
}

fn membership_detail<'a>(
    role: &'a str,
    attributes: impl Iterator<Item = &'a str>,
    began: Option<&str>,
    ended: Option<&str>,
    over: Option<bool>,
) -> String {
    let dates = match (began, ended, over) {
        (Some(start), Some(end), _) => format!("{start} – {end}"),
        (Some(start), None, Some(false)) => format!("{start} –"),
        (Some(start), None, Some(true)) => format!("{start} – ?"),
        (Some(date), None, None) => format!("started {date}"),
        (None, Some(date), _) => format!("ended {date}"),
        (None, None, Some(false)) => "ongoing".into(),
        (None, None, Some(true)) => "ended (date unknown)".into(),
        (None, None, None) => String::new(),
    };
    let credit = std::iter::once(role)
        .chain(attributes)
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    [credit, dates]
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn project(catalog: &Catalog, sources: &Sources, requested: &EntityRef) -> Result<Value, ApiError> {
    let mut links = Links::default();
    let local = if let (EntityKind::Artist, Some(mbid)) =
        (requested.kind, requested.key.strip_prefix("mbid:"))
    {
        super::super::credit_artists::CreditArtists::new(catalog, sources).exact(mbid)
    } else {
        requested.resolve(catalog)
    };
    let title = match (requested.kind, local) {
        (EntityKind::Artist, Some(id)) => {
            artist_links(catalog, sources, id, &mut links);
            entity_name(catalog, requested.kind, id)
                .ok_or_else(missing)?
                .to_owned()
        }
        (EntityKind::Release, Some(id)) => {
            let release = catalog.release(id).ok_or_else(missing)?;
            links.named(
                catalog,
                EntityKind::Artist,
                release.album_artist_id,
                "principal_artist",
            );
            links.named(
                catalog,
                EntityKind::Track,
                release.track_ids.iter().copied(),
                "album_tracks",
            );
            links.named(
                catalog,
                EntityKind::Label,
                release.label_ids.iter().copied(),
                "labels",
            );
            links.named(
                catalog,
                EntityKind::ReleaseGroup,
                release.release_group_id,
                "release_group",
            );
            let edition = super::super::credits::for_edition(catalog, sources, requested)?;
            links.credits(&edition["external_credits"], "edition_credits");
            links.credits(&edition["credits"], "edition_credits");
            release.title.clone()
        }
        (EntityKind::Track, Some(id)) => {
            let track = catalog.track(id).ok_or_else(missing)?;
            links.named(catalog, EntityKind::Release, track.release_id, "album");
            links.named(
                catalog,
                EntityKind::Recording,
                [track.recording_id],
                "recording",
            );
            links.credits(
                &json!(crate::catalog::local_credits(
                    catalog,
                    EntityKind::Track,
                    id
                )?),
                "track_credits",
            );
            let credit = super::super::credits::for_track(catalog, sources, requested)?;
            links.credits(&json!(credit.external_credits), "recording_credits");
            let versions = super::super::music_links::versions(catalog, sources, id)?;
            links.rows(&versions["same_recording"], "same_recording");
            links.rows(&versions["same_work"], "same_work");
            track.title.clone()
        }
        (EntityKind::Label, Some(id)) => {
            links.named(
                catalog,
                EntityKind::Release,
                catalog.releases_of_label(id),
                "label_editions",
            );
            entity_name(catalog, requested.kind, id)
                .ok_or_else(missing)?
                .to_owned()
        }
        (EntityKind::Artist, None) => {
            let page = super::member_participations::page(catalog, sources, requested, 0)?;
            let mbid = requested.key.strip_prefix("mbid:").ok_or_else(missing)?;
            sourced_artist_links(catalog, sources, mbid, &mut links);
            if let Some(rows) = page["participations"]["items"].as_array() {
                links.truncated |= page["participations"]["total"].as_u64().unwrap_or_default()
                    > rows.len() as u64;
                for row in rows {
                    links.add(
                        row,
                        if row["kind"] == "album" {
                            "complete_album"
                        } else {
                            "track_contributions"
                        },
                        None,
                        None,
                        &[],
                    );
                }
            }
            page["title"].as_str().ok_or_else(missing)?.to_owned()
        }
        (kind, _) => {
            let card = match kind {
                EntityKind::Recording => recording(catalog, sources, requested)?,
                EntityKind::Work => work(catalog, sources, requested)?,
                EntityKind::ReleaseGroup => release_group(catalog, requested)?,
                _ => return Err(missing()),
            };
            for group in card["groups"].as_array().into_iter().flatten() {
                if let Some(reason) = group["kind"].as_str() {
                    links.rows(group, reason);
                }
            }
            links.credits(
                &card["external_credits"],
                if kind == EntityKind::Work {
                    "work_credits"
                } else {
                    "recording_credits"
                },
            );
            card["title"].as_str().ok_or_else(missing)?.to_owned()
        }
    };
    Ok(
        json!({"reference":requested.to_token(),"title":title,"items":links.items,"truncated":links.truncated}),
    )
}

fn artist_links(catalog: &Catalog, sources: &Sources, id: Id, links: &mut Links) {
    links.named(
        catalog,
        EntityKind::Release,
        catalog.releases_as_album_artist(id),
        "discography",
    );
    let memberships = super::super::music_links::memberships(catalog, sources, id);
    for row in memberships["items"]
        .as_array()
        .into_iter()
        .flatten()
        .take(GROUP_LIMIT)
    {
        let reference = row["reference"]
            .as_str()
            .or_else(|| row["contributor"]["reference"].as_str());
        let Some(reference) = reference else { continue };
        let detail = membership_detail(
            row["role"].as_str().unwrap_or_default(),
            row["attributes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
            row["began"].as_str(),
            row["ended"].as_str(),
            row["over"].as_bool(),
        );
        links.add(
            &json!({"reference":reference,"title":row["name"]}),
            if row["side"] == "member" {
                "members"
            } else {
                "bands"
            },
            Some(&detail),
            row["source"].as_str(),
            &[],
        );
    }
    links.truncated |= memberships["total"].as_u64().unwrap_or_default() > GROUP_LIMIT as u64;
    let contributions = super::super::music_links::contributions(catalog, sources, id);
    links.rows(&contributions["tracks"], "track_contributions");
    links.rows(&contributions["editions"], "edition_credits");
    let neighbours = catalog.neighbours_of_artist(id);
    links.truncated |= neighbours.len() > COLLABORATORS;
    let mut previews = catalog.shared_track_previews(
        id,
        neighbours.iter().take(COLLABORATORS).map(|row| row.0.id),
        3,
    );
    for (artist, _, _) in neighbours.into_iter().take(COLLABORATORS) {
        let evidence = previews
            .remove(&artist.id)
            .into_iter()
            .flatten()
            .filter_map(|track| named(catalog, EntityKind::Track, track))
            .collect::<Vec<_>>();
        if let Some(row) = named(catalog, EntityKind::Artist, artist.id) {
            links.add(&row, "collaborators", None, None, &evidence);
        }
    }
}

fn sourced_artist_links(catalog: &Catalog, sources: &Sources, mbid: &str, links: &mut Links) {
    let editions: BTreeSet<_> = sources
        .edition_credit_links(catalog)
        .into_iter()
        .filter(|link| {
            link.trusted
                && !link.excluded
                && aede_core::musicbrainz::same_id(&link.credit.artist_mbid, mbid)
        })
        .map(|link| (link.release_id, link.credit.role, link.source))
        .collect();
    links.truncated |= editions.len() > GROUP_LIMIT;
    for (id, role, source) in editions.into_iter().take(GROUP_LIMIT) {
        if let Some(row) = named(catalog, EntityKind::Release, id) {
            links.add(&row, "edition_credits", Some(&role), Some(&source), &[]);
        }
    }

    let memberships: BTreeSet<_> = sources
        .membership_links(catalog)
        .into_iter()
        .filter(|link| {
            link.trusted
                && link.source == sources::MUSICBRAINZ
                && aede_core::musicbrainz::same_id(&link.membership.mbid, mbid)
        })
        .map(|link| {
            let row = link.membership;
            (
                link.artist_id,
                match row.side {
                    sources::Side::Player => "bands",
                    sources::Side::Group => "members",
                },
                membership_detail(
                    &row.kind,
                    row.attributes.iter().map(String::as_str),
                    row.began.as_deref(),
                    row.ended.as_deref(),
                    row.over,
                ),
            )
        })
        .collect();
    links.truncated |= memberships.len() > GROUP_LIMIT;
    for (id, reason, detail) in memberships.into_iter().take(GROUP_LIMIT) {
        if let Some(row) = named(catalog, EntityKind::Artist, id) {
            links.add(&row, reason, Some(&detail), Some(sources::MUSICBRAINZ), &[]);
        }
    }
}
