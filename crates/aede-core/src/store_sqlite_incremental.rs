//! Scan-only publication. Compare the actual pinned publication one row at a
//! time. An ordinal shift, a changed edge or an oversized patch needs a rebuild.
use super::*;
use std::collections::BTreeSet;

const MAX_ROWS: usize = 256;
const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default)]
struct Patch {
    files: Vec<(i64, String)>,
    tracks: Vec<(Id, String)>,
    recordings: Vec<Id>,
    bytes: usize,
}

impl Patch {
    fn accept(&mut self, kind: &str, ordinal: i64, old: Json, new: Json) -> bool {
        if old == new {
            return true;
        }
        let (Json::Obj(mut previous), Json::Obj(mut next)) = (old, new) else {
            return false;
        };
        let Ok(id) = Id::try_from(ordinal) else {
            return false;
        };
        let allowed: &[&str] = match kind {
            "file" => &[
                "size",
                "mtime",
                "mtime_subseconds",
                "metadata_revision",
                "tags",
            ],
            "track" => &["title"],
            "recording" => &["title", "key"],
            _ => return false,
        };
        // Keep a complete canonical file row for the existing insertion codec.
        // Other patches also write new text, even when they retain only an ID.
        let payload = (kind == "file").then(|| Json::Obj(next.clone()).to_string_compact());
        let mut bytes = payload.as_ref().map_or_else(
            || {
                allowed
                    .iter()
                    .filter_map(|field| next.get(*field).and_then(Json::as_str))
                    .map(str::len)
                    .sum::<usize>()
            },
            String::len,
        );
        let title = (kind == "track")
            .then(|| {
                previous
                    .get("title")
                    .and_then(Json::as_str)
                    .map(str::to_owned)
            })
            .flatten();
        for field in allowed {
            previous.remove(*field);
            next.remove(*field);
        }
        if previous != next
            || self.files.len() + self.tracks.len() + self.recordings.len() >= MAX_ROWS
        {
            return false;
        }
        if let Some(title) = &title {
            bytes = bytes.saturating_add(title.len());
        }
        let total = self.bytes.saturating_add(bytes);
        if total > MAX_BYTES {
            return false;
        }
        if let Some(payload) = payload {
            self.files.push((ordinal, payload));
        } else if kind == "track" {
            let Some(title) = title else { return false };
            self.tracks.push((id, title));
        } else {
            self.recordings.push(id);
        }
        self.bytes = total;
        true
    }

    fn compare(sql: &Connection, catalog: &Catalog) -> Result<Option<Self>, StoreError> {
        let mut patch = Self::default();
        let mut eligible = true;
        super::super::visit_tables(catalog, |kind, expected| {
            if !eligible {
                return Ok::<_, StoreError>(());
            }
            let mut query = sql.prepare(&format!(
                "SELECT ordinal,payload FROM {} ORDER BY ordinal",
                normalized::table(kind)?
            ))?;
            let mut rows = query.query([])?;
            for (position, next) in expected.enumerate() {
                let Some(row) = rows.next()? else {
                    eligible = false;
                    break;
                };
                let ordinal = row.get::<_, i64>(0)?;
                let raw: String = row.get(1)?;
                let old = json::parse_unique_keys(&raw).map_err(StoreError::Parse)?;
                if sql_count(position)? != ordinal || !patch.accept(kind, ordinal, old, next) {
                    eligible = false;
                    break;
                }
            }
            if eligible && rows.next()?.is_some() {
                eligible = false;
            }
            Ok(())
        })?;
        Ok(eligible.then_some(patch))
    }

    fn apply(self, sql: &Connection, catalog: &Catalog) -> Result<(), StoreError> {
        let mut refresh = BTreeSet::new();
        let mut tracks = sql.prepare("SELECT ordinal FROM track WHERE file_id=?")?;
        for (ordinal, payload) in self.files {
            // The file FK is deferred. Reuse the schema's metadata split rather
            // than duplicating its list of columns or rounding large JSON numbers.
            sql.execute("DELETE FROM file WHERE ordinal=?", [ordinal])?;
            sql.execute(
                "INSERT INTO catalog_row VALUES('file',?,?)",
                params![ordinal, payload],
            )?;
            for id in tracks.query_map([ordinal], |r| r.get::<_, Id>(0))? {
                refresh.insert(id?);
            }
        }
        for id in self.recordings {
            let row = &catalog.recordings[id as usize];
            sql.execute(
                "UPDATE recording SET title=?,key=? WHERE ordinal=?",
                params![row.title, row.key, id],
            )?;
        }
        for (id, old) in &self.tracks {
            let title = &catalog.tracks[*id as usize].title;
            sql.execute(
                "UPDATE track SET title=? WHERE ordinal=?",
                params![title, id],
            )?;
            browse::retitle(sql, *id, old, title)?;
            refresh.insert(*id);
        }
        // The small aggregate can be regenerated from indexed navigation
        // rows even when no title changed. Missing bins must not survive a scan.
        sql.execute_batch("DELETE FROM browse_track_bins;
            INSERT INTO browse_track_bins SELECT year,initial,count(*) FROM browse_track_navigation GROUP BY year,initial;")?;
        if !refresh.is_empty() {
            let credits = track_credits(catalog);
            for id in refresh {
                let old: String =
                    sql.query_row("SELECT searchable FROM track_text WHERE id=?", [id], |r| {
                        r.get(0)
                    })?;
                let text =
                    search_text(catalog, &catalog.tracks[id as usize], &credits[id as usize]);
                if text != old {
                    sql.execute("INSERT INTO track_search(track_search,rowid,searchable) VALUES('delete',?,?)", params![id,old])?;
                    sql.execute(
                        "UPDATE track_text SET searchable=? WHERE id=?",
                        params![text, id],
                    )?;
                    sql.execute(
                        "INSERT INTO track_search(rowid,searchable) VALUES(?,?)",
                        params![id, text],
                    )?;
                }
            }
        }
        Ok(())
    }
}

pub(super) fn stage(
    path: &Path,
    catalog: &Catalog,
    previous: i64,
    revision: i64,
) -> Result<Option<crate::copy::TemporaryOutput>, StoreError> {
    let mut source = read_connection(path)?;
    let snapshot = source.transaction()?;
    let header = match indexed_header(&snapshot, SCHEMA_VERSION) {
        Ok(Some(header)) => header,
        // A scan can intentionally rebuild an obsolete catalogue format.
        Ok(None) | Err(StoreError::Version { found: 0, .. }) => return Ok(None),
        Err(error) => return Err(error),
    };
    if header.revision != previous {
        return Err(StoreError::Invalid(
            "catalogue changed before scan publication",
        ));
    }
    let payload = super::super::catalog_header(catalog);
    let mut prior = header.payload;
    prior.set("scanned_at", catalog.scanned_at.into());
    if header.track_count != catalog.tracks.len()
        || prior != payload
        || !browse::indexes_complete(&snapshot)?
    {
        return Ok(None);
    }
    let indexed: bool = snapshot.query_row(
        "SELECT (SELECT count(*) FROM track_text)=?1
           AND (SELECT count(*) FROM browse_track_navigation)=?1
           AND NOT EXISTS (SELECT 1 FROM track t
                LEFT JOIN track_text s ON s.id=t.ordinal
                LEFT JOIN browse_track_navigation n ON n.id=t.ordinal
                WHERE s.id IS NULL OR n.id IS NULL)",
        [sql_count(catalog.tracks.len())?],
        |row| row.get(0),
    )?;
    if !indexed {
        return Ok(None);
    }
    let Some(patch) = Patch::compare(&snapshot, catalog)? else {
        return Ok(None);
    };
    let output = private_output(path)?;
    let mut dest = Connection::open(output.path())?;
    if !matches!(
        rusqlite::backup::Backup::new(&snapshot, &mut dest)?.step(-1)?,
        rusqlite::backup::StepResult::Done
    ) {
        return Ok(None);
    }
    drop(snapshot);
    dest.pragma_update(None, "foreign_keys", true)?;
    let tx = dest.transaction()?;
    let index_update = patch.apply(&tx, catalog).and_then(|()| {
        tx.execute(
            "INSERT INTO track_search(track_search,rank) VALUES('integrity-check',1)",
            [],
        )?;
        Ok(())
    });
    if matches!(&index_update, Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _)))
        if code.extended_code == rusqlite::ffi::SQLITE_CORRUPT_VTAB)
    {
        // The graph comparison succeeded. Rebuild the damaged derived index
        // through the normal full publication path.
        return Ok(None);
    }
    index_update?;
    let date = i64::try_from(catalog.scanned_at)
        .map_err(|_| StoreError::Invalid("catalog date exceeds SQLite range"))?;
    if tx.execute("UPDATE catalog_header SET payload=?,revision=?,scanned_at=? WHERE singleton=1 AND revision=?",
        params![payload.to_string_compact(), revision, date, previous])? != 1 {
        return Err(StoreError::Invalid("catalogue changed during scan publication"));
    }
    normalized::validate(&tx)?;
    tx.commit()?;
    dest.close().map_err(|(_, e)| e)?;
    Ok(Some(output))
}

#[cfg(test)]
#[path = "store_sqlite_incremental_tests.rs"]
mod tests;
