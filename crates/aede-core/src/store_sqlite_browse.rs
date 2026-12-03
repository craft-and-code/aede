//! Indexed reads of the graph rows used by catalogue presentation.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[path = "store_sqlite_annotations.rs"]
mod annotations;
#[path = "store_sqlite_discography.rs"]
mod discography;
#[path = "store_sqlite_editions.rs"]
mod editions;
#[path = "store_sqlite_facets.rs"]
mod facets;
#[path = "store_sqlite_home.rs"]
mod home;
#[path = "store_sqlite_listen_later.rs"]
mod listen_later;
#[path = "store_sqlite_listening.rs"]
mod listening;
#[path = "store_sqlite_navigation.rs"]
mod navigation;
#[cfg(test)]
#[path = "store_sqlite_browse_tests.rs"]
mod tests;
pub use navigation::{Biography, biography};

pub(super) const INDEXES: &str = "
    CREATE INDEX browse_release_artist ON catalog_row(json_extract(payload,'$.album_artist_id'))
      WHERE kind='release';
    CREATE INDEX browse_credit_artist ON catalog_row(json_extract(payload,'$.artist_id'))
      WHERE kind='credit';
    CREATE INDEX browse_credit_target ON catalog_row(
      json_extract(payload,'$.entity_kind'),json_extract(payload,'$.entity_id')) WHERE kind='credit';
    CREATE INDEX browse_genre_target ON catalog_row(
      json_extract(payload,'$.entity_kind'),json_extract(payload,'$.entity_id')) WHERE kind='genre_link';
    CREATE INDEX browse_relation_artist ON catalog_row(json_extract(payload,'$.source_id'))
      WHERE kind='relation' AND json_extract(payload,'$.source_kind')='artist';
    CREATE INDEX browse_analysis_path ON catalog_row(json_extract(payload,'$.path'))
      WHERE kind='analysis';
    CREATE TABLE browse_label_release (
      label INTEGER NOT NULL, release INTEGER NOT NULL, PRIMARY KEY(label,release)
    ) WITHOUT ROWID;
    INSERT OR IGNORE INTO browse_label_release
      SELECT j.value,r.ordinal FROM catalog_row r,json_each(r.payload,'$.label_ids') j
      WHERE r.kind='release';
";
const REFERENCE_INDEXES: &str = "
    CREATE INDEX IF NOT EXISTS browse_release_folder ON catalog_row(json_extract(payload,'$.folder'))
      WHERE kind='release';
    CREATE INDEX IF NOT EXISTS browse_artist_key ON catalog_row(json_extract(payload,'$.key'))
      WHERE kind='artist';
    CREATE INDEX IF NOT EXISTS browse_label_key ON catalog_row(json_extract(payload,'$.key'))
      WHERE kind='label';
";

// IDs in the JSON payload are numeric. Removing the ordinal's column
// affinity with unary + lets SQLite use the file ID expression index.
const ORDINARY_TRACK: &str = "
    SELECT EXISTS(
      SELECT 1 FROM catalog_row f
      CROSS JOIN catalog_row t ON t.kind='track'
        AND json_extract(t.payload,'$.file_id')=+f.ordinal
      WHERE f.kind='file' AND json_extract(f.payload,'$.path')=?
        AND json_extract(t.payload,'$.image_member') IS NULL
        AND json_extract(t.payload,'$.sacd') IS NULL
    )";

pub(super) fn write_indexes(connection: &Connection) -> Result<(), StoreError> {
    connection.execute_batch(INDEXES)?;
    connection.execute_batch(REFERENCE_INDEXES)?;
    connection.execute_batch(facets::FACET_INDEXES)?;
    connection.execute_batch(facets::PRINCIPAL_INDEX)?;
    connection.execute_batch(facets::ARTIST_GENRE_INDEX)?;
    navigation::install(connection)?;
    Ok(())
}

/// Install the derived indexes on catalogues written before indexed presentation.
/// The caller holds the data directory writer lock.
pub fn prepare(path: &Path) -> Result<(), StoreError> {
    // Validate the publication before an older set of indexes can be changed.
    let reader = match Reader::open(path) {
        Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _)))
            if code.extended_code == rusqlite::ffi::SQLITE_READONLY_ROLLBACK =>
        {
            // An interrupted index transaction needs SQLite's own rollback.
            // Only this writer-locked migration may open a recovery writer.
            drop(connection(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?);
            Reader::open(path)?
        }
        result => result?,
    };
    drop(reader);
    let read = read_connection(path)?;
    let (base, reference, facets, principal, genres, navigation): (
        bool,
        bool,
        bool,
        bool,
        bool,
        bool,
    ) = read.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='browse_label_release'),
                EXISTS(SELECT 1 FROM sqlite_schema WHERE name='browse_artist_key')
                  AND EXISTS(SELECT 1 FROM sqlite_schema WHERE name='browse_label_key'),
                EXISTS(SELECT 1 FROM sqlite_schema WHERE name='browse_composer_release'),
                EXISTS(SELECT 1 FROM sqlite_schema WHERE name='browse_principal_artist'),
                EXISTS(SELECT 1 FROM sqlite_schema WHERE name='browse_artist_genre'),
                EXISTS(SELECT 1 FROM sqlite_schema WHERE name='browse_biography_name')",
        [],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        },
    )?;
    if base && reference && facets && principal && genres && navigation {
        return Ok(());
    }
    drop(read);
    let mut write = connection(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let transaction = write.transaction()?;
    if !base {
        transaction.execute_batch(INDEXES)?;
    }
    transaction.execute_batch(REFERENCE_INDEXES)?;
    if !facets {
        transaction.execute_batch(facets::FACET_INDEXES)?;
    }
    if !principal {
        transaction.execute_batch(facets::PRINCIPAL_INDEX)?;
    }
    if !genres {
        transaction.execute_batch(facets::ARTIST_GENRE_INDEX)?;
    }
    if !navigation {
        navigation::install(&transaction)?;
    }
    transaction.commit()?;
    Ok(())
}

/// A read transaction pins the publication for every row of one response.
pub struct Reader {
    sql: Connection,
    header: Json,
    /// Publication identifier, including changes made in the same scan second.
    pub revision: i64,
    /// Catalogue scan timestamp.
    pub scanned_at: u64,
}

/// The entity IDs and partial graph needed to render a page using existing presentation rules.
pub struct Window {
    /// Selected IDs in catalogue order.
    pub ids: Vec<Id>,
    /// Number of entities before pagination.
    pub total: usize,
    /// Original IDs are preserved and ordered. Only the presentation helpers
    /// may use this graph, since unrelated rows and reverse links are absent.
    pub catalog: Catalog,
    /// Canonical navigation keys when the request orders the catalogue by name.
    pub order: Option<PageOrder>,
    /// Year and initial distributions for the complete catalogue selection.
    pub histogram: Option<crate::query::browse::TrackHistogram>,
}

/// Sort keys for one projected row, using the same normalization as SQLite.
pub struct SortKey {
    /// Primary name or credited composer used for ordering.
    pub name: String,
    /// Secondary title when ordering by composer.
    pub title: Option<String>,
}

impl SortKey {
    /// Latin initial used by the catalogue index, or `#` for other characters.
    pub fn initial(&self) -> char {
        char::from(b"#ABCDEFGHIJKLMNOPQRSTUVWXYZ"[initial_bucket(&self.name)])
    }
}

/// Sorted window metadata. The keys match the projected rows in order.
pub struct PageOrder {
    /// Canonical row keys in page order.
    pub keys: Vec<SortKey>,
    /// First row and count for each initial across the complete selection.
    pub alphabet: Option<Vec<AlphabetLandmark>>,
}

/// One nonempty initial in the filtered and ordered catalogue.
#[derive(serde::Serialize)]
pub struct AlphabetLandmark {
    /// `#` or an uppercase ASCII letter.
    pub letter: char,
    /// Zero-based position of its first match in the requested order.
    pub offset: usize,
    /// Number of matching rows, including those outside the current page.
    pub count: usize,
}

fn initial_bucket(name: &str) -> usize {
    name.as_bytes()
        .first()
        .filter(|byte| byte.is_ascii_lowercase())
        .map_or(0, |byte| usize::from(byte - b'a' + 1))
}

/// Select a presentation window without reading unrelated audio or graph rows.
#[derive(Default)]
pub struct Selection<'a> {
    /// Trusted edition representatives selected before filtering and pagination.
    pub edition_ids: Option<&'a [Id]>,
    /// Exact canonical entity key, without the entity type prefix.
    pub reference: Option<&'a str>,
    /// An exclusive selection of exact keys, in request order.
    pub references: Option<&'a [String]>,
    /// Normalized catalogue name or album-artist search.
    pub query: &'a str,
    /// Order by the catalogue name rather than by identifier.
    pub by_name: bool,
    /// Order editions by their earliest known source-file addition; unknown dates remain last.
    pub by_added: bool,
    /// Order the album picker by the display title, retaining leading punctuation.
    pub picker_order: bool,
    /// Order releases by year, with undated releases last.
    pub chronological: bool,
    /// Reverse the selected order.
    pub descending: bool,
    /// Exact artist key for a release window.
    pub artist: Option<&'a str>,
    /// Administrator-entered artist sort names used by artist browsing.
    pub artist_display: Option<&'a crate::sources::Sources>,
    /// Exact label key for a release window.
    pub label: Option<&'a str>,
    /// Optional year interval and whether undated rows are admitted.
    pub years: Option<(u32, u32, bool)>,
    /// Inclusive interval for the earliest known source-file addition of an edition.
    pub added: Option<(i64, i64)>,
    /// Optional initial interval, where zero is the non-letter bucket.
    pub alphabet: Option<(u32, u32)>,
    /// Compute catalogue-wide landmarks for a name-ordered page.
    pub alphabet_index: bool,
    /// Compute year and initial distributions before pagination.
    pub histogram: bool,
    /// Restrict the release window to compilations.
    pub compilation: bool,
    /// Require more than one distinct disc.
    pub boxset: bool,
    /// Limit artist browse to principal album artists.
    pub principal: bool,
    /// IDs selected by trusted, current origin evidence.
    pub origin_artists: Option<&'a [Id]>,
    /// Exact genre names assigned to a related artist through credited releases.
    pub genres: &'a [String],
    /// Limit releases to exact composer identities (empty selects any composer).
    pub composers: Option<&'a [String]>,
}
impl Selection<'_> {
    fn plain(&self) -> bool {
        self.edition_ids.is_none()
            && self.reference.is_none()
            && self.references.is_none()
            && self.query.is_empty()
            && !self.by_name
            && !self.by_added
            && !self.picker_order
            && !self.chronological
            && !self.descending
            && self.artist.is_none()
            && self.label.is_none()
            && self.years.is_none()
            && self.added.is_none()
            && self.alphabet.is_none()
            && !self.alphabet_index
            && !self.histogram
            && !self.compilation
            && !self.boxset
            && !self.principal
            && self.origin_artists.is_none()
            && self.genres.is_empty()
            && self.composers.is_none()
    }
}

type Tables = BTreeMap<&'static str, BTreeMap<Id, Json>>;

struct SelectedRows {
    tables: Tables,
    ids: Vec<Id>,
    total: usize,
    order: Option<PageOrder>,
    histogram: Option<crate::query::browse::TrackHistogram>,
}

impl SelectedRows {
    fn unsorted((tables, ids, total): (Tables, Vec<Id>, usize)) -> Self {
        Self {
            tables,
            ids,
            total,
            order: None,
            histogram: None,
        }
    }
}

impl Reader {
    /// Open a ready SQLite catalogue without decoding its graph.
    pub fn open(path: &Path) -> Result<Option<Self>, StoreError> {
        let sql = read_connection(path)?;
        sql.create_scalar_function(
            "aede_normalize",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                Ok(context
                    .get::<Option<String>>(0)?
                    .map(|name| text::normalize(&name)))
            },
        )?;
        sql.execute_batch("BEGIN")?;
        let Some((payload, count)) = catalog_header(&sql)? else {
            return Ok(None);
        };
        let header = json::parse(&payload).map_err(StoreError::Parse)?;
        let format = header.field_u32("format_version").unwrap_or_default();
        if !(1..=super::super::FORMAT_VERSION).contains(&format) {
            return Err(StoreError::Version {
                found: format,
                expected: super::super::FORMAT_VERSION,
            });
        }
        let (revision, scanned_at): (i64, i64) = sql.query_row(
            "SELECT revision,scanned_at FROM catalog_header WHERE singleton=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let scanned_at = u64::try_from(scanned_at)
            .map_err(|_| StoreError::Invalid("invalid SQLite scan date"))?;
        if header.field_u64("scanned_at") != Some(scanned_at) {
            return Err(StoreError::Invalid("inconsistent SQLite scan date"));
        }
        let reader = Self {
            sql,
            header,
            revision,
            scanned_at,
        };
        if sql_count(reader.count("track")?)? != count {
            return Err(StoreError::Invalid(
                "SQLite track count differs from catalog",
            ));
        }
        Ok(Some(reader))
    }

    /// Count a dense table by seeking its final primary key.
    pub fn count(&self, table: &str) -> Result<usize, StoreError> {
        Ok(self
            .sql
            .query_row(
                "SELECT ordinal FROM catalog_row WHERE kind=? ORDER BY ordinal DESC LIMIT 1",
                [table],
                |row| row.get::<_, u32>(0),
            )
            .optional()?
            .map_or(0, |last| last as usize + 1))
    }

    /// Read watched roots and exclusions from the catalogue header alone.
    pub fn folder_roots(&self) -> Result<(Vec<String>, Vec<String>), StoreError> {
        Ok((
            super::super::string_list(self.header.get("roots"))?,
            super::super::string_list(self.header.get("excluded"))?,
        ))
    }

    /// Check an exact track key for a regular audio file without decoding its tags.
    pub fn has_ordinary_track(&self, path: &str) -> Result<bool, StoreError> {
        Ok(self
            .sql
            .query_row(ORDINARY_TRACK, [path], |row| row.get(0))?)
    }

    /// Earliest and latest known release dates for the client filter domain.
    pub fn years(&self) -> Result<Option<(u32, u32)>, StoreError> {
        let (low, high): (Option<u32>, Option<u32>) = self.sql.query_row(
            "SELECT min(json_extract(payload,'$.year')),max(json_extract(payload,'$.year'))
             FROM catalog_row WHERE kind='release'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(low.zip(high))
    }

    fn rows(
        &self,
        tables: &mut Tables,
        kind: &'static str,
        query: &str,
        args: impl rusqlite::Params,
    ) -> Result<(), StoreError> {
        let mut stmt = self.sql.prepare(query)?;
        Self::prepared_rows(tables, kind, &mut stmt, args)
    }

    fn prepared_rows(
        tables: &mut Tables,
        kind: &'static str,
        stmt: &mut rusqlite::Statement<'_>,
        args: impl rusqlite::Params,
    ) -> Result<(), StoreError> {
        let mut rows = stmt.query(args)?;
        let table = tables.entry(kind).or_default();
        while let Some(row) = rows.next()? {
            let id = row.get(0)?;
            if let std::collections::btree_map::Entry::Vacant(entry) = table.entry(id) {
                let payload: String = row.get(1)?;
                let parsed = json::parse(&payload).map_err(StoreError::Parse)?;
                if parsed.field_u32("id").is_some_and(|value| value != id) {
                    return Err(StoreError::Invalid(
                        "SQLite row identifier differs from its position",
                    ));
                }
                entry.insert(parsed);
            }
        }
        Ok(())
    }

    fn get(&self, tables: &mut Tables, kind: &'static str, id: Id) -> Result<(), StoreError> {
        if !tables
            .get(kind)
            .is_some_and(|table| table.contains_key(&id))
        {
            self.rows(
                tables,
                kind,
                "SELECT ordinal,payload FROM catalog_row WHERE kind=? AND ordinal=?",
                params![kind, id],
            )?;
            if !tables[kind].contains_key(&id) {
                return Err(StoreError::Invalid("missing SQLite projection dependency"));
            }
        }
        Ok(())
    }

    fn primary(
        &self,
        kind: &'static str,
        offset: usize,
        limit: usize,
    ) -> Result<(Tables, Vec<Id>, usize), StoreError> {
        let total = self.count(kind)?;
        let mut tables = Tables::new();
        let offset = offset.min(total);
        self.rows(&mut tables, kind, "SELECT ordinal,payload FROM catalog_row WHERE kind=? AND ordinal>=? ORDER BY ordinal LIMIT ?", params![kind,sql_count(offset)?,sql_count(limit)?])?;
        let ids: Vec<_> = tables[kind].keys().copied().collect();
        if ids.len() != limit.min(total - offset)
            || ids
                .iter()
                .enumerate()
                .any(|(index, id)| *id as usize != offset + index)
        {
            return Err(StoreError::Invalid("non-contiguous SQLite page"));
        }
        Ok((tables, ids, total))
    }

    fn release_reference(&self, key: &str) -> Result<Option<Id>, StoreError> {
        let tables = self.release_reference_rows(key)?;
        Ok(crate::user::EntityRef::new(EntityKind::Release, key).resolve(&self.graph(tables)?))
    }

    fn release_reference_rows(&self, key: &str) -> Result<Tables, StoreError> {
        use crate::user::split_release_key;
        let mut tables = Tables::new();
        let Some((_, folder)) = split_release_key(key) else {
            return Ok(tables);
        };
        let legacy_parent =
            text::disc_folder(text::file_name(folder)).map(|_| text::folder(folder));
        self.rows(
            &mut tables,
            "release",
            "SELECT ordinal,payload FROM catalog_row WHERE kind='release'
             AND json_extract(payload,'$.folder') IN (?,?)",
            params![folder, legacy_parent],
        )?;
        let ids: Vec<_> = tables["release"].keys().copied().collect();
        self.releases(&mut tables, ids)?;
        Ok(tables)
    }

    /// Read a release and its primary artist to locate its cover without loading its tracks.
    pub fn release_artwork(&self, key: &str) -> Result<Catalog, StoreError> {
        let mut tables = Tables::new();
        self.releases(&mut tables, self.release_reference(key)?)?;
        self.graph(tables)
    }

    /// Artwork location needs the artist and their principal release folders.
    pub fn artist_artwork(&self, key: &str) -> Result<Catalog, StoreError> {
        let mut tables = Tables::new();
        if let Some(id) = self.artist_id(key)? {
            self.get(&mut tables, "artist", id)?;
            self.rows(
                &mut tables,
                "release",
                "SELECT ordinal,payload FROM catalog_row
                 WHERE kind='release' AND json_extract(payload,'$.album_artist_id')=?",
                [id],
            )?;
        }
        self.graph(tables)
    }

    fn selected(
        &self,
        kind: &'static str,
        offset: usize,
        limit: usize,
        selection: &Selection<'_>,
    ) -> Result<SelectedRows, StoreError> {
        let album = kind == "release";
        let resolve = |key: &str| {
            if album {
                self.release_reference(key)
            } else {
                self.artist_id(key)
            }
        };
        if let Some(keys) = selection.references {
            let mut ids = Vec::new();
            let mut seen = BTreeSet::new();
            for key in keys {
                let id = resolve(key)?;
                if let Some(id) = id.filter(|id| {
                    seen.insert(*id) && selection.edition_ids.is_none_or(|ids| ids.contains(id))
                }) {
                    ids.push(id);
                }
            }
            let total = ids.len();
            let ids: Vec<_> = ids.into_iter().skip(offset).take(limit).collect();
            let mut tables = Tables::new();
            tables.entry(kind).or_default();
            for id in &ids {
                self.get(&mut tables, kind, *id)?;
            }
            return Ok(SelectedRows::unsorted((tables, ids, total)));
        }
        if selection.plain() {
            return self
                .primary(kind, offset, limit)
                .map(SelectedRows::unsorted);
        }
        let mut reference_id = None;
        if let Some(key) = selection.reference {
            reference_id = resolve(key)?;
            if reference_id.is_none() {
                let mut tables = Tables::new();
                tables.entry(kind).or_default();
                return Ok(SelectedRows::unsorted((tables, Vec::new(), 0)));
            }
        }
        // Only fixed SQL expressions are interpolated. All request data is bound.
        let (mut name, title, join, artist_name) = if album {
            (
                "json_extract(r.payload,'$.key')",
                "json_extract(r.payload,'$.key')",
                "LEFT JOIN catalog_row a ON a.kind='artist' AND a.ordinal=json_extract(r.payload,'$.album_artist_id')",
                "coalesce(json_extract(a.payload,'$.key'),'') || ' ' || coalesce(aede_normalize(json_extract(a.payload,'$.name')),'')",
            )
        } else {
            (
                "coalesce(nullif(aede_normalize(json_extract(r.payload,'$.sort_name')),''),aede_normalize(json_extract(r.payload,'$.name')))",
                "aede_normalize(json_extract(r.payload,'$.name'))",
                "",
                "json_extract(r.payload,'$.key')",
            )
        };
        let mut order_name = name;
        if album {
            // Keep the search key independent from the display order. Ordinary titles retain
            // their catalogue key; punctuation-led titles use the same order as the picker.
            self.sql.create_scalar_function(
                "aede_initial",
                1,
                rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
                |context| Ok(crate::query::browse::initial(context.get_raw(0).as_str()?) as u32),
            )?;
            self.sql.create_scalar_function(
                "aede_album_title",
                2,
                rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
                |context| {
                    Ok(text::album_title_sort_key(
                        context.get_raw(0).as_str()?,
                        context.get_raw(1).as_str_or_null()?,
                    ))
                },
            )?;
            order_name = "aede_album_title(json_extract(r.payload,'$.title'),json_extract(r.payload,'$.key'))";
        }
        if !album && let Some(sources) = selection.artist_display {
            let mut names = BTreeMap::new();
            for record in &sources.records {
                if let Some((name, _)) = crate::sources::display_names(record) {
                    names
                        .entry(record.key.clone())
                        .or_insert_with(|| text::normalize(name));
                }
            }
            if !names.is_empty() {
                self.sql.create_scalar_function(
                    "aede_manual_artist_sort",
                    1,
                    rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
                    move |context| Ok(names.get(context.get::<String>(0)?.as_str()).cloned()),
                )?;
                name = "coalesce(aede_manual_artist_sort(json_extract(r.payload,'$.key')),nullif(aede_normalize(json_extract(r.payload,'$.sort_name')),''),aede_normalize(json_extract(r.payload,'$.name')))";
                order_name = name;
            }
        }
        let release_filter = if album {
            "AND (:artist IS NULL OR r.ordinal IN (
               SELECT ar.release FROM browse_artist_release ar WHERE ar.artist=:artist))
             AND (:genres IS NULL OR r.ordinal IN (
                SELECT ar.release FROM catalog_row g
                CROSS JOIN browse_artist_genre edge ON edge.genre=g.ordinal
                CROSS JOIN browse_artist_release ar ON ar.artist=edge.artist
                WHERE g.kind='genre' AND json_extract(g.payload,'$.name') IN (SELECT value FROM json_each(:genres))))
             AND (:year_low IS NULL OR json_extract(r.payload,'$.year') BETWEEN :year_low AND :year_high
               OR (:unknown AND json_extract(r.payload,'$.year') IS NULL))
             AND (:added_low IS NULL OR (
                 SELECT CASE WHEN count(*)=count(json_extract(f.payload,'$.added_at'))
                     THEN min(json_extract(f.payload,'$.added_at')) END
                 FROM json_each(r.payload,'$.track_ids') p
                 LEFT JOIN catalog_row t ON t.kind='track' AND t.ordinal=p.value
                 LEFT JOIN catalog_row f ON f.kind='file' AND f.ordinal=json_extract(t.payload,'$.file_id')
             ) BETWEEN :added_low AND :added_high)
             AND (NOT :compilation OR json_extract(r.payload,'$.is_compilation')=1)
             AND (NOT :boxset OR (
                 SELECT count(DISTINCT max(coalesce(json_extract(t.payload,'$.disc_no'),1),1))
                 FROM json_each(r.payload,'$.track_ids') p JOIN catalog_row t ON t.kind='track' AND t.ordinal=p.value
             )>1)"
        } else {
            "AND (NOT :principal OR r.ordinal IN (SELECT id FROM browse_principal_artist))
             AND (:origin_artists IS NULL OR r.ordinal IN (SELECT value FROM json_each(:origin_artists)))
             AND (:genres IS NULL OR r.ordinal IN (
                SELECT edge.artist FROM catalog_row g
                CROSS JOIN browse_artist_genre edge ON edge.genre=g.ordinal
                WHERE g.kind='genre' AND json_extract(g.payload,'$.name') IN (SELECT value FROM json_each(:genres))))
             AND (:year_low IS NULL OR EXISTS (
                SELECT 1 FROM browse_artist_release ar JOIN catalog_row release
                ON release.kind='release' AND release.ordinal=ar.release
                WHERE ar.artist=r.ordinal AND (json_extract(release.payload,'$.year') BETWEEN :year_low AND :year_high
                    OR (:unknown AND json_extract(release.payload,'$.year') IS NULL)))
                OR (:unknown AND NOT EXISTS (SELECT 1 FROM browse_artist_release ar WHERE ar.artist=r.ordinal)))"
        };
        let composer_join = if selection.composers.is_some() {
            "JOIN (
                SELECT edge.release, min(aede_normalize(json_extract(credit.payload,'$.name'))) AS name
                FROM browse_composer_release edge JOIN catalog_row credit
                    ON credit.kind='artist' AND credit.ordinal=edge.artist
                WHERE json_array_length(:composers)=0 OR edge.artist IN
                    (SELECT value FROM json_each(:composers))
                GROUP BY edge.release
             ) composer ON composer.release=r.ordinal"
        } else {
            ""
        };
        let initial = if album {
            // Collection filters use the title's first character, including
            // articles; alphabet landmarks still describe the chosen sort key.
            "aede_initial(json_extract(r.payload,'$.title'))".to_owned()
        } else {
            format!(
                "CASE WHEN substr({order_name},1,1) BETWEEN 'a' AND 'z' THEN unicode({order_name})-96 ELSE 0 END"
            )
        };
        let identity = if reference_id.is_some() {
            "AND r.ordinal=:reference"
        } else {
            ""
        };
        let label_filter = if album && selection.label.is_some() {
            "AND r.ordinal IN (
                SELECT b.release FROM catalog_row l
                CROSS JOIN browse_label_release b ON b.label=l.ordinal
                WHERE l.kind='label' AND json_extract(l.payload,'$.key')=:label)"
        } else {
            ""
        };
        let composer_text = if selection.composers.is_some() {
            "OR instr(composer.name,:q)>0"
        } else {
            ""
        };
        let extra_search = if album {
            "OR instr(CAST(json_extract(r.payload,'$.year') AS TEXT),:q)>0
             OR EXISTS(SELECT 1 FROM json_each(a.payload,'$.aliases') alias
                       WHERE instr(alias.value,:q)>0)"
        } else {
            "OR instr(json_extract(r.payload,'$.mbid'),:q)>0
             OR EXISTS(SELECT 1 FROM json_each(r.payload,'$.aliases') alias
                       WHERE instr(alias.value,:q)>0)"
        };
        let edition_filter = if album && selection.edition_ids.is_some() {
            "AND r.ordinal IN (SELECT value FROM json_each(:edition_ids))"
        } else {
            ""
        };
        let edition_ids = selection
            .edition_ids
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| StoreError::Invalid("invalid edition selection"))?;
        let from = format!(
            "FROM catalog_row r {join} {composer_join}
             WHERE r.kind='{kind}' {identity} {label_filter} {edition_filter}
             AND (:q='' OR instr({title},:q)>0 OR instr(({artist_name}),:q)>0
                  OR instr({name},:q)>0 {composer_text} {extra_search})
             AND (:alpha_low IS NULL OR ({initial}) BETWEEN :alpha_low AND :alpha_high)
             {release_filter}"
        );
        let (year_low, year_high, unknown) = selection
            .years
            .map_or((None, None, false), |(low, high, unknown)| {
                (Some(low), Some(high), unknown)
            });
        let (alpha_low, alpha_high) = selection
            .alphabet
            .map_or((None, None), |(low, high)| (Some(low), Some(high)));
        let origin_artists = selection
            .origin_artists
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| StoreError::Invalid("invalid origin selection"))?;
        let genres = (!selection.genres.is_empty())
            .then(|| serde_json::to_string(selection.genres))
            .transpose()
            .map_err(|_| StoreError::Invalid("invalid genre selection"))?;
        // Keep unresolved selections nonempty: [] intentionally means every composer.
        let composer_ids = selection
            .composers
            .map(|keys| {
                keys.iter()
                    .map(|key| self.artist_id(key).map(|id| id.map_or(-1, i64::from)))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?;
        let composers = composer_ids
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| StoreError::Invalid("invalid composer selection"))?;
        let query = text::normalize(selection.query);
        // A supplied unresolved identity remains an empty filter, never an absent one.
        let artist_id = match (album, selection.artist) {
            (true, Some(key)) => Some(self.artist_id(key)?.map_or(-1, i64::from)),
            _ => None,
        };
        let mut args: Vec<(&str, &dyn rusqlite::ToSql)> = vec![
            (":q", &query),
            (":alpha_low", &alpha_low),
            (":alpha_high", &alpha_high),
            (":year_low", &year_low),
            (":year_high", &year_high),
            (":unknown", &unknown),
            (":genres", &genres),
        ];
        if album && edition_ids.is_some() {
            args.push((":edition_ids", &edition_ids));
        }
        if reference_id.is_some() {
            args.push((":reference", &reference_id));
        }
        let (added_low, added_high) = selection.added.unzip();
        if album {
            args.extend([
                (":added_low", &added_low as &dyn rusqlite::ToSql),
                (":added_high", &added_high),
                (":artist", &artist_id as &dyn rusqlite::ToSql),
                (":compilation", &selection.compilation),
                (":boxset", &selection.boxset),
            ]);
            if let Some(composers) = &composers {
                args.push((":composers", composers));
            }
            if let Some(label) = &selection.label {
                args.push((":label", label));
            }
        } else {
            args.extend([
                (":principal", &selection.principal as &dyn rusqlite::ToSql),
                (":origin_artists", &origin_artists),
            ]);
        }
        let histogram = selection
            .histogram
            .then(|| self.selection_histogram(album, &from, &initial, &args))
            .transpose()?;
        let direction = if selection.descending { "DESC" } else { "ASC" };
        let sort_key = if selection.composers.is_some() {
            "composer.name"
        } else {
            order_name
        };
        let (total, alphabet) = if selection.alphabet_index {
            let (total, entries) = self.alphabet_landmarks(&from, sort_key, direction, &args)?;
            (total, Some(entries))
        } else {
            let total =
                self.sql
                    .query_row(&format!("SELECT count(*) {from}"), args.as_slice(), |row| {
                        row.get::<_, u32>(0)
                    })?;
            (total as usize, None)
        };
        let order = if selection.composers.is_some() {
            format!("{sort_key} {direction}, {order_name} {direction}, r.ordinal {direction}")
        } else if album && selection.by_added {
            let added = "(SELECT CASE WHEN count(*)=count(json_extract(f.payload,'$.added_at')) \
                THEN min(json_extract(f.payload,'$.added_at')) END \
                FROM json_each(r.payload,'$.track_ids') p \
                LEFT JOIN catalog_row t ON t.kind='track' AND t.ordinal=p.value \
                LEFT JOIN catalog_row f ON f.kind='file' AND f.ordinal=json_extract(t.payload,'$.file_id'))";
            format!("{added} IS NULL, {added} {direction}, r.ordinal {direction}")
        } else if album && selection.picker_order {
            format!(
                "aede_album_title(json_extract(r.payload,'$.title'),NULL) {direction}, r.ordinal {direction}"
            )
        } else if selection.chronological {
            format!(
                "json_extract(r.payload,'$.year') IS NULL, \
             json_extract(r.payload,'$.year') {direction}, \
             aede_album_title(json_extract(r.payload,'$.title'),aede_normalize(json_extract(r.payload,'$.title'))) {direction}, r.ordinal"
            )
        } else if selection.by_name {
            format!("{sort_key} {direction}, r.ordinal ASC")
        } else {
            format!("r.ordinal {direction}")
        };
        let limit = sql_count(limit)?;
        let offset = sql_count(offset.min(total))?;
        let mut window_args = args;
        window_args.extend([
            (":limit", &limit as &dyn rusqlite::ToSql),
            (":offset", &offset),
        ]);
        let ordered = selection.by_name || selection.composers.is_some();
        let columns = if selection.composers.is_some() {
            format!(", {sort_key}, {order_name}")
        } else if ordered {
            format!(", {sort_key}, NULL")
        } else {
            String::new()
        };
        let mut statement = self.sql.prepare(&format!(
            "SELECT r.ordinal{columns} {from} ORDER BY {order} LIMIT :limit OFFSET :offset"
        ))?;
        let mut ids = Vec::new();
        let mut keys = Vec::new();
        let mut rows = statement.query(window_args.as_slice())?;
        while let Some(row) = rows.next()? {
            ids.push(row.get(0)?);
            if ordered {
                keys.push(SortKey {
                    name: row.get(1)?,
                    title: row.get(2)?,
                });
            }
        }
        let mut tables = Tables::new();
        tables.entry(kind).or_default();
        for id in &ids {
            self.get(&mut tables, kind, *id)?;
        }
        Ok(SelectedRows {
            tables,
            ids,
            total,
            order: ordered.then_some(PageOrder { keys, alphabet }),
            histogram,
        })
    }

    fn selection_histogram(
        &self,
        album: bool,
        from: &str,
        initial: &str,
        args: &[(&str, &dyn rusqlite::ToSql)],
    ) -> rusqlite::Result<crate::query::browse::TrackHistogram> {
        let count_bins = |statement: &str, reset: [&str; 2]| {
            let unbounded = Option::<u32>::None;
            let params: Vec<(&str, &dyn rusqlite::ToSql)> = args
                .iter()
                .map(|&(name, value)| {
                    (
                        name,
                        if reset.contains(&name) {
                            &unbounded
                        } else {
                            value
                        },
                    )
                })
                .collect();
            self.sql
                .prepare(statement)?
                .query_map(params.as_slice(), |row| {
                    Ok((row.get(0)?, row.get::<_, u32>(1)? as usize))
                })?
                .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        };
        let years = if album {
            let year = "json_extract(r.payload,'$.year')";
            format!("SELECT {year},count(*) {from} AND {year} IS NOT NULL GROUP BY 1")
        } else {
            let year = "json_extract(release.payload,'$.year')";
            format!(
                "WITH selected AS (SELECT r.ordinal AS id {from})
                 SELECT {year},count(DISTINCT selected.id) FROM selected
                 JOIN browse_artist_release ar ON ar.artist=selected.id
                 JOIN catalog_row release ON release.kind='release' AND release.ordinal=ar.release
                 WHERE {year} IS NOT NULL GROUP BY 1"
            )
        };
        Ok(crate::query::browse::TrackHistogram::from_counts(
            count_bins(&years, [":year_low", ":year_high"])?,
            count_bins(
                &format!("SELECT {initial},count(*) {from} GROUP BY 1"),
                [":alpha_low", ":alpha_high"],
            )?,
        ))
    }

    fn alphabet_landmarks(
        &self,
        from: &str,
        sort_key: &str,
        direction: &str,
        args: &[(&str, &dyn rusqlite::ToSql)],
    ) -> Result<(usize, Vec<AlphabetLandmark>), StoreError> {
        // An initial can have several blocks: punctuation, digits and other scripts all
        // share `#`. Count their full population, and retain the first offset in sort order.
        let mut statement = self.sql.prepare(&format!(
            "SELECT substr({sort_key},1,1) AS leading, count(*) {from}
             GROUP BY leading ORDER BY leading {direction}"
        ))?;
        let mut bins = [None; 27];
        let mut offset = 0;
        let mut rows = statement.query(args)?;
        while let Some(row) = rows.next()? {
            let leading: String = row.get(0)?;
            let count = row.get::<_, u32>(1)? as usize;
            let (first, accumulated) = bins[initial_bucket(&leading)].get_or_insert((offset, 0));
            debug_assert!(*first <= offset);
            *accumulated += count;
            offset += count;
        }
        let entries = b"#ABCDEFGHIJKLMNOPQRSTUVWXYZ"
            .iter()
            .zip(bins)
            .filter_map(|(&letter, bin)| {
                let (offset, count) = bin?;
                Some(AlphabetLandmark {
                    letter: char::from(letter),
                    offset,
                    count,
                })
            })
            .collect();
        Ok((offset, entries))
    }

    fn graph(&self, tables: Tables) -> Result<Catalog, StoreError> {
        let mut document = self.header.clone();
        for (kind, rows) in tables {
            document.set(kind, Json::Arr(rows.into_values().collect()));
        }
        super::super::decode_catalog(&document, true)
    }

    fn releases(
        &self,
        tables: &mut Tables,
        ids: impl IntoIterator<Item = Id>,
    ) -> Result<(), StoreError> {
        for id in ids {
            self.get(tables, "release", id)?;
            if let Some(group) = tables["release"][&id].field_u32("release_group_id") {
                self.get(tables, "release_group", group)?;
            }
            if let Some(artist) = tables["release"][&id].field_u32("album_artist_id") {
                self.get(tables, "artist", artist)?;
            }
        }
        Ok(())
    }

    fn credit_target(
        &self,
        tables: &mut Tables,
        kind: EntityKind,
        id: Id,
    ) -> Result<(), StoreError> {
        self.rows(tables, "credit", "SELECT ordinal,payload FROM catalog_row WHERE kind='credit' AND json_extract(payload,'$.entity_kind')=? AND json_extract(payload,'$.entity_id')=?", params![kind.as_str(),id])
    }

    fn genres(&self, tables: &mut Tables, releases: &[Id]) -> Result<(), StoreError> {
        for id in releases {
            self.rows(tables, "genre_link", "SELECT ordinal,payload FROM catalog_row WHERE kind='genre_link' AND json_extract(payload,'$.entity_kind')='release' AND json_extract(payload,'$.entity_id')=?", [id])?;
        }
        for id in fields(tables, "genre_link", "genre_id") {
            self.get(tables, "genre", id)?;
        }
        Ok(())
    }

    /// Read selected artists, their credited releases, genres and collaborations.
    pub fn artists(&self, offset: usize, limit: usize) -> Result<Window, StoreError> {
        self.select_artists(offset, limit, &Selection::default())
    }

    /// Read the Artists view's principal identities and their release folders.
    pub fn artists_for_artwork(&self, first_id: i64, limit: usize) -> Result<Catalog, StoreError> {
        let mut tables = Tables::new();
        self.rows(
            &mut tables,
            "artist",
            "SELECT a.ordinal,a.payload FROM browse_principal_artist p
             CROSS JOIN catalog_row a ON a.kind='artist' AND a.ordinal=p.id
             WHERE p.id>=? ORDER BY p.id LIMIT ?",
            params![first_id, sql_count(limit)?],
        )?;
        let artists = &tables["artist"];
        if let (Some(first), Some(last)) = (
            artists.keys().next().copied(),
            artists.keys().next_back().copied(),
        ) {
            self.rows(
                &mut tables,
                "release",
                "SELECT ordinal,payload FROM catalog_row
                 WHERE kind='release' AND json_extract(payload,'$.album_artist_id') BETWEEN ? AND ?",
                params![first, last],
            )?;
        }
        self.graph(tables)
    }

    /// Read an artist page selected by name or canonical identity.
    pub fn select_artists(
        &self,
        offset: usize,
        limit: usize,
        selection: &Selection<'_>,
    ) -> Result<Window, StoreError> {
        let SelectedRows {
            mut tables,
            ids,
            total,
            order,
            histogram,
        } = self.selected("artist", offset, limit, selection)?;
        let mut releases = BTreeSet::new();
        let mut associations = BTreeSet::new();
        let mut credited = self
            .sql
            .prepare("SELECT release FROM browse_artist_release WHERE artist=?")?;
        for id in &ids {
            for release in credited.query_map([id], |row| row.get::<_, Id>(0))? {
                let release = release?;
                releases.insert(release);
                associations.insert((*id, release));
            }
            self.rows(&mut tables, "relation", "SELECT ordinal,payload FROM catalog_row WHERE kind='relation' AND json_extract(payload,'$.source_kind')='artist' AND json_extract(payload,'$.source_id')=? AND json_extract(payload,'$.target_kind')='artist' AND json_extract(payload,'$.kind')='collaborated'", [id])?;
        }
        for (ordinal, (artist, release)) in associations.into_iter().enumerate() {
            let mut edge = Json::obj();
            edge.set("artist_id", artist.into());
            edge.set("entity_kind", "release".into());
            edge.set("entity_id", release.into());
            tables
                .entry("credit")
                .or_default()
                .insert(ordinal as Id, edge);
        }
        let releases: Vec<_> = releases.into_iter().collect();
        self.releases(&mut tables, releases.iter().copied())?;
        self.genres(&mut tables, &releases)?;
        for id in fields(&tables, "relation", "target_id") {
            self.get(&mut tables, "artist", id)?;
        }
        Ok(Window {
            ids,
            total,
            catalog: self.graph(tables)?,
            order,
            histogram,
        })
    }

    /// Read album cards with only their own tracks, formats, genres and contributors.
    pub fn albums(&self, offset: usize, limit: usize) -> Result<Window, StoreError> {
        self.select_albums(offset, limit, &Selection::default())
    }

    /// Read a release page selected by catalogue facts or canonical identity.
    pub fn select_albums(
        &self,
        offset: usize,
        limit: usize,
        selection: &Selection<'_>,
    ) -> Result<Window, StoreError> {
        let SelectedRows {
            tables,
            ids,
            total,
            order,
            histogram,
        } = self.selected("release", offset, limit, selection)?;
        let mut window = self.album_window(tables, ids, total)?;
        window.order = order;
        window.histogram = histogram;
        Ok(window)
    }

    fn album_window(
        &self,
        mut tables: Tables,
        ids: Vec<Id>,
        total: usize,
    ) -> Result<Window, StoreError> {
        tables.entry("release").or_default();
        self.releases(&mut tables, ids.iter().copied())?;
        self.genres(&mut tables, &ids)?;
        let tracks: BTreeSet<_> = tables["release"]
            .values()
            .flat_map(|row| {
                row.get("track_ids")
                    .and_then(Json::as_arr)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Json::as_u32)
            })
            .collect();
        for id in &ids {
            self.credit_target(&mut tables, EntityKind::Release, *id)?;
        }
        for id in tracks {
            self.get(&mut tables, "track", id)?;
            self.credit_target(&mut tables, EntityKind::Track, id)?;
        }
        for id in fields(&tables, "track", "recording_id") {
            self.get(&mut tables, "recording", id)?;
            self.credit_target(&mut tables, EntityKind::Recording, id)?;
        }
        let works: BTreeSet<_> = tables
            .get("recording")
            .into_iter()
            .flat_map(|rows| rows.values())
            .flat_map(|row| {
                row.get("work_ids")
                    .and_then(Json::as_arr)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Json::as_u32)
            })
            .collect();
        for id in works {
            self.credit_target(&mut tables, EntityKind::Work, id)?;
        }
        for id in fields(&tables, "credit", "artist_id") {
            self.get(&mut tables, "artist", id)?;
        }
        self.files(&mut tables)?;
        Ok(Window {
            ids,
            total,
            catalog: self.graph(tables)?,
            order: None,
            histogram: None,
        })
    }

    fn files(&self, tables: &mut Tables) -> Result<(), StoreError> {
        for id in fields(tables, "track", "file_id") {
            self.get(tables, "file", id)?;
        }
        Ok(())
    }

    /// Read one indexed window of tracks, with current retained analyses for those files.
    pub fn tracks(
        &self,
        data_dir: &Path,
        offset: usize,
        limit: usize,
        query: &str,
    ) -> Result<Window, StoreError> {
        let page = track_window_on(&self.sql, offset, limit, query)?;
        self.project_tracks(data_dir, page.ids, page.total)
    }

    fn project_tracks(
        &self,
        data_dir: &Path,
        ids: Vec<Id>,
        total: usize,
    ) -> Result<Window, StoreError> {
        let mut tables = Tables::new();
        for id in &ids {
            self.get(&mut tables, "track", *id)?;
        }
        self.files(&mut tables)?;
        let releases = fields(&tables, "track", "release_id");
        self.releases(&mut tables, releases)?;
        Ok(Window {
            ids,
            total,
            catalog: self.with_analyses(data_dir, tables, false)?,
            order: None,
            histogram: None,
        })
    }
    fn with_analyses(
        &self,
        data_dir: &Path,
        mut tables: Tables,
        file_evidence: bool,
    ) -> Result<Catalog, StoreError> {
        let paths = tables
            .get("file")
            .into_iter()
            .flat_map(|rows| rows.values())
            .filter_map(|row| row.field_str("path"))
            .collect::<BTreeSet<_>>();
        let retained = crate::conclusions::load(&crate::conclusions::conclusions_path(data_dir))?;
        if retained.is_none() {
            for path in &paths {
                self.rows(&mut tables, "analysis", "SELECT ordinal,payload FROM catalog_row WHERE kind='analysis' AND json_extract(payload,'$.path')=?", [path])?;
            }
        }
        let mut catalog = self.graph(tables)?;
        if let Some(retained) = retained {
            if file_evidence {
                retained.attach_files(&mut catalog);
            }
            catalog.analyses = retained
                .analyses
                .into_iter()
                .filter(|record| paths.contains(&record.path))
                .collect();
        }
        Ok(catalog)
    }

    /// Read label metadata without loading any release rows.
    pub fn labels(&self) -> Result<Catalog, StoreError> {
        let (tables, _, _) = self.primary("label", 0, self.count("label")?)?;
        self.graph(tables)
    }

    /// Read a single known label by key, without loading its releases.
    pub fn label_metadata(&self, key: &str) -> Result<Catalog, StoreError> {
        let mut tables = Tables::new();
        self.rows(
            &mut tables,
            "label",
            "SELECT ordinal,payload FROM catalog_row
             WHERE kind='label' AND json_extract(payload,'$.key')=?",
            [key],
        )?;
        self.graph(tables)
    }

    /// Read label release counts from the reverse association index.
    pub fn label_counts(&self) -> Result<BTreeMap<Id, usize>, StoreError> {
        let mut statement = self
            .sql
            .prepare("SELECT label,count(*) FROM browse_label_release GROUP BY label")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get::<_, u32>(1)?)))?;
        rows.map(|row| {
            let (id, count) = row?;
            Ok((id, count as usize))
        })
        .collect()
    }

    /// The first three distinct, valid edition identifiers attached to this label.
    pub fn label_logo_editions(&self, label: Id) -> Result<Vec<String>, StoreError> {
        let mut statement = self.sql.prepare(
            "SELECT DISTINCT lower(json_extract(c.payload,'$.mbid')) AS id
             FROM browse_label_release b JOIN catalog_row c
               ON c.kind='release' AND c.ordinal=b.release
             WHERE b.label=? AND length(id)=36
               AND substr(id,9,1)='-' AND substr(id,14,1)='-'
               AND substr(id,19,1)='-' AND substr(id,24,1)='-'
               AND length(replace(id,'-',''))=32
               AND replace(id,'-','') NOT GLOB '*[^0-9a-f]*'
             ORDER BY id LIMIT 3",
        )?;
        let rows = statement.query_map([label], |row| row.get(0))?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Read one known label with its release references.
    pub fn label(&self, id: Id) -> Result<Catalog, StoreError> {
        let mut tables = Tables::new();
        self.get(&mut tables, "label", id)?;
        self.label_releases(&mut tables, &[id])?;
        self.graph(tables)
    }

    fn label_releases(&self, tables: &mut Tables, labels: &[Id]) -> Result<(), StoreError> {
        for label in labels {
            self.rows(tables, "release", "SELECT c.ordinal,c.payload FROM browse_label_release b JOIN catalog_row c ON c.kind='release' AND c.ordinal=b.release WHERE b.label=?", [label])?;
        }
        for id in fields(tables, "release", "album_artist_id") {
            self.get(tables, "artist", id)?;
        }
        Ok(())
    }
}

fn fields(tables: &Tables, kind: &str, field: &str) -> BTreeSet<Id> {
    tables
        .get(kind)
        .into_iter()
        .flat_map(|table| table.values())
        .filter_map(|row| row.field_u32(field))
        .collect()
}
