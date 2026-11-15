//! Indexed evidence for account annotations and their direct track selections.
use super::*;
use crate::user::{EntityRef, UserData};

impl Reader {
    /// Read the canonical targets of the supplied owner's annotations. Legacy
    /// references that might move fall back to complete reconciliation.
    pub fn annotation_evidence(
        &self,
        data: &UserData,
        owner: &str,
        track_analyses: Option<&Path>,
    ) -> Result<Option<Catalog>, StoreError> {
        let references: BTreeSet<_> = data
            .annotations
            .iter()
            .filter(|row| {
                row.owner == owner
                    && (track_analyses.is_none() || row.target.kind == EntityKind::Track)
            })
            .map(|row| &row.target)
            .collect();
        let mut tables = Tables::new();
        self.track_source_rows(&mut tables, references.iter().copied())?;
        for reference in &references {
            match reference.kind {
                EntityKind::Track => {}
                EntityKind::Release => {
                    let candidates = self.release_reference_rows(&reference.key)?;
                    let projected = self.graph(candidates.clone())?;
                    if let Some(id) = reference.resolve(&projected)
                        && EntityRef::of(&projected, EntityKind::Release, id).as_ref()
                            != Some(reference)
                    {
                        return Ok(None);
                    }
                    for (kind, rows) in candidates {
                        tables.entry(kind).or_default().extend(rows);
                    }
                }
                EntityKind::Artist => {
                    if let Some(id) = self.artist_id(&reference.key)? {
                        self.get(&mut tables, "artist", id)?;
                        if tables["artist"][&id].field_str("key").as_deref() != Some(&reference.key)
                        {
                            return Ok(None);
                        }
                    }
                }
                EntityKind::Label => self.rows(
                    &mut tables,
                    "label",
                    "SELECT ordinal,payload FROM catalog_row
                     WHERE kind='label' AND json_extract(payload,'$.key')=?",
                    [&reference.key],
                )?,
                // Their compatibility aliases must be reconciled against the original graph.
                _ => return Ok(None),
            }
        }
        let releases = fields(&tables, "track", "release_id");
        self.releases(&mut tables, releases)?;
        let catalogue = match track_analyses {
            Some(data_dir) => self.with_analyses(data_dir, tables, false)?,
            None => self.graph(tables)?,
        };
        let track_paths: BTreeSet<_> = catalogue
            .tracks
            .iter()
            .filter_map(|track| {
                let file = catalogue.file(track.file_id)?;
                Some(track.source_key(&file.path))
            })
            .collect();
        if data.track_identities.iter().any(|identity| {
            !track_paths.contains(&identity.path)
                && references.contains(&EntityRef::new(EntityKind::Track, &identity.path))
        }) {
            return Ok(None);
        }
        Ok(Some(catalogue))
    }
}
