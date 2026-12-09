//! Targeted evidence and artwork-ready pages for one artist's discography.
use super::*;

impl Reader {
    /// Read all candidate editions and their local type evidence for one artist.
    /// Credits, recordings, genres and other artwork data are read only for the requested page.
    pub fn artist_discography_evidence(
        &self,
        key: &str,
    ) -> Result<Option<(Id, Catalog)>, StoreError> {
        let Some(artist) = self.artist_id(key)? else {
            return Ok(None);
        };
        let mut tables = Tables::new();
        self.get(&mut tables, "artist", artist)?;
        self.rows(
            &mut tables,
            "release",
            "SELECT r.ordinal,r.payload FROM browse_artist_release a
             CROSS JOIN catalog_release r ON r.kind='release' AND r.ordinal=a.release
             WHERE a.artist=?",
            [artist],
        )?;
        self.rows(
            &mut tables,
            "track",
            "SELECT t.ordinal,t.payload FROM browse_artist_release a
             CROSS JOIN catalog_release r ON r.kind='release' AND r.ordinal=a.release
             CROSS JOIN json_each(r.payload,'$.track_ids') p
             CROSS JOIN catalog_track t ON t.kind='track' AND t.ordinal=p.value
             WHERE a.artist=?",
            [artist],
        )?;
        for id in fields(&tables, "release", "album_artist_id") {
            self.get(&mut tables, "artist", id)?;
        }
        for id in fields(&tables, "release", "release_group_id") {
            self.get(&mut tables, "release_group", id)?;
        }
        self.files(&mut tables)?;
        Ok(Some((artist, self.graph(tables)?)))
    }

    /// Project the already selected editions. Candidates never leave the server wholesale.
    pub fn project_artist_discography(&self, ids: Vec<Id>) -> Result<Window, StoreError> {
        self.album_window(Tables::new(), ids, 0)
    }
}
