//! Catalogue-wide facet associations derived from the same local graph.
use super::*;
use crate::sources::{Facts, MUSICBRAINZ, Sources};
use std::collections::BTreeMap;

#[cfg(test)]
#[path = "store_sqlite_facets_tests.rs"]
mod tests;

pub(super) const PRINCIPAL_INDEX: &str = "
    CREATE TABLE browse_principal_artist (id INTEGER PRIMARY KEY);
    INSERT OR IGNORE INTO browse_principal_artist
      SELECT json_extract(payload,'$.album_artist_id') FROM catalog_row
      WHERE kind='release' AND json_extract(payload,'$.album_artist_id') IS NOT NULL;
";

pub(super) const ARTIST_GENRE_INDEX: &str = "
    CREATE TABLE browse_artist_genre (
      genre INTEGER NOT NULL, artist INTEGER NOT NULL, PRIMARY KEY(genre,artist)
    ) WITHOUT ROWID;
    INSERT OR IGNORE INTO browse_artist_genre
      SELECT json_extract(link.payload,'$.genre_id'), ar.artist
      FROM catalog_row link INDEXED BY browse_genre_target
      CROSS JOIN browse_artist_release ar ON ar.release=json_extract(link.payload,'$.entity_id')
      WHERE link.kind='genre_link' AND json_extract(link.payload,'$.entity_kind')='release';
";

pub(super) const FACET_INDEXES: &str = "
    CREATE TABLE browse_artist_release (
      artist INTEGER NOT NULL, release INTEGER NOT NULL, PRIMARY KEY(artist,release)
    ) WITHOUT ROWID;
    INSERT OR IGNORE INTO browse_artist_release
      SELECT json_extract(payload,'$.album_artist_id'), ordinal FROM catalog_row
      WHERE kind='release' AND json_extract(payload,'$.album_artist_id') IS NOT NULL;
    INSERT OR IGNORE INTO browse_artist_release
      SELECT json_extract(payload,'$.artist_id'), json_extract(payload,'$.entity_id')
      FROM catalog_row WHERE kind='credit' AND json_extract(payload,'$.entity_kind')='release';
    INSERT OR IGNORE INTO browse_artist_release
      SELECT json_extract(c.payload,'$.artist_id'), json_extract(t.payload,'$.release_id')
      FROM catalog_row c JOIN catalog_row t
        ON t.kind='track' AND t.ordinal=json_extract(c.payload,'$.entity_id')
      WHERE c.kind='credit' AND json_extract(c.payload,'$.entity_kind')='track'
        AND json_extract(t.payload,'$.release_id') IS NOT NULL;
    CREATE INDEX browse_artist_release_reverse ON browse_artist_release(release,artist);

    CREATE TABLE browse_composer_release (
      release INTEGER NOT NULL, artist INTEGER NOT NULL, PRIMARY KEY(release,artist)
    ) WITHOUT ROWID;
    CREATE INDEX browse_composer_release_reverse ON browse_composer_release(artist,release);
    INSERT OR IGNORE INTO browse_composer_release
      SELECT json_extract(payload,'$.entity_id'), json_extract(payload,'$.artist_id')
      FROM catalog_row WHERE kind='credit' AND json_extract(payload,'$.role')='composer'
        AND json_extract(payload,'$.entity_kind')='release';
    INSERT OR IGNORE INTO browse_composer_release
      SELECT json_extract(t.payload,'$.release_id'), json_extract(c.payload,'$.artist_id')
      FROM catalog_row c JOIN catalog_row t
        ON t.kind='track' AND t.ordinal=json_extract(c.payload,'$.entity_id')
      WHERE c.kind='credit' AND json_extract(c.payload,'$.role')='composer'
        AND json_extract(c.payload,'$.entity_kind')='track'
        AND json_extract(t.payload,'$.release_id') IS NOT NULL;
    -- Check for these credit targets once before looking through the tracks.
    -- SQLite can flatten EXISTS into a join and rescan credits for every track.
    INSERT OR IGNORE INTO browse_composer_release
      SELECT json_extract(t.payload,'$.release_id'), json_extract(c.payload,'$.artist_id')
      FROM (
        SELECT 1 FROM catalog_row INDEXED BY browse_credit_target
        WHERE kind='credit' AND json_extract(payload,'$.entity_kind')='recording'
          AND json_extract(payload,'$.role')='composer' LIMIT 1
      ) present
      CROSS JOIN catalog_row t
      CROSS JOIN catalog_row c INDEXED BY browse_credit_target ON c.kind='credit'
        AND json_extract(c.payload,'$.entity_kind')='recording'
        AND json_extract(c.payload,'$.entity_id')=json_extract(t.payload,'$.recording_id')
      WHERE t.kind='track' AND json_extract(c.payload,'$.role')='composer'
        AND json_extract(t.payload,'$.release_id') IS NOT NULL;
    INSERT OR IGNORE INTO browse_composer_release
      SELECT json_extract(t.payload,'$.release_id'), json_extract(c.payload,'$.artist_id')
      FROM (
        SELECT 1 FROM catalog_row INDEXED BY browse_credit_target
        WHERE kind='credit' AND json_extract(payload,'$.entity_kind')='work'
          AND json_extract(payload,'$.role')='composer' LIMIT 1
      ) present
      CROSS JOIN catalog_row t
      JOIN catalog_row r
        ON r.kind='recording' AND r.ordinal=json_extract(t.payload,'$.recording_id')
      JOIN json_each(r.payload,'$.work_ids') w
      CROSS JOIN catalog_row c INDEXED BY browse_credit_target
        ON c.kind='credit' AND json_extract(c.payload,'$.entity_kind')='work'
        AND json_extract(c.payload,'$.entity_id')=w.value
      WHERE t.kind='track' AND json_extract(c.payload,'$.role')='composer'
        AND json_extract(t.payload,'$.release_id') IS NOT NULL;
";

impl Reader {
    /// Complete principal artist groups, including artists without a trusted origin.
    pub fn origin_groups(
        &self,
        sources: &Sources,
    ) -> Result<BTreeMap<Option<String>, Vec<Id>>, StoreError> {
        let mut tables = Tables::new();
        self.rows(
            &mut tables,
            "artist",
            "SELECT a.ordinal,a.payload FROM browse_principal_artist p
             CROSS JOIN catalog_row a ON a.kind='artist' AND a.ordinal=p.id",
            [],
        )?;
        let catalog = self.graph(tables)?;
        let claims: BTreeMap<_, _> = sources
            .records
            .iter()
            .filter(|record| {
                record.source == MUSICBRAINZ && matches!(record.facts, Facts::Artist(_))
            })
            .map(|record| (record.key.as_str(), record))
            .collect();
        let mut groups: BTreeMap<Option<String>, Vec<Id>> = BTreeMap::new();
        for artist in &catalog.artists {
            let country = claims
                .get(artist.key.as_str())
                .filter(|record| sources.is_trusted(&catalog, record))
                .and_then(|record| {
                    let Facts::Artist(facts) = &record.facts else {
                        return None;
                    };
                    facts
                        .country_code
                        .iter()
                        .chain(&facts.area)
                        .find(|value| !value.trim().is_empty())
                        .cloned()
                });
            groups.entry(country).or_default().push(artist.id);
        }
        Ok(groups)
    }

    /// All genre choices available to principal artists, independent of the visible page.
    pub fn artist_genres(&self) -> Result<Vec<String>, StoreError> {
        self.genre_names(true)
    }

    /// All genre choices supplied by artists credited on editions, including compilation guests.
    pub fn album_genres(&self) -> Result<Vec<String>, StoreError> {
        self.genre_names(false)
    }

    fn genre_names(&self, principal: bool) -> Result<Vec<String>, StoreError> {
        let mut statement = self.sql.prepare(
            "SELECT DISTINCT json_extract(g.payload,'$.name') AS name FROM catalog_row g
             WHERE g.kind='genre' AND EXISTS (SELECT 1 FROM browse_artist_genre edge
                 WHERE edge.genre=g.ordinal AND (NOT ?1 OR edge.artist IN (SELECT id FROM browse_principal_artist)))
             ORDER BY name",
        )?;
        Ok(statement
            .query_map([principal], |row| row.get(0))?
            .collect::<Result<_, _>>()?)
    }
}
