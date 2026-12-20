//! Album windows and whole-discography publication counts share the same classification.
use super::*;
use aede_core::model::Release;
use aede_core::release_types::{ReleaseCategory, categories_for_releases};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
pub(super) struct DiscographyPage {
    #[serde(flatten)]
    page: Page<Value>,
    categories: BTreeMap<&'static str, usize>,
    contributions: ContributionPage,
    principal: bool,
}

#[derive(Serialize)]
struct ContributionPage {
    items: Vec<Value>,
    total: usize,
    offset: usize,
}

#[cfg(test)]
#[path = "presentation_discography_tests.rs"]
mod tests;

pub(super) fn read_preferred(
    state: &ApiState,
    query: &mut CataloguePaging,
    offset: usize,
    limit: usize,
    preferred: &[EntityRef],
) -> Result<DiscographyPage, ApiError> {
    let invalid = || invalid_query("invalid artist discography selection");
    if query.discography.take() != Some(true) || limit > 100 {
        return Err(invalid());
    }
    let reference = query
        .artist
        .take()
        .filter(|token| token.len() <= MAX_REFERENCE_BYTES)
        .as_deref()
        .and_then(EntityRef::parse_token)
        .filter(|entity| entity.kind == EntityKind::Artist && usable_catalogue_key(&entity.key))
        .ok_or_else(invalid)?;
    let category = query
        .release_category
        .take()
        .map(|name| {
            ReleaseCategory::parse(&name)
                .filter(|category| *category != ReleaseCategory::Compilation)
                .ok_or_else(invalid)
        })
        .transpose()?;
    let contributions = query.contribution_offset.take().unwrap_or(0);
    let separate_editions = query.separate_editions.take().unwrap_or(false);
    if query.has_filters() || query.refs.is_some() {
        return Err(invalid());
    }

    let sources = inspection::held_sources(state)?;
    let not_found = || {
        error(
            StatusCode::NOT_FOUND,
            "entity_not_found",
            "artist not found",
        )
    };
    let browse = Browse {
        category,
        offset,
        limit,
        contributions,
        separate_editions,
    };
    if let Some(page) = runtime::sqlite_page(state, |reader| {
        let (id, catalog) = reader
            .artist_discography_evidence(&reference.key)
            .map_err(runtime::sqlite_read_failed)?
            .ok_or_else(not_found)?;
        let ids = catalog.releases.iter().map(|row| row.id).collect();
        browse.page(&catalog, &sources, id, ids, Some(reader), preferred)
    })? {
        return Ok(page);
    }

    let guard = state.catalog.blocking_read();
    let catalog = guard.as_ref().ok_or_else(unavailable)?;
    let id = reference.resolve(catalog).ok_or_else(not_found)?;
    let mut ids = catalog.releases_of_artist(id);
    ids.extend(catalog.releases_as_album_artist(id));
    ids.sort_unstable();
    ids.dedup();
    browse.page(catalog, &sources, id, ids, None, preferred)
}

struct Browse {
    category: Option<ReleaseCategory>,
    offset: usize,
    limit: usize,
    contributions: usize,
    separate_editions: bool,
}

impl Browse {
    fn page(
        &self,
        catalog: &Catalog,
        sources: &Sources,
        artist: Id,
        ids: Vec<Id>,
        reader: Option<&store::sqlite::browse::Reader>,
        preferred: &[EntityRef],
    ) -> Result<DiscographyPage, ApiError> {
        let classified = categories_for_releases(catalog, sources, &ids);
        let mut releases: Vec<_> = ids.iter().filter_map(|id| catalog.release(*id)).collect();
        releases.sort_by_cached_key(|row| {
            (
                row.year.is_none(),
                row.year,
                text::normalize(&row.title),
                row.id,
            )
        });
        let principal = releases
            .iter()
            .any(|row| row.album_artist_id == Some(artist));
        let mut categories = BTreeMap::new();
        let mut editions = Vec::new();
        let mut appearances = Vec::new();
        let is_main = |release: &Release| {
            !release.is_compilation
                && classified[&release.id] != ReleaseCategory::Compilation
                && (!principal || release.album_artist_id == Some(artist))
        };
        let representatives: BTreeSet<_> = if self.separate_editions {
            BTreeSet::new()
        } else {
            let main = || releases.iter().copied().filter(move |row| is_main(row));
            // A guest may be credited on several CUE copies without appearing on
            // the tagged pressing that establishes their shared group.
            let needs_cue_evidence = || {
                main().any(|row| {
                    row.release_group_id.is_none()
                        && row.mbid.is_none()
                        && row.year.is_some()
                        && row.album_artist_id.is_some()
                        && row
                            .track_ids
                            .first()
                            .and_then(|id| catalog.track(*id))
                            .and_then(|track| catalog.image_entry(track))
                            .is_some_and(aede_core::data_image::Entry::is_cue)
                })
            };
            let evidence = reader
                .filter(|_| needs_cue_evidence())
                .map(|reader| {
                    reader
                        .album_edition_catalog()
                        .map_err(runtime::sqlite_read_failed)
                })
                .transpose()?;
            aede_core::user::preferred_editions::representatives_for(
                evidence.as_ref().unwrap_or(catalog),
                preferred,
                main().map(|row| row.id),
            )
            .into_iter()
            .collect()
        };
        for release in releases {
            let category = classified[&release.id];
            if is_main(release) {
                if !self.separate_editions && !representatives.contains(&release.id) {
                    continue;
                }
                *categories.entry(category.as_str()).or_insert(0) += 1;
                if self.category.is_none_or(|selected| selected == category) {
                    editions.push(release.id);
                }
            } else {
                appearances.push(release.id);
            }
        }
        let total = editions.len();
        let contribution_total = appearances.len();
        let page_ids: Vec<_> = editions
            .into_iter()
            .skip(self.offset)
            .take(self.limit)
            .collect();
        let contribution_ids: Vec<_> = appearances
            .into_iter()
            .skip(self.contributions)
            .take(self.limit)
            .collect();
        let projected = reader
            .map(|reader| {
                let ids = page_ids.iter().chain(&contribution_ids).copied().collect();
                reader
                    .project_artist_discography(ids)
                    .map_err(runtime::sqlite_read_failed)
            })
            .transpose()?;
        let complete = projected.as_ref().map_or(catalog, |window| &window.catalog);
        let mut page = Page::new(
            album_rows_with_categories(complete, &page_ids, &classified)?,
            total,
            self.offset,
            self.limit,
            catalog.scanned_at,
        );
        if let Some(reader) = reader {
            page = page.with_revision(reader.revision);
        }
        Ok(DiscographyPage {
            page,
            categories,
            contributions: ContributionPage {
                items: album_rows_with_categories(complete, &contribution_ids, &classified)?,
                total: contribution_total,
                offset: self.contributions,
            },
            principal,
        })
    }
}
