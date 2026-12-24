//! Catalogue-wide facet associations derived from the same local graph.
use super::*;
use crate::sources::{Facts, MUSICBRAINZ, SourceRecord, Sources};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
#[path = "store_sqlite_facets_tests.rs"]
mod tests;

pub(super) const PRINCIPAL_INDEX: &str = "
    CREATE TABLE browse_principal_artist (id INTEGER PRIMARY KEY);
    INSERT OR IGNORE INTO browse_principal_artist
      SELECT album_artist_id FROM catalog_release
      WHERE kind='release' AND album_artist_id IS NOT NULL;
";

pub(super) const ARTIST_GENRE_INDEX: &str = "
    CREATE TABLE browse_artist_genre (
      genre INTEGER NOT NULL, artist INTEGER NOT NULL, PRIMARY KEY(genre,artist)
    ) WITHOUT ROWID;
    INSERT OR IGNORE INTO browse_artist_genre
      SELECT link.genre_id, ar.artist
      FROM catalog_genre_link link
      CROSS JOIN browse_artist_release ar ON ar.release=link.entity_id
      WHERE link.kind='genre_link' AND link.entity_kind='release';
";

pub(super) const FACET_INDEXES: &str = "
    CREATE TABLE browse_artist_release (
      artist INTEGER NOT NULL, release INTEGER NOT NULL, PRIMARY KEY(artist,release)
    ) WITHOUT ROWID;
    INSERT OR IGNORE INTO browse_artist_release
      SELECT album_artist_id, ordinal FROM catalog_release
      WHERE kind='release' AND album_artist_id IS NOT NULL;
    INSERT OR IGNORE INTO browse_artist_release
      SELECT artist_id, entity_id
      FROM catalog_credit WHERE kind='credit' AND entity_kind='release';
    INSERT OR IGNORE INTO browse_artist_release
      SELECT c.artist_id, t.release_id
      FROM catalog_credit c JOIN catalog_track t
        ON t.kind='track' AND t.ordinal=c.entity_id
      WHERE c.kind='credit' AND c.entity_kind='track'
        AND t.release_id IS NOT NULL;
    CREATE INDEX browse_artist_release_reverse ON browse_artist_release(release,artist);

    CREATE TABLE browse_composer_release (
      release INTEGER NOT NULL, artist INTEGER NOT NULL, PRIMARY KEY(release,artist)
    ) WITHOUT ROWID;
    CREATE INDEX browse_composer_release_reverse ON browse_composer_release(artist,release);
    INSERT OR IGNORE INTO browse_composer_release
      SELECT entity_id, artist_id
      FROM catalog_credit WHERE kind='credit' AND role='composer'
        AND entity_kind='release';
    INSERT OR IGNORE INTO browse_composer_release
      SELECT t.release_id, c.artist_id
      FROM catalog_credit c JOIN catalog_track t
        ON t.kind='track' AND t.ordinal=c.entity_id
      WHERE c.kind='credit' AND c.role='composer'
        AND c.entity_kind='track'
        AND t.release_id IS NOT NULL;
    -- Check for these credit targets once before looking through the tracks.
    -- SQLite can flatten EXISTS into a join and rescan credits for every track.
    INSERT OR IGNORE INTO browse_composer_release
      SELECT t.release_id, c.artist_id
      FROM (
        SELECT 1 FROM catalog_credit
        WHERE kind='credit' AND entity_kind='recording'
          AND role='composer' LIMIT 1
      ) present
      CROSS JOIN catalog_track t
      CROSS JOIN catalog_credit c ON c.kind='credit'
        AND c.entity_kind='recording'
        AND c.entity_id=t.recording_id
      WHERE t.kind='track' AND c.role='composer'
        AND t.release_id IS NOT NULL;
    INSERT OR IGNORE INTO browse_composer_release
      SELECT t.release_id, c.artist_id
      FROM (
        SELECT 1 FROM catalog_credit
        WHERE kind='credit' AND entity_kind='work'
          AND role='composer' LIMIT 1
      ) present
      CROSS JOIN catalog_track t
      JOIN catalog_recording r
        ON r.kind='recording' AND r.ordinal=t.recording_id
      JOIN json_each(r.payload,'$.work_ids') w
      CROSS JOIN catalog_credit c
        ON c.kind='credit' AND c.entity_kind='work'
        AND c.entity_id=w.value
      WHERE t.kind='track' AND c.role='composer'
        AND t.release_id IS NOT NULL;
";

impl Reader {
    /// Resolve any legacy artist claims against the whole catalogue before loading
    /// their values into an artist window. A partial graph can hide ambiguities.
    pub fn artist_musicbrainz_claims<'a>(
        &self,
        catalog: &Catalog,
        sources: &'a Sources,
    ) -> Result<BTreeMap<Id, &'a SourceRecord>, StoreError> {
        let local: BTreeSet<_> = catalog
            .artists
            .iter()
            .filter_map(|artist| artist.mbid.as_deref())
            .map(crate::musicbrainz::id_key)
            .collect();
        let mut legacy = BTreeMap::new();
        for record in sources.records.iter().filter(|record| {
            record.source == MUSICBRAINZ && matches!(record.facts, Facts::Artist(_))
        }) {
            if let Some(mbid) = record.key.strip_prefix("mbid:")
                && local.contains(crate::musicbrainz::id_key(mbid).as_ref())
                && let Some(id) = self.artist_id(&record.key)?
            {
                legacy.insert(record.key.as_str(), id);
            }
        }
        Ok(crate::places::musicbrainz_artist_claims_with(
            catalog,
            sources,
            |key| legacy.get(key).copied(),
        ))
    }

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
             CROSS JOIN catalog_artist a ON a.kind='artist' AND a.ordinal=p.id",
            [],
        )?;
        let catalog = self.graph(tables)?;
        let claims = self.artist_musicbrainz_claims(&catalog, sources)?;
        let mut groups: BTreeMap<Option<String>, Vec<Id>> = BTreeMap::new();
        for artist in &catalog.artists {
            let country = claims
                .get(&artist.id)
                .filter(|record| {
                    crate::places::artist_claim_is_trusted(&catalog, sources, artist, record)
                })
                .and_then(|record| {
                    let Facts::Artist(facts) = &record.facts else {
                        return None;
                    };
                    crate::places::browse_key(facts)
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

    /// Choices for track queries: a genre belongs to the track or its release.
    pub fn track_genres(&self) -> Result<Vec<String>, StoreError> {
        let mut statement = self.sql.prepare(
            "SELECT DISTINCT g.name FROM catalog_genre_link link
             JOIN catalog_genre g ON g.kind='genre' AND g.ordinal=link.genre_id
             WHERE link.kind='genre_link' AND (
                 (link.entity_kind='track' AND link.entity_id IN (
                     SELECT ordinal FROM catalog_track WHERE kind='track'
                 ))
                 OR (link.entity_kind='release' AND link.entity_id IN (
                     SELECT release_id FROM catalog_track
                     WHERE kind='track' AND release_id IS NOT NULL
                 ))
             )
             ORDER BY g.name",
        )?;
        Ok(statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?)
    }

    fn genre_names(&self, principal: bool) -> Result<Vec<String>, StoreError> {
        let mut statement = self.sql.prepare(
            "SELECT DISTINCT g.name AS name FROM catalog_genre g
             WHERE g.kind='genre' AND EXISTS (SELECT 1 FROM browse_artist_genre edge
                 WHERE edge.genre=g.ordinal AND (NOT ?1 OR edge.artist IN (SELECT id FROM browse_principal_artist)))
             ORDER BY name",
        )?;
        Ok(statement
            .query_map([principal], |row| row.get(0))?
            .collect::<Result<_, _>>()?)
    }
}
