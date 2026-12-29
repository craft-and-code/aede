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
        self.annotation_rows(data, references, track_analyses, false)
    }

    /// A single annotation may not exist yet. Reads also check possible aliases for
    /// that owner. Writes must preserve reconciliation across the entire personal
    /// store and the complete album evidence used by achievements.
    pub fn annotation_target_evidence(
        &self,
        data: &UserData,
        owner: &str,
        target: &EntityRef,
        write_dir: Option<&Path>,
    ) -> Result<Option<Catalog>, StoreError> {
        let completed: Vec<_> = data
            .listen_later
            .completed
            .iter()
            .filter(|row| write_dir.is_some() && row.owner == owner)
            .filter_map(|row| EntityRef::parse_token(&row.reference))
            .collect();
        let mut references = BTreeSet::from([target]);
        if write_dir.is_some() {
            references.extend(crate::user::personal_targets(data).map(|(_, r)| r));
            references.extend(&completed);
        } else if data.find(owner, target).is_none() {
            references.extend(
                data.annotations
                    .iter()
                    .filter(|a| a.owner == owner && a.target.kind == target.kind)
                    .map(|a| &a.target),
            );
        }
        let Some(graph) = self.annotation_rows(data, references, write_dir, true)? else {
            return Ok(None);
        };
        // A sparse graph must never turn a missed lookup into a false 404.
        Ok(target.resolve(&graph).map(|_| graph))
    }

    fn annotation_rows(
        &self,
        data: &UserData,
        references: BTreeSet<&EntityRef>,
        track_analyses: Option<&Path>,
        single: bool,
    ) -> Result<Option<Catalog>, StoreError> {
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
                    } else if reference.key.starts_with("mbid:") {
                        // Other evidence can load one of several matching artists,
                        // turning an ambiguous alias into a false unique match.
                        return Ok(None);
                    }
                }
                EntityKind::Label => self.rows(
                    &mut tables,
                    "label",
                    "SELECT ordinal,payload FROM catalog_label
                     WHERE kind='label' AND key=?",
                    [&reference.key],
                )?,
                // Their compatibility aliases must be reconciled against the original graph.
                _ => return Ok(None),
            }
        }
        let releases = fields(&tables, "track", "release_id");
        self.releases(&mut tables, releases)?;
        if single && track_analyses.is_some() {
            self.include_discographies(&mut tables)?;
        }
        let catalogue = match track_analyses {
            Some(data_dir) => self.with_analyses(data_dir, tables, single)?,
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
