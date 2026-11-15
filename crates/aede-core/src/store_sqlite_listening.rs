//! Indexed source evidence for the listened-album list.
use super::*;
use crate::user::{EntityRef, UserData};

impl Reader {
    /// Keep full edition membership while reading only tracks carrying completion evidence.
    /// Legacy moves require the normal full catalogue reconciliation.
    pub fn completed_album_evidence(
        &self,
        data: &UserData,
        owner: &str,
    ) -> Result<Option<Catalog>, StoreError> {
        let completed = crate::listening::completed_tracks(data, owner);
        let proofs = data
            .listen_later
            .completed
            .iter()
            .filter(|proof| proof.owner == owner)
            .filter_map(|proof| EntityRef::parse_token(&proof.reference))
            .collect::<Vec<_>>();
        let mut tables = Tables::new();
        self.track_source_rows(&mut tables, completed.iter().chain(&proofs))?;
        if self.needs_completion_reconciliation(&tables, &completed, data) {
            return Ok(None);
        }
        let releases = fields(&tables, "track", "release_id");
        self.releases(&mut tables, releases)?;
        self.graph(tables).map(Some)
    }

    fn needs_completion_reconciliation(
        &self,
        tables: &Tables,
        completed: &BTreeSet<EntityRef>,
        data: &UserData,
    ) -> bool {
        let ordinary_paths: BTreeSet<_> = tables
            .get("track")
            .into_iter()
            .flat_map(|rows| rows.values())
            .filter(|row| row.get("image_member").is_none() && row.get("sacd").is_none())
            .filter_map(|row| row.field_u32("file_id"))
            .filter_map(|id| tables.get("file")?.get(&id)?.field_str("path"))
            .collect();
        data.track_identities.iter().any(|identity| {
            completed.contains(&EntityRef::new(EntityKind::Track, &identity.path))
                && !ordinary_paths.contains(&identity.path)
        })
    }
}
