//! Browse grouping reads edition metadata, loading tracks only for possible CUE matches.
use super::*;

impl Reader {
    /// Representatives are selected before paging, counts, landmarks and histograms.
    pub fn album_edition_representatives(
        &self,
        preferred: &[crate::user::EntityRef],
    ) -> Result<Vec<Id>, StoreError> {
        Ok(crate::user::preferred_editions::representatives(
            &self.album_edition_catalog()?,
            preferred,
        ))
    }

    /// Lightweight release identity graph, with tracks only for possible CUE compatibility.
    pub fn album_edition_catalog(&self) -> Result<Catalog, StoreError> {
        let mut tables = Tables::new();
        self.rows(
            &mut tables,
            "release",
            "SELECT ordinal,payload FROM catalog_release WHERE kind='release'",
            [],
        )?;
        // Release references include the primary artist key, including cover aliases.
        let ids: Vec<_> = tables["release"].keys().copied().collect();
        self.releases(&mut tables, ids)?;
        let mut catalog = self.graph(tables)?;
        let mut cues = Tables::new();
        self.rows(
            &mut cues,
            "release",
            "SELECT r.ordinal,r.payload FROM catalog_release r
             CROSS JOIN track t ON t.ordinal=(
               SELECT value FROM release_track_ids WHERE owner=r.ordinal ORDER BY position LIMIT 1
             )
             WHERE r.kind='release' AND r.release_group_id IS NULL
             AND r.mbid IS NULL AND json_extract(t.metadata_json,'$.image_member') IS NOT NULL",
            [],
        )?;
        let candidates = self.graph(cues)?;
        if !candidates.releases.is_empty() {
            let keys: BTreeSet<_> = candidates
                .releases
                .iter()
                .map(|row| (row.album_artist_id, row.key.as_str(), row.year))
                .collect();
            let ids: Vec<_> = catalog
                .releases
                .iter()
                .filter(|row| keys.contains(&(row.album_artist_id, row.key.as_str(), row.year)))
                .map(|row| row.id)
                .collect();
            let evidence = self.album_window(Tables::new(), ids, 0)?.catalog;
            for release in &mut catalog.releases {
                if release.release_group_id.is_none() {
                    release.release_group_id = evidence
                        .release(release.id)
                        .and_then(|row| evidence.cue_edition_group(row));
                }
            }
        }
        Ok(catalog)
    }
}
