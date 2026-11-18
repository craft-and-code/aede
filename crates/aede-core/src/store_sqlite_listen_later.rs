//! Catalogue evidence for pending Listen Later items and their artist badges.
use super::*;
use crate::{
    listen_later,
    model::is_performing_role,
    user::{EntityRef, UserData},
};

#[cfg(test)]
#[path = "store_sqlite_listen_later_tests.rs"]
mod tests;

impl Reader {
    /// Read current sources for pending items, preserving the complete discography
    /// of artists who perform on the selected editions for their partial indicators.
    pub fn listen_later_evidence(&self, references: &[EntityRef]) -> Result<Catalog, StoreError> {
        let mut tables = Tables::new();
        self.track_source_rows(&mut tables, references.iter())?;
        let mut selected_releases = BTreeSet::new();
        for reference in references
            .iter()
            .filter(|row| row.kind == EntityKind::Release)
        {
            let candidates = self.release_reference_rows(&reference.key)?;
            if let Some(id) = reference.resolve(&self.graph(candidates.clone())?) {
                selected_releases.insert(id);
            }
            // Keep all candidates, even where a legacy folder is ambiguous.
            for (kind, rows) in candidates {
                tables.entry(kind).or_default().extend(rows);
            }
        }
        let mut artists = BTreeSet::new();
        let mut selected_tracks = BTreeSet::new();
        let mut labels = BTreeSet::new();
        for id in selected_releases {
            let row = &tables["release"][&id];
            artists.extend(row.field_u32("album_artist_id"));
            labels.extend(navigation::json_ids(row, "label_ids"));
            let members = navigation::json_ids(row, "track_ids");
            selected_tracks.extend(members);
            self.credit_target(&mut tables, EntityKind::Release, id)?;
        }
        for label in labels {
            self.get(&mut tables, "label", label)?;
        }
        for id in selected_tracks {
            self.get(&mut tables, "track", id)?;
            self.credit_target(&mut tables, EntityKind::Track, id)?;
        }
        self.files(&mut tables)?;
        let release_ids = fields(&tables, "track", "release_id");
        self.releases(&mut tables, release_ids)?;

        artists.extend(performing_credits(&tables).filter_map(|row| row.field_u32("artist_id")));
        let mut artist_releases = self.sql.prepare(
            "SELECT ordinal,payload FROM catalog_row WHERE kind='release'
             AND json_extract(payload,'$.album_artist_id')=?",
        )?;
        let mut artist_credits = self.sql.prepare(
            "SELECT ordinal,payload FROM catalog_row WHERE kind='credit'
             AND json_extract(payload,'$.artist_id')=?
             AND json_extract(payload,'$.entity_kind') IN ('track','release')",
        )?;
        for id in artists {
            self.get(&mut tables, "artist", id)?;
            Self::prepared_rows(&mut tables, "release", &mut artist_releases, [id])?;
            Self::prepared_rows(&mut tables, "credit", &mut artist_credits, [id])?;
        }
        let mut tracks = BTreeSet::new();
        let mut releases = BTreeSet::new();
        for row in performing_credits(&tables) {
            match row.field_str("entity_kind").as_deref() {
                Some("track") => tracks.extend(row.field_u32("entity_id")),
                Some("release") => releases.extend(row.field_u32("entity_id")),
                _ => {}
            }
        }
        for id in tracks {
            self.get(&mut tables, "track", id)?;
            releases.extend(tables["track"][&id].field_u32("release_id"));
        }
        self.releases(&mut tables, releases)?;
        self.graph(tables)
    }

    /// Resolve label badges by indexed counts without loading a label's full discography.
    pub fn listen_later_projection(
        &self,
        references: &[EntityRef],
        data: &UserData,
        owner: &str,
    ) -> Result<serde_json::Value, StoreError> {
        let catalog = self.listen_later_evidence(references)?;
        let mut totals = BTreeMap::new();
        let mut count = self
            .sql
            .prepare("SELECT COUNT(*) FROM browse_label_release WHERE label=?")?;
        for label in &catalog.labels {
            let release_count: u32 = count.query_row([label.id], |row| row.get(0))?;
            totals.insert(label.id, release_count as usize);
        }
        Ok(listen_later::project_with_label_totals(
            &catalog, data, owner, &totals,
        ))
    }
}

fn performing_credits(tables: &Tables) -> impl Iterator<Item = &Json> {
    tables
        .get("credit")
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter(|row| {
            row.field_str("role")
                .as_deref()
                .is_some_and(is_performing_role)
        })
}
