//! Small, derived catalogue indexes for track filters and mentions in biographies.
use super::*;
use crate::query::browse::{TrackBins, TrackFilter, folded, initial};
use crate::user::EntityRef;
use std::collections::BTreeSet;

pub(super) fn install(sql: &Connection) -> Result<(), StoreError> {
    let flags = rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC;
    sql.create_scalar_function("aede_initial", 1, flags, |c| {
        Ok(initial(&c.get::<String>(0)?) as u32)
    })?;
    sql.create_scalar_function("aede_biography_key", 1, flags, |c| {
        Ok(biography_key(&c.get::<String>(0)?.to_lowercase()))
    })?;
    sql.create_scalar_function("aede_title_base", 1, flags, |c| {
        Ok(title_base(&c.get::<String>(0)?).map(str::to_owned))
    })?;
    sql.execute_batch(
        "CREATE TABLE browse_track_navigation(id INTEGER PRIMARY KEY, year INTEGER, initial INTEGER NOT NULL);
         INSERT INTO browse_track_navigation
           SELECT t.ordinal,json_extract(r.payload,'$.year'),aede_initial(json_extract(t.payload,'$.title'))
           FROM catalog_row t LEFT JOIN catalog_row r
             ON r.kind='release' AND r.ordinal=json_extract(t.payload,'$.release_id')
           WHERE t.kind='track';
         CREATE INDEX browse_track_year_initial ON browse_track_navigation(year,initial);
         CREATE TABLE browse_track_bins AS
           SELECT year,initial,count(*) AS count FROM browse_track_navigation GROUP BY year,initial;
         CREATE TABLE browse_biography_name(
           prefix TEXT NOT NULL, kind TEXT NOT NULL, name TEXT NOT NULL, id INTEGER NOT NULL,
           PRIMARY KEY(prefix,kind,name,id)
         ) WITHOUT ROWID;
         INSERT OR IGNORE INTO browse_biography_name
           SELECT aede_biography_key(name),kind,name,ordinal FROM (
             SELECT kind,ordinal,json_extract(payload,'$.name') AS name FROM catalog_row
               WHERE kind IN ('artist','genre')
             UNION ALL
             SELECT kind,ordinal,json_extract(payload,'$.title') FROM catalog_row WHERE kind='track'
             UNION ALL
             SELECT kind,ordinal,aede_title_base(json_extract(payload,'$.title')) FROM catalog_row WHERE kind='track'
             UNION ALL
             SELECT 'year',year,CAST(year AS TEXT) FROM (
               SELECT DISTINCT json_extract(payload,'$.year') AS year FROM catalog_row WHERE kind='release'
             ) WHERE year BETWEEN 1000 AND 9999
           ) WHERE length(name)>=3;
         CREATE INDEX browse_file_path ON catalog_row(json_extract(payload,'$.path')) WHERE kind='file';
         CREATE INDEX browse_track_file ON catalog_row(json_extract(payload,'$.file_id')) WHERE kind='track';
         CREATE INDEX browse_artist_mbid ON catalog_row(json_extract(payload,'$.mbid')) WHERE kind='artist';",
    )?;
    Ok(())
}

impl Reader {
    /// Indexed track selection and optional histogram, in the same read transaction.
    pub fn tracks_filtered(
        &self,
        data_dir: &Path,
        offset: usize,
        limit: usize,
        filter: &TrackFilter,
        histogram: bool,
    ) -> Result<(Window, Option<crate::query::browse::TrackHistogram>), StoreError> {
        let sql = &self.sql;
        sql.create_scalar_function(
            "aede_fold",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |c| Ok(c.get::<Option<String>>(0)?.map(|v| folded(&v))),
        )?;
        let empty = filter.term.is_empty();
        let base = if empty {
            "FROM browse_track_navigation n WHERE :term = ''"
        } else {
            // The credit target index needs equal affinity on both sides.
            // The track ID is already an integer, so unary + removes column affinity.
            "FROM browse_track_navigation n
             CROSS JOIN catalog_row t ON t.kind='track' AND t.ordinal=n.id
             LEFT JOIN catalog_row r ON r.kind='release' AND r.ordinal=json_extract(t.payload,'$.release_id')
             LEFT JOIN catalog_row a ON a.kind='artist' AND a.ordinal=json_extract(r.payload,'$.album_artist_id')
             LEFT JOIN catalog_row f ON f.kind='file' AND f.ordinal=json_extract(t.payload,'$.file_id')
             WHERE (instr(aede_fold(json_extract(t.payload,'$.title')),:term)>0
                OR instr(aede_fold(json_extract(r.payload,'$.title')),:term)>0
                OR instr(aede_fold(json_extract(a.payload,'$.name')),:term)>0
                OR EXISTS (SELECT 1 FROM json_each(
                   CASE WHEN json_extract(t.payload,'$.image_member') IS NULL THEN json_extract(f.payload,'$.tags')
                   ELSE (SELECT json_extract(member.value,'$.tags') FROM json_each(f.payload,'$.data_image.entries') member
                         WHERE json_extract(member.value,'$.path') = json_extract(t.payload,'$.image_member'))
                   END) j
                   WHERE instr(aede_fold(j.key),:term)>0 OR EXISTS
                     (SELECT 1 FROM json_each(j.value) v WHERE instr(aede_fold(v.value),:term)>0))
                OR EXISTS (SELECT 1 FROM catalog_row c LEFT JOIN catalog_row ca
                   ON ca.kind='artist' AND ca.ordinal=json_extract(c.payload,'$.artist_id')
                   WHERE c.kind='credit' AND json_extract(c.payload,'$.entity_kind')='track'
                     AND json_extract(c.payload,'$.entity_id')=+n.id
                     AND (instr(aede_fold(json_extract(c.payload,'$.role')),:term)>0
                       OR instr(aede_fold(json_extract(ca.payload,'$.name')),:term)>0)))"
        };
        let extra =
            "AND (:yl IS NULL OR n.year BETWEEN :yl AND :yh OR (:unknown AND n.year IS NULL))
                     AND n.initial BETWEEN :al AND :ah";
        let (yl, yh, unknown) = filter
            .years
            .map_or((None, None, true), |(l, h, u)| (Some(l), Some(h), u));
        let (al, ah) = filter.alphabet;
        let mut histogram_rows = TrackBins::default();
        // The catalogue ordinals are dense. Unrestricted navigation can seek directly,
        // including the last page and descending order of very large libraries.
        if empty && !histogram && filter.years.is_none() && filter.alphabet == (0, 26) {
            let total = self.count("track")?;
            let end = total.saturating_sub(offset);
            let offset = offset.min(total);
            let ids = if filter.reverse {
                (end.saturating_sub(limit)..end)
                    .rev()
                    .map(|id| id as Id)
                    .collect()
            } else {
                (offset..(offset + limit.min(total - offset)))
                    .map(|id| id as Id)
                    .collect()
            };
            return Ok((self.project_tracks(data_dir, ids, total)?, None));
        }
        // Without a text predicate the stored bins also give the exact count on later pages.
        let total: usize = if histogram || empty {
            let group_sql = if empty {
                "SELECT year,initial,count FROM browse_track_bins WHERE :term=''".to_owned()
            } else {
                format!("SELECT n.year,n.initial,count(*) {base} GROUP BY n.year,n.initial")
            };
            let mut grouped = sql.prepare(&group_sql)?;
            let mut total = 0;
            for row in grouped.query_map([&filter.term], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get::<_, u32>(2)?))
            })? {
                let (year, initial, count) = row?;
                if histogram_rows.add(filter, year, initial, count as usize) {
                    total += count as usize;
                }
            }
            total
        } else {
            sql.query_row(&format!("SELECT count(*) {base} {extra}"),
                rusqlite::named_params!{":term":filter.term,":yl":yl,":yh":yh,":unknown":unknown,":al":al,":ah":ah},
                |r| r.get::<_,u32>(0))? as usize
        };
        let order = if filter.reverse { "DESC" } else { "ASC" };
        let offset = offset.min(total);
        let mut statement = sql.prepare(&format!(
            "SELECT n.id {base} {extra} ORDER BY n.id {order} LIMIT :limit OFFSET :offset"
        ))?;
        let ids = statement.query_map(rusqlite::named_params!{":term":filter.term,":yl":yl,":yh":yh,":unknown":unknown,":al":al,":ah":ah,":limit":sql_count(limit)?,":offset":sql_count(offset)?}, |r| r.get(0))?
            .collect::<Result<Vec<_>,_>>()?;
        Ok((
            self.project_tracks(data_dir, ids, total)?,
            histogram.then(|| histogram_rows.finish()),
        ))
    }

    /// Read the edition and its own source files, optionally including track credits and analyses.
    pub fn release_tracks(
        &self,
        key: &str,
        analysis_dir: Option<&Path>,
    ) -> Result<Option<(Catalog, Id)>, StoreError> {
        let Some(id) = self.release_reference(key)? else {
            return Ok(None);
        };
        let mut tables = Tables::new();
        self.releases(&mut tables, [id])?;
        for track in json_ids(&tables["release"][&id], "track_ids") {
            self.get(&mut tables, "track", track)?;
            if analysis_dir.is_some() {
                self.credit_target(&mut tables, EntityKind::Track, track)?;
            }
        }
        for artist in fields(&tables, "credit", "artist_id") {
            self.get(&mut tables, "artist", artist)?;
        }
        self.files(&mut tables)?;
        let catalog = match analysis_dir {
            Some(dir) => self.with_analyses(dir, tables, false)?,
            None => self.graph(tables)?,
        };
        Ok(Some((catalog, id)))
    }

    /// Resolve a track source by its exact canonical reference, including image members.
    pub fn track_source(&self, reference: &EntityRef) -> Result<Catalog, StoreError> {
        self.track_sources(std::slice::from_ref(reference))
    }

    /// Read a lyrics lookup's exact file and credited performer, including on compilations.
    pub fn lyrics_track(&self, reference: &EntityRef) -> Result<Catalog, StoreError> {
        self.track_sources_with_credits(std::slice::from_ref(reference))
    }

    /// Read exact track sources with their release and track-level performer credits.
    pub fn track_sources_with_credits(
        &self,
        references: &[EntityRef],
    ) -> Result<Catalog, StoreError> {
        let mut tables = self.track_source_tables(references)?;
        let ids: Vec<_> = tables.entry("track").or_default().keys().copied().collect();
        for id in ids {
            self.credit_target(&mut tables, EntityKind::Track, id)?;
        }
        for artist in fields(&tables, "credit", "artist_id") {
            self.get(&mut tables, "artist", artist)?;
        }
        self.graph(tables)
    }

    /// Read the sources and album context for a bounded list of exact track references.
    pub fn track_sources(&self, references: &[EntityRef]) -> Result<Catalog, StoreError> {
        self.graph(self.track_source_tables(references)?)
    }

    /// Read exact playback sources with the retained analyses and file evidence.
    pub fn track_sources_with_analyses(
        &self,
        references: &[EntityRef],
        data_dir: &Path,
    ) -> Result<Catalog, StoreError> {
        self.with_analyses(data_dir, self.track_source_tables(references)?, true)
    }

    fn track_source_tables(&self, references: &[EntityRef]) -> Result<Tables, StoreError> {
        let mut tables = Tables::new();
        self.track_source_rows(&mut tables, references.iter())?;
        let releases = fields(&tables, "track", "release_id");
        self.releases(&mut tables, releases)?;
        Ok(tables)
    }

    /// Attach uniquely evidenced moves before a new history event claims the
    /// destination. The caller has already validated the played files.
    pub fn reattach_played_tracks(
        &self,
        data: &mut crate::user::UserData,
        owner: &str,
        played: &[&crate::model::AudioFile],
        data_dir: &Path,
    ) -> Result<bool, StoreError> {
        let (candidates, destinations) =
            crate::user::playback_relocation_candidates(data, owner, played);
        if candidates.is_empty() {
            return Ok(false);
        }
        let mut unresolved = Vec::new();
        for identity in candidates {
            if !self.has_ordinary_track(&identity.path)? {
                unresolved.push(identity.clone());
            }
        }
        if unresolved.is_empty() {
            return Ok(false);
        }
        // The suffix restriction uses the same portable basename rule as the
        // reconciler. Read every match so another copy cannot look unique.
        self.sql.create_scalar_function(
            "aede_basename",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| Ok(text::file_name(&ctx.get::<String>(0)?).to_owned()),
        )?;
        let names = unresolved
            .iter()
            .map(|old| text::file_name(&old.path))
            .collect::<BTreeSet<_>>();
        let names = serde_json::to_string(&names)
            .map_err(|_| StoreError::Invalid("invalid playback relocation names"))?;
        let mut tables = Tables::new();
        self.rows(
            &mut tables,
            "file",
            "SELECT ordinal,payload FROM catalog_row WHERE kind='file'
             AND aede_basename(json_extract(payload,'$.path')) IN (SELECT value FROM json_each(?))",
            [names],
        )?;
        let mut candidates = self.graph(tables)?;
        if unresolved
            .iter()
            .any(|identity| identity.fingerprint.is_some())
            && let Some(conclusions) =
                crate::conclusions::load(&crate::conclusions::conclusions_path(data_dir))?
        {
            conclusions.attach_files(&mut candidates);
        }
        Ok(crate::user::reconcile_played_tracks(
            data,
            owner,
            unresolved,
            &candidates.files,
            &destinations,
        ))
    }

    /// Load the current sources and all catalogue facts needed to record this owner's history.
    /// Track progress needs each pending edition's complete membership. Album and discography
    /// trophies also need principal artists' other editions, even when none of their tracks qualify.
    pub fn history_evidence(
        &self,
        tracks: &[EntityRef],
        completed: &[EntityRef],
        pending: &[EntityRef],
    ) -> Result<Catalog, StoreError> {
        let mut tables = Tables::new();
        self.track_source_rows(&mut tables, tracks.iter().chain(completed).chain(pending))?;
        let candidates = fields(&tables, "track", "release_id");
        self.releases(&mut tables, candidates)?;

        // Only these editions could become complete. A missing evidence track must
        // still count against completion, so preserve every edition's full track IDs.
        let artists: BTreeSet<_> = tables
            .get("release")
            .into_iter()
            .flat_map(|releases| releases.values())
            .filter(|release| {
                json_ids(release, "track_ids").into_iter().all(|id| {
                    tables
                        .get("track")
                        .is_some_and(|rows| rows.contains_key(&id))
                })
            })
            .filter_map(|release| release.field_u32("album_artist_id"))
            .collect();
        let mut discography = self.sql.prepare(
            "SELECT ordinal,payload FROM catalog_row WHERE kind='release'
             AND json_extract(payload,'$.album_artist_id')=?",
        )?;
        for artist in artists {
            Self::prepared_rows(&mut tables, "release", &mut discography, [artist])?;
        }

        let mut releases = BTreeSet::new();
        for target in pending
            .iter()
            .filter(|target| target.kind == EntityKind::Release)
        {
            let candidates = self.release_reference_rows(&target.key)?;
            // Preserve ambiguous aliases rather than making a partial view appear unique.
            if let Some(id) = target.resolve(&self.graph(candidates.clone())?) {
                releases.insert(id);
            }
            for (kind, rows) in candidates {
                tables.entry(kind).or_default().extend(rows);
            }
        }
        self.releases(&mut tables, releases.iter().copied())?;
        for id in releases {
            let members = json_ids(&tables["release"][&id], "track_ids");
            if members.len() <= 4096 {
                for track in members {
                    self.get(&mut tables, "track", track)?;
                }
            }
        }
        self.files(&mut tables)?;
        let releases = fields(&tables, "track", "release_id");
        self.releases(&mut tables, releases)?;
        self.graph(tables)
    }

    /// Project exact track-source candidates with their release and album artist identities.
    pub fn collection_member_evidence<'a>(
        &self,
        references: impl Iterator<Item = &'a EntityRef>,
    ) -> Result<Catalog, StoreError> {
        let mut tables = Tables::new();
        self.track_source_rows(&mut tables, references)?;
        let releases = fields(&tables, "track", "release_id");
        self.releases(&mut tables, releases)?;
        self.graph(tables)
    }

    pub(super) fn track_source_rows<'a>(
        &self,
        tables: &mut Tables,
        references: impl Iterator<Item = &'a EntityRef>,
    ) -> Result<(), StoreError> {
        // The selector only identifies candidate file rows. The existing EntityRef
        // check still verifies the exact track placement before any source is read.
        let mut paths = BTreeSet::new();
        for reference in references.filter(|reference| reference.kind == EntityKind::Track) {
            let key = reference.key.as_str();
            paths.insert(key);
            if let Some(sacd) = key.strip_prefix("sacd:") {
                paths.extend(sacd.splitn(3, ':').nth(2));
            } else if let Some(image) = key.strip_prefix("image:") {
                paths.extend(image.split_once(':').and_then(|(len, data)| {
                    let len = len.parse::<usize>().ok()?;
                    data.get(..len)
                }));
            }
        }
        if paths.is_empty() {
            return Ok(());
        }
        let mut file = self.sql.prepare(
            "SELECT ordinal,payload FROM catalog_row
             WHERE kind='file' AND json_extract(payload,'$.path')=?",
        )?;
        for path in paths {
            Self::prepared_rows(tables, "file", &mut file, [path])?;
        }
        let files: Vec<_> = tables.entry("file").or_default().keys().copied().collect();
        let mut tracks = self.sql.prepare(
            "SELECT ordinal,payload FROM catalog_row
             WHERE kind='track' AND json_extract(payload,'$.file_id')=?",
        )?;
        for id in files {
            Self::prepared_rows(tables, "track", &mut tracks, [id])?;
        }
        Ok(())
    }

    /// Resolve an artist without walking unrelated identities.
    pub fn artist_id(&self, key: &str) -> Result<Option<Id>, StoreError> {
        let exact: Option<Id> = self.sql.query_row(
            "SELECT ordinal FROM catalog_row WHERE kind='artist' AND json_extract(payload,'$.key')=? ORDER BY ordinal LIMIT 1",
            [key], |r| r.get(0),
        ).optional()?;
        if exact.is_some() {
            return Ok(exact);
        }
        let Some(mbid) = key.strip_prefix("mbid:") else {
            return Ok(None);
        };
        // UUIDs keep their identity after a tag changes case; opaque legacy
        // selectors remain literal, as in EntityRef::resolve.
        let query = if crate::musicbrainz::valid_id(mbid) {
            "SELECT ordinal FROM catalog_row WHERE kind='artist' AND json_extract(payload,'$.mbid')=? COLLATE NOCASE LIMIT 2"
        } else {
            "SELECT ordinal FROM catalog_row WHERE kind='artist' AND json_extract(payload,'$.mbid')=? LIMIT 2"
        };
        let mut lookup = self.sql.prepare(query)?;
        let ids = lookup
            .query_map([mbid], |r| r.get(0))?
            .collect::<Result<Vec<Id>, _>>()?;
        Ok(match ids.as_slice() {
            [id] => Some(*id),
            _ => None,
        })
    }

    /// A track page selected by one credited artist.
    pub fn artist_tracks(
        &self,
        data_dir: &Path,
        key: &str,
        query: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Option<Window>, StoreError> {
        let Some(artist) = self.artist_id(key)? else {
            return Ok(None);
        };
        let query = text::normalize(query);
        let from = "FROM (
              SELECT DISTINCT json_extract(payload,'$.entity_id') AS id FROM catalog_row
              WHERE kind='credit' AND json_extract(payload,'$.artist_id')=?1
              AND json_extract(payload,'$.entity_kind')='track'
            ) selected CROSS JOIN track_text t ON t.id=selected.id
            WHERE ?2='' OR instr(t.searchable,?2)>0";
        let total = self.sql.query_row(
            &format!("SELECT count(*) {from}"),
            params![artist, query],
            |r| r.get::<_, u32>(0),
        )? as usize;
        let offset = offset.min(total);
        let mut statement = self.sql.prepare(&format!(
            "SELECT t.id {from} ORDER BY t.id LIMIT ?3 OFFSET ?4"
        ))?;
        let ids = statement
            .query_map(
                params![artist, query, sql_count(limit)?, sql_count(offset)?],
                |r| r.get(0),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        self.project_tracks(data_dir, ids, total).map(Some)
    }

    /// Fetch only the rows named in the prose, retaining metadata for the track choices.
    pub fn biography(&self, prose: &str) -> Result<Biography, StoreError> {
        let prose = prose.to_lowercase();
        let prefixes = biography_prefixes(&prose);
        let keys = serde_json::to_string(&prefixes)
            .map_err(|_| StoreError::Invalid("could not encode biography prefixes"))?;
        let mut statement = self.sql.prepare(
            "SELECT n.kind,n.name,n.id FROM json_each(?) k
             CROSS JOIN browse_biography_name n ON n.prefix=k.value",
        )?;
        let mut matches = Mentions::default();
        let mut seen = BTreeMap::new();
        let mut choices = BTreeMap::new();
        for row in statement.query_map([keys], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Id>(2)?,
            ))
        })? {
            let (kind, name, id) = row?;
            let present = *seen
                .entry(name.clone())
                .or_insert_with(|| mentions(&prose, &name.to_lowercase()));
            if present {
                // Common titles such as "Intro" can have thousands of placements.
                // Keep enough entries to distinguish ambiguous names and show useful choices.
                let count = choices
                    .entry((kind.clone(), name.to_lowercase()))
                    .or_insert(0);
                if kind != "track" || *count < 20 {
                    matches.add(&kind, &name, id);
                    *count += 1;
                }
                if matches.tracks.len() + matches.artists.len() > 2_000 {
                    return Err(StoreError::Invalid(
                        "too many catalogue mentions in biography",
                    ));
                }
            }
        }
        let mut tables = Tables::new();
        for id in &matches.tracks {
            self.get(&mut tables, "track", *id)?;
        }
        self.files(&mut tables)?;
        let releases = fields(&tables, "track", "release_id");
        self.releases(&mut tables, releases)?;
        for id in &matches.artists {
            self.get(&mut tables, "artist", *id)?;
        }
        Ok(matches.render(&self.graph(tables)?))
    }
}

pub(super) fn json_ids(row: &Json, field: &str) -> Vec<Id> {
    row.get(field)
        .and_then(Json::as_arr)
        .unwrap_or_default()
        .iter()
        .filter_map(Json::as_u32)
        .collect()
}

const PREFIX: usize = 12;
fn biography_key(name: &str) -> String {
    name.chars().take(PREFIX).collect()
}

fn biography_prefixes(prose: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let mut previous = None;
    for (start, first) in prose.char_indices() {
        let boundary = !previous.is_some_and(char::is_alphanumeric);
        previous = Some(first);
        if first.is_whitespace() || !boundary {
            continue;
        }
        let mut chars = prose[start..].char_indices().peekable();
        for length in 1..=PREFIX {
            let Some((index, character)) = chars.next() else {
                break;
            };
            if length >= 3
                && (length == PREFIX || !chars.peek().is_some_and(|(_, c)| c.is_alphanumeric()))
            {
                keys.insert(prose[start..start + index + character.len_utf8()].to_string());
            }
        }
    }
    keys
}

fn mentions(prose: &str, name: &str) -> bool {
    name.chars().count() >= 3
        && prose.match_indices(name).any(|(start, _)| {
            !prose[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
                && !prose[start + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric)
        })
}

fn title_base(title: &str) -> Option<&str> {
    let (open, close) = if title.ends_with(')') {
        ('(', ')')
    } else {
        ('[', ']')
    };
    let (base, tail) = title.strip_suffix(close)?.rsplit_once(open)?;
    let qualifier = tail.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    let trimmed = base.trim_end();
    (trimmed.len() < base.len()
        && trimmed.contains(char::is_whitespace)
        && !tail.contains(open)
        && !tail.contains(close)
        && qualifier.into_iter().any(|word| {
            [
                "live",
                "version",
                "mix",
                "edit",
                "remaster",
                "remastered",
                "mono",
                "stereo",
                "acoustic",
                "instrumental",
            ]
            .iter()
            .any(|value| word.eq_ignore_ascii_case(value))
        }))
    .then_some(trimmed)
}

#[derive(Default)]
struct Mentions {
    artists: BTreeSet<Id>,
    tracks: BTreeSet<Id>,
    genres: BTreeSet<String>,
    years: BTreeSet<Id>,
}
impl Mentions {
    fn add(&mut self, kind: &str, name: &str, id: Id) {
        match kind {
            "artist" => {
                self.artists.insert(id);
            }
            "track" => {
                self.tracks.insert(id);
            }
            "genre" => {
                self.genres.insert(name.to_owned());
            }
            "year" => {
                self.years.insert(id);
            }
            _ => {}
        }
    }

    fn render(self, catalog: &Catalog) -> Biography {
        use crate::user::EntityRef;
        let mut artist_ids = self.artists;
        let mentioned = artist_ids.clone();
        let mut releases = BTreeSet::new();
        let tracks = self.tracks.into_iter().filter_map(|id| {
            let track = catalog.track(id)?;
            let release = track.release_id.and_then(|id| catalog.release(id));
            if let Some(release) = release {
                releases.insert(release.id);
                artist_ids.extend(release.album_artist_id);
            }
            Some(serde_json::json!({
                "reference":EntityRef::of(catalog, EntityKind::Track, id)?.to_token(),
                "title":track.title,
                "release":release.and_then(|r| EntityRef::of(catalog, EntityKind::Release,r.id)).map(|r|r.to_token()),
                "album_title":release.map(|r|&r.title),
                "track_no":track.track_no,
            }))
        }).collect();
        let artists = artist_ids
            .into_iter()
            .filter_map(|id| {
                Some(serde_json::json!({
                    "reference":EntityRef::of(catalog, EntityKind::Artist,id)?.to_token(),
                    "name":catalog.artist(id)?.name,"mentioned":mentioned.contains(&id),
                }))
            })
            .collect();
        let albums = releases.into_iter().filter_map(|id| {
            let release = catalog.release(id)?;
            Some(serde_json::json!({
                "reference":EntityRef::of(catalog, EntityKind::Release,id)?.to_token(),
                "title":release.title,"year":release.year,"tags":[],
                "artist":release.album_artist_id.and_then(|id|EntityRef::of(catalog,EntityKind::Artist,id)).map(|r|r.to_token())
            }))
        }).collect();
        Biography {
            artists,
            albums,
            tracks,
            genres: self.genres,
            years: self.years,
        }
    }
}

/// Only the catalogue entities mentioned in a text and its track-choice context.
#[derive(serde::Serialize)]
pub struct Biography {
    artists: Vec<serde_json::Value>,
    albums: Vec<serde_json::Value>,
    tracks: Vec<serde_json::Value>,
    genres: BTreeSet<String>,
    years: BTreeSet<Id>,
}

/// Match prose against a resident JSON or account-scoped catalogue.
pub fn biography(catalog: &Catalog, prose: &str) -> Biography {
    let prose = prose.to_lowercase();
    let mut resolver = Mentions::default();
    for row in &catalog.artists {
        if mentions(&prose, &row.name.to_lowercase()) {
            resolver.add("artist", &row.name, row.id);
        }
    }
    for row in &catalog.tracks {
        if mentions(&prose, &row.title.to_lowercase())
            || title_base(&row.title).is_some_and(|base| mentions(&prose, &base.to_lowercase()))
        {
            resolver.add("track", &row.title, row.id);
        }
    }
    for row in &catalog.genres {
        if mentions(&prose, &row.name.to_lowercase()) {
            resolver.add("genre", &row.name, row.id);
        }
    }
    for year in catalog
        .releases
        .iter()
        .filter_map(|r| r.year)
        .collect::<BTreeSet<_>>()
    {
        if (1000..=9999).contains(&year) && mentions(&prose, &year.to_string()) {
            resolver.add("year", "", year);
        }
    }
    resolver.render(catalog)
}
