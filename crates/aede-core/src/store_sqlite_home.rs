//! Indexed catalogue evidence for an owner-private Home report.
use super::*;
use crate::user::{EntityRef, UserData, split_release_key};

impl Reader {
    /// Read the catalogue rows needed by the shared Home projection. Return `None`
    /// when a legacy relocation must be reconciled against the full catalogue.
    pub fn home_statistics_evidence(
        &self,
        data: &UserData,
        owner: &str,
    ) -> Result<Option<Catalog>, StoreError> {
        let plays = data
            .plays
            .iter()
            .filter(|row| row.owner == owner)
            .map(|row| &row.track)
            .chain(
                data.counts
                    .iter()
                    .filter(|row| row.owner == owner)
                    .map(|row| &row.track),
            )
            .collect::<BTreeSet<_>>();
        let completed: Vec<_> = data
            .listen_later
            .completed
            .iter()
            .filter(|row| row.owner == owner)
            .filter_map(|row| EntityRef::parse_token(&row.reference))
            .collect();
        let mut tables = Tables::new();
        self.track_source_rows(&mut tables, plays.iter().copied().chain(&completed))?;
        if !data.track_identities.is_empty() {
            let ordinary_paths: BTreeSet<_> = tables
                .get("track")
                .into_iter()
                .flat_map(|rows| rows.values())
                .filter(|row| row.get("image_member").is_none() && row.get("sacd").is_none())
                .filter_map(|row| row.field_u32("file_id"))
                .filter_map(|id| tables["file"][&id].field_str("path"))
                .collect();
            for identity in &data.track_identities {
                if plays.contains(&EntityRef::new(EntityKind::Track, &identity.path))
                    && !ordinary_paths.contains(&identity.path)
                {
                    // Reconciliation retains the ambiguity and conflict rules for moves.
                    return Ok(None);
                }
            }
        }
        // Retain each played edition's complete membership: tracks without
        // evidence are still required before an album can count as complete.
        let mut releases = fields(&tables, "track", "release_id");
        for row in data
            .annotations
            .iter()
            .filter(|row| row.owner == owner && row.loved && row.target.kind == EntityKind::Release)
        {
            let candidates = self.release_reference_rows(&row.target.key)?;
            let candidate_graph = self.graph(candidates)?;
            if split_release_key(&row.target.key)
                .is_some_and(|(_, folder)| text::disc_folder(text::file_name(folder)).is_some())
                && let Some(id) = row.target.resolve(&candidate_graph)
                && EntityRef::of(&candidate_graph, EntityKind::Release, id).as_ref()
                    != Some(&row.target)
            {
                return Ok(None);
            }
            releases.extend(candidate_graph.releases.iter().filter_map(|release| {
                (EntityRef::of(&candidate_graph, EntityKind::Release, release.id).as_ref()
                    == Some(&row.target))
                .then_some(release.id)
            }));
        }
        self.releases(&mut tables, releases)?;

        let tracks: Vec<_> = tables
            .get("track")
            .into_iter()
            .flat_map(|rows| rows.iter())
            .map(|(&id, row)| (id, row.field_u32("release_id")))
            .collect();
        for (track, album) in tracks {
            if album.is_none_or(|id| {
                tables["release"][&id]
                    .field_u32("album_artist_id")
                    .is_none()
            }) {
                self.credit_target(&mut tables, EntityKind::Track, track)?;
            }
        }
        for id in fields(&tables, "credit", "artist_id") {
            self.get(&mut tables, "artist", id)?;
        }
        let mut links = self.sql.prepare(
            "SELECT ordinal,payload FROM catalog_row WHERE kind='genre_link'
             AND json_extract(payload,'$.entity_kind')=? AND json_extract(payload,'$.entity_id')=?",
        )?;
        let recordings = fields(&tables, "track", "recording_id");
        for (kind, ids) in [
            (EntityKind::Track, row_ids(&tables, "track")),
            (EntityKind::Recording, recordings),
            (EntityKind::Release, row_ids(&tables, "release")),
            (EntityKind::Artist, row_ids(&tables, "artist")),
        ] {
            for id in ids {
                Self::prepared_rows(
                    &mut tables,
                    "genre_link",
                    &mut links,
                    params![kind.as_str(), id],
                )?;
            }
        }
        for id in fields(&tables, "genre_link", "genre_id") {
            self.get(&mut tables, "genre", id)?;
        }
        self.graph(tables).map(Some)
    }
}

fn row_ids(tables: &Tables, table: &str) -> BTreeSet<Id> {
    tables
        .get(table)
        .into_iter()
        .flat_map(|rows| rows.keys().copied())
        .collect()
}
