//! Indexed reads of the graph rows used by catalogue presentation.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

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
    CREATE INDEX IF NOT EXISTS browse_release_artist ON release(album_artist_id);
    CREATE INDEX IF NOT EXISTS browse_credit_artist ON credit(artist_id);
    CREATE INDEX IF NOT EXISTS browse_credit_target ON credit(entity_kind,entity_id);
    CREATE INDEX IF NOT EXISTS browse_genre_target ON genre_link(entity_kind,entity_id);
    CREATE INDEX IF NOT EXISTS browse_relation_artist ON relation(source_kind,source_id);
    CREATE TABLE IF NOT EXISTS browse_label_release (
      label INTEGER NOT NULL, release INTEGER NOT NULL, PRIMARY KEY(label,release)
    ) WITHOUT ROWID;
    INSERT OR IGNORE INTO browse_label_release SELECT value,owner FROM release_label_ids;
";
const REFERENCE_INDEXES: &str = "
    CREATE INDEX IF NOT EXISTS browse_release_folder ON release(folder);
    CREATE INDEX IF NOT EXISTS browse_artist_key ON artist(key);
    CREATE INDEX IF NOT EXISTS browse_artist_uuid ON artist(mbid COLLATE NOCASE) WHERE mbid IS NOT NULL;
    CREATE INDEX IF NOT EXISTS browse_label_key ON label(key);
";

// Keep the decimal JSON token for comparison. Numeric extraction rounds
// unsigned dates beyond SQLite's signed integer range to a floating value.
const RELEASE_ADDED_KEY: &str = "(
    SELECT CASE WHEN count(*)=count(nullif(json_extract(f.metadata_json,'$.added_at'),0))
        THEN min(substr('00000000000000000000' || (f.metadata_json -> '$.added_at'),-20)) END
    FROM release_track_ids p
    LEFT JOIN track t ON t.ordinal=p.value
    LEFT JOIN file f ON f.ordinal=t.file_id
    WHERE p.owner=r.ordinal
)";

// Start from the indexed source path and seek only that file's tracks.
const ORDINARY_TRACK: &str = "
    SELECT EXISTS(
      SELECT 1 FROM catalog_file f
      CROSS JOIN catalog_track t ON t.kind='track'
        AND t.file_id=+f.ordinal
      WHERE f.kind='file' AND f.path=?
        AND json_extract(t.metadata_json,'$.image_member') IS NULL
        AND json_extract(t.metadata_json,'$.sacd') IS NULL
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

type IndexStatus = (bool, bool, bool, bool, bool, bool, bool);

fn index_status(read: &Connection) -> Result<IndexStatus, StoreError> {
    let status: IndexStatus = read.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='browse_label_release')
                  AND (SELECT count(*) FROM sqlite_schema WHERE type='index' AND name IN
                       ('browse_release_artist','browse_credit_artist','browse_credit_target',
                        'browse_genre_target','browse_relation_artist'))=5,
                (SELECT count(*) FROM sqlite_schema WHERE type='index' AND name IN
                       ('browse_release_folder','browse_artist_key','browse_label_key','browse_artist_uuid'))=4,
                (SELECT count(*) FROM sqlite_schema
                 WHERE (type='table' AND name IN ('browse_artist_release','browse_composer_release'))
                    OR (type='index' AND name IN
                        ('browse_artist_release_reverse','browse_composer_release_reverse')))=4,
                EXISTS(SELECT 1 FROM sqlite_schema WHERE name='browse_principal_artist'),
                EXISTS(SELECT 1 FROM sqlite_schema WHERE name='browse_artist_genre'),
                (SELECT count(*) FROM sqlite_schema
                 WHERE (type='table' AND name IN
                        ('browse_track_navigation','browse_track_bins','browse_biography_name'))
                    OR (type='index' AND name IN
                        ('browse_track_year_initial','browse_file_path','browse_track_file','browse_artist_mbid')))=7,
                (SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN
                    ('track_text','track_search'))=2",
        [],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
            ))
        },
    )?;
    Ok(status)
}

pub(super) fn indexes_complete(read: &Connection) -> Result<bool, StoreError> {
    Ok(index_status(read)? == (true, true, true, true, true, true, true))
}

pub(super) use navigation::retitle;

/// Install the derived indexes on catalogues written before indexed presentation.
/// The caller holds the data directory writer lock.
pub fn prepare(path: &Path) -> Result<(), StoreError> {
    normalized::upgrade(path)?;
    // Validate the publication before an older set of indexes can be changed.
    let reader = match Reader::open(path) {
        Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _)))
            if code.extended_code == rusqlite::ffi::SQLITE_READONLY_ROLLBACK =>
        {
            // An interrupted index transaction needs SQLite's own rollback.
            // Only this writer-locked migration may open a recovery writer.
            recover_rollback(path)?;
            Reader::open(path)?
        }
        result => result?,
    };
    drop(reader);
    let read = read_connection(path)?;
    let (base, reference, facets, principal, genres, navigation, search) = index_status(&read)?;
    if base && reference && facets && principal && genres && navigation && search {
        return Ok(());
    }
    drop(read);
    let mut write = connection(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let transaction = write.transaction()?;
    if !search {
        repair_search(&transaction)?;
    }
    if !base {
        transaction.execute_batch(INDEXES)?;
    }
    transaction.execute_batch(REFERENCE_INDEXES)?;
    if !facets {
        transaction.execute_batch(
            "DROP TABLE IF EXISTS browse_artist_release;
             DROP TABLE IF EXISTS browse_composer_release;",
        )?;
        transaction.execute_batch(facets::FACET_INDEXES)?;
    }
    if !principal {
        transaction.execute_batch(facets::PRINCIPAL_INDEX)?;
    }
    if !genres || !facets {
        transaction.execute_batch("DROP TABLE IF EXISTS browse_artist_genre;")?;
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
    track_count: usize,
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
    /// Group matching editions before counting or paging, using these owner preferences.
    pub grouped_editions: Option<&'a [crate::user::EntityRef]>,
    /// Exact canonical entity key, without the entity type prefix.
    pub reference: Option<&'a str>,
    /// An exclusive selection of exact keys, in request order.
    pub references: Option<&'a [String]>,
    /// Catalogue name or album-artist search, with literal matching for punctuation.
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
    /// Administrator-entered artist sort names and aliases used by artist browsing.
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
            && self.grouped_editions.is_none()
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
        sql.execute_batch("BEGIN")?;
        if sql.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))? != SCHEMA_VERSION {
            return Ok(None);
        }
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
        let Some(header) = indexed_header(&sql, SCHEMA_VERSION)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            sql,
            header: header.payload,
            track_count: header.track_count,
            revision: header.revision,
            scanned_at: header.scanned_at,
        }))
    }

    /// Count a dense table by seeking its final primary key.
    pub fn count(&self, table: &str) -> Result<usize, StoreError> {
        if table == "track" {
            return Ok(self.track_count);
        }
        Ok(self
            .sql
            .query_row(
                &format!(
                    "SELECT ordinal FROM {} WHERE kind=? ORDER BY ordinal DESC LIMIT 1",
                    normalized::table(table)?
                ),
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
            "SELECT min(year),max(year)
             FROM catalog_release WHERE kind='release' AND year > 0",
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
                let parsed = json::parse_unique_keys(&payload).map_err(StoreError::Parse)?;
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
        self.get_many(tables, kind, [id])
    }

    // Keep one primary-key seek per missing row, preparing the projection only
    // once per page and table. Already loaded rows need no SQL at all.
    fn get_many(
        &self,
        tables: &mut Tables,
        kind: &'static str,
        ids: impl IntoIterator<Item = Id>,
    ) -> Result<(), StoreError> {
        let mut lookup = None;
        for id in ids {
            if tables
                .get(kind)
                .is_some_and(|table| table.contains_key(&id))
            {
                continue;
            }
            let statement = match &mut lookup {
                Some(statement) => statement,
                None => lookup.insert(self.sql.prepare(&format!(
                    "SELECT ordinal,payload FROM {} WHERE kind=? AND ordinal=?",
                    normalized::table(kind)?
                ))?),
            };
            Self::prepared_rows(tables, kind, statement, params![kind, id])?;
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
        self.rows(&mut tables, kind, &format!("SELECT ordinal,payload FROM {} WHERE kind=? AND ordinal>=? ORDER BY ordinal LIMIT ?",normalized::table(kind)?), params![kind,sql_count(offset)?,sql_count(limit)?])?;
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
            "SELECT ordinal,payload FROM catalog_release WHERE kind='release'
             AND folder IN (?,?)",
            params![folder, legacy_parent],
        )?;
        let ids: Vec<_> = tables["release"].keys().copied().collect();
        self.releases(&mut tables, ids)?;
        Ok(tables)
    }

    /// Read a release and its primary artist to locate its cover. Without a catalogued
    /// sidecar, project only the first ordinary track carrying an embedded picture.
    pub fn release_artwork(&self, key: &str) -> Result<Catalog, StoreError> {
        let mut tables = Tables::new();
        let release = self.release_reference(key)?;
        self.releases(&mut tables, release)?;
        self.embedded_covers(&mut tables, release)?;
        self.graph(tables)
    }

    fn embedded_covers(
        &self,
        tables: &mut Tables,
        releases: impl IntoIterator<Item = Id>,
    ) -> Result<(), StoreError> {
        // Use the indexed release order and test eligibility before reading full track/file rows.
        let mut lookup = self.sql.prepare(
            "SELECT t.ordinal, f.ordinal
             FROM release_track_ids p
             CROSS JOIN track t ON t.ordinal=p.value
             CROSS JOIN file f ON f.ordinal=t.file_id
             WHERE p.owner=? AND f.has_embedded_art=1
               AND json_extract(t.metadata_json,'$.image_member') IS NULL
               AND json_extract(t.metadata_json,'$.sacd') IS NULL
             ORDER BY p.position LIMIT 1",
        )?;
        let mut tracks = Vec::new();
        let mut files = Vec::new();
        for release in releases {
            if tables["release"][&release]
                .field_str("cover_path")
                .is_some()
            {
                continue;
            }
            let candidate: Option<(Id, Id)> = lookup
                .query_row([release], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            if let Some((track, file)) = candidate {
                tracks.push(track);
                files.push(file);
            }
        }
        self.get_many(tables, "track", tracks)?;
        self.get_many(tables, "file", files)
    }

    /// Artwork location needs the artist and their principal release folders.
    pub fn artist_artwork(&self, key: &str) -> Result<Catalog, StoreError> {
        let mut tables = Tables::new();
        if let Some(id) = self.artist_id(key)? {
            self.get(&mut tables, "artist", id)?;
            self.rows(
                &mut tables,
                "release",
                "SELECT ordinal,payload FROM catalog_release
                 WHERE kind='release' AND album_artist_id=?",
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
            self.get_many(&mut tables, kind, ids.iter().copied())?;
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
        let query = text::SearchText::new(selection.query);
        let literal = matches!(&query, Some(text::SearchText::Literal(_)));
        // Only fixed SQL expressions are interpolated. All request data is bound.
        let (name, join) = if album {
            (
                "r.key",
                "LEFT JOIN catalog_artist a ON a.kind='artist' AND a.ordinal=r.album_artist_id",
            )
        } else {
            (
                "coalesce(nullif(aede_normalize(r.sort_name),''),aede_normalize(r.name))",
                "",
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
            order_name = "aede_album_title(r.title,r.key)";
        }
        let mut manual_artist_search = "";
        if !album && let Some(sources) = selection.artist_display {
            let mut names = BTreeMap::new();
            for record in &sources.records {
                if let Some((name, aliases)) = crate::sources::display_names(record) {
                    names.entry(record.key.clone()).or_insert_with(|| {
                        let search_key = |value: &str| {
                            if literal {
                                value.to_owned()
                            } else {
                                text::normalize(value)
                            }
                        };
                        let search_name = search_key(name);
                        let aliases = aliases
                            .iter()
                            .map(|alias| search_key(alias))
                            .collect::<Vec<_>>();
                        (text::normalize(name), search_name, aliases)
                    });
                }
            }
            if !names.is_empty() {
                let names = Arc::new(names);
                let sort_names = Arc::clone(&names);
                self.sql.create_scalar_function(
                    "aede_manual_artist_sort",
                    1,
                    rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
                    move |context| {
                        let key = context.get_raw(0).as_str()?;
                        Ok(sort_names.get(key).map(|(name, _, _)| name.clone()))
                    },
                )?;
                self.sql.create_scalar_function(
                    "aede_manual_artist_name_matches",
                    2,
                    rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
                    move |context| {
                        let key = context.get_raw(0).as_str()?;
                        let needle = context.get_raw(1).as_str()?;
                        Ok(names.get(key).is_some_and(|(_, name, aliases)| {
                            name.contains(needle)
                                || aliases.iter().any(|alias| alias.contains(needle))
                        }))
                    },
                )?;
                order_name = "coalesce(aede_manual_artist_sort(r.key),nullif(aede_normalize(r.sort_name),''),aede_normalize(r.name))";
                manual_artist_search = "OR aede_manual_artist_name_matches(r.key,:q)";
            }
        }
        let release_filter = if album {
            format!(
                "AND (:artist IS NULL OR r.ordinal IN (
               SELECT ar.release FROM browse_artist_release ar WHERE ar.artist=:artist))
             AND (:genres IS NULL OR r.ordinal IN (
                SELECT ar.release FROM catalog_genre g
                CROSS JOIN browse_artist_genre edge ON edge.genre=g.ordinal
                CROSS JOIN browse_artist_release ar ON ar.artist=edge.artist
                WHERE g.kind='genre' AND g.name IN (SELECT value FROM json_each(:genres))))
             AND (:year_low IS NULL OR (r.year > 0 AND r.year BETWEEN :year_low AND :year_high)
               OR (:unknown AND (r.year IS NULL OR r.year=0)))
             AND (:added_low IS NULL OR {RELEASE_ADDED_KEY}
                 BETWEEN printf('%020d',:added_low) AND printf('%020d',:added_high))
             AND (NOT :compilation OR r.is_compilation=1)
             AND (NOT :boxset OR (
                 SELECT count(DISTINCT max(coalesce(t.disc_no,1),1))
                 FROM release_track_ids p CROSS JOIN track t ON t.ordinal=p.value
                 WHERE p.owner=r.ordinal
             )>1)"
            )
        } else {
            "AND (NOT :principal OR r.ordinal IN (SELECT id FROM browse_principal_artist))
             AND (:origin_artists IS NULL OR r.ordinal IN (SELECT value FROM json_each(:origin_artists)))
             AND (:genres IS NULL OR r.ordinal IN (
                SELECT edge.artist FROM catalog_genre g
                CROSS JOIN browse_artist_genre edge ON edge.genre=g.ordinal
                WHERE g.kind='genre' AND g.name IN (SELECT value FROM json_each(:genres))))
             AND (:year_low IS NULL OR EXISTS (
                SELECT 1 FROM browse_artist_release ar JOIN catalog_release release
                ON release.kind='release' AND release.ordinal=ar.release
                WHERE ar.artist=r.ordinal AND ((release.year > 0 AND release.year BETWEEN :year_low AND :year_high)
                    OR (:unknown AND (release.year IS NULL OR release.year=0))))
                OR (:unknown AND NOT EXISTS (SELECT 1 FROM browse_artist_release ar WHERE ar.artist=r.ordinal)))".to_owned()
        };
        let composer_join = if selection.composers.is_some() {
            let (search_name, search_alias) = if literal {
                ("credit.name", "alias.value")
            } else {
                ("aede_normalize(credit.name)", "aede_normalize(alias.value)")
            };
            format!(
                "JOIN (
                SELECT edge.release, min(aede_normalize(credit.name)) AS name,
                    max(instr({search_name},:q)>0 OR EXISTS(
                        SELECT 1 FROM artist_aliases alias
                        WHERE alias.owner=credit.ordinal AND instr({search_alias},:q)>0
                    )) AS name_matches
                FROM browse_composer_release edge JOIN catalog_artist credit
                    ON credit.kind='artist' AND credit.ordinal=edge.artist
                WHERE json_array_length(:composers)=0 OR edge.artist IN
                    (SELECT value FROM json_each(:composers))
                GROUP BY edge.release
             ) composer ON composer.release=r.ordinal"
            )
        } else {
            String::new()
        };
        let initial = if album {
            // Collection filters use the title's first character, including
            // articles; alphabet landmarks still describe the chosen sort key.
            "aede_initial(r.title)".to_owned()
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
                SELECT b.release FROM catalog_label l
                CROSS JOIN browse_label_release b ON b.label=l.ordinal
                WHERE l.kind='label' AND l.key=:label)"
        } else {
            ""
        };
        let composer_text = if selection.composers.is_some() {
            "OR composer.name_matches"
        } else {
            ""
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
        // A phrase must fit inside one field, even when the key repeats the name.
        let matches_query = if literal && album {
            "instr(r.title,:q)>0 OR instr(a.name,:q)>0
             OR EXISTS(SELECT 1 FROM artist_aliases alias
                       WHERE alias.owner=a.ordinal AND instr(alias.value,:q)>0)"
                .to_owned()
        } else if literal {
            "instr(r.name,:q)>0 OR instr(r.sort_name,:q)>0
             OR EXISTS(SELECT 1 FROM artist_aliases alias
                       WHERE alias.owner=r.ordinal AND instr(alias.value,:q)>0)"
                .to_owned()
        } else if album {
            "instr(r.key,:q)>0 OR instr(a.key,:q)>0 OR instr(aede_normalize(a.name),:q)>0
             OR instr(CAST(NULLIF(r.year,0) AS TEXT),:q)>0
             OR EXISTS(SELECT 1 FROM artist_aliases alias
                       WHERE alias.owner=a.ordinal AND instr(aede_normalize(alias.value),:q)>0)"
                .to_owned()
        } else {
            format!(
                "instr(aede_normalize(r.name),:q)>0 OR instr(r.key,:q)>0
                 OR instr({name},:q)>0 OR instr(aede_normalize(r.mbid),:q)>0
                 OR EXISTS(SELECT 1 FROM artist_aliases alias
                           WHERE alias.owner=r.ordinal AND instr(aede_normalize(alias.value),:q)>0)"
            )
        };
        let mut from = format!(
            "FROM catalog_{kind} r {join} {composer_join}
             WHERE r.kind='{kind}' {identity} {label_filter} {edition_filter}
             AND (:q='' OR {matches_query} {composer_text} {manual_artist_search})
             AND (:alpha_low IS NULL OR ({initial}) BETWEEN :alpha_low AND :alpha_high)
             {release_filter}"
        );
        if album && let Some(preferred) = selection.grouped_editions {
            let catalog = self.album_edition_catalog()?;
            let preferred = preferred.to_vec();
            self.sql.create_scalar_function(
                "aede_group_albums",
                1,
                rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
                move |context| {
                    let ids: Vec<Id> = serde_json::from_str(context.get_raw(0).as_str()?)
                        .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))?;
                    let grouped = crate::user::preferred_editions::representatives_for(
                        &catalog, &preferred, ids,
                    );
                    serde_json::to_string(&grouped)
                        .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))
                },
            )?;
            // Reuse these predicates in the subquery so each histogram rail also groups
            // its own eligible editions after removing that rail's bounds.
            let grouped = format!(
                " AND r.ordinal IN (
                    SELECT value FROM json_each((
                        SELECT aede_group_albums(json_group_array(r.ordinal)) {from}
                    ))
                )"
            );
            from.push_str(&grouped);
        }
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
        let query = query.as_ref().map_or("", text::SearchText::needle);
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
            // NULLS LAST avoids evaluating the per-release aggregate twice.
            format!("{RELEASE_ADDED_KEY} {direction} NULLS LAST, r.ordinal {direction}")
        } else if album && selection.picker_order {
            format!("aede_album_title(r.title,NULL) {direction}, r.ordinal {direction}")
        } else if selection.chronological {
            format!(
                "NULLIF(r.year,0) IS NULL, \
             NULLIF(r.year,0) {direction}, \
             aede_album_title(r.title,aede_normalize(r.title)) {direction}, r.ordinal"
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
        self.get_many(&mut tables, kind, ids.iter().copied())?;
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
            let year = "r.year";
            format!("SELECT {year},count(*) {from} AND {year} > 0 GROUP BY 1")
        } else {
            let year = "release.year";
            format!(
                "WITH selected AS (SELECT r.ordinal AS id {from})
                 SELECT {year},count(DISTINCT selected.id) FROM selected
                 JOIN browse_artist_release ar ON ar.artist=selected.id
                 JOIN catalog_release release ON release.kind='release' AND release.ordinal=ar.release
                 WHERE {year} > 0 GROUP BY 1"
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
        self.get_many(tables, "release", ids)?;
        let groups = fields(tables, "release", "release_group_id");
        let artists = fields(tables, "release", "album_artist_id");
        self.get_many(tables, "release_group", groups)?;
        self.get_many(tables, "artist", artists)
    }

    fn credit_target(
        &self,
        tables: &mut Tables,
        kind: EntityKind,
        id: Id,
    ) -> Result<(), StoreError> {
        self.credit_targets(tables, kind, [id])
    }

    fn credit_targets(
        &self,
        tables: &mut Tables,
        kind: EntityKind,
        ids: impl IntoIterator<Item = Id>,
    ) -> Result<(), StoreError> {
        let mut lookup = self.sql.prepare("SELECT ordinal,payload FROM catalog_credit WHERE kind='credit' AND entity_kind=? AND entity_id=?")?;
        for id in ids {
            Self::prepared_rows(tables, "credit", &mut lookup, params![kind.as_str(), id])?;
        }
        Ok(())
    }

    fn genres(&self, tables: &mut Tables, releases: &[Id]) -> Result<(), StoreError> {
        let mut lookup = self.sql.prepare("SELECT ordinal,payload FROM catalog_genre_link WHERE kind='genre_link' AND entity_kind='release' AND entity_id=?")?;
        for id in releases {
            Self::prepared_rows(tables, "genre_link", &mut lookup, [id])?;
        }
        let genres = fields(tables, "genre_link", "genre_id");
        self.get_many(tables, "genre", genres)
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
             CROSS JOIN catalog_artist a ON a.kind='artist' AND a.ordinal=p.id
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
                "SELECT ordinal,payload FROM catalog_release
                 WHERE kind='release' AND album_artist_id BETWEEN ? AND ?",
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
            self.rows(&mut tables, "relation", "SELECT ordinal,payload FROM catalog_relation WHERE kind='relation' AND source_kind='artist' AND source_id=? AND target_kind='artist' AND relation_kind='collaborated'", [id])?;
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
        if selection.principal {
            self.embedded_covers(&mut tables, releases.iter().copied())?;
        }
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
        self.credit_targets(&mut tables, EntityKind::Release, ids.iter().copied())?;
        self.get_many(&mut tables, "track", tracks.iter().copied())?;
        self.credit_targets(&mut tables, EntityKind::Track, tracks)?;
        let recordings = fields(&tables, "track", "recording_id");
        self.get_many(&mut tables, "recording", recordings.iter().copied())?;
        self.credit_targets(&mut tables, EntityKind::Recording, recordings)?;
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
        self.credit_targets(&mut tables, EntityKind::Work, works)?;
        let artists = fields(&tables, "credit", "artist_id");
        self.get_many(&mut tables, "artist", artists)?;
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
        let ids = fields(tables, "track", "file_id");
        self.get_many(tables, "file", ids)
    }

    /// Read one indexed window of tracks, with current retained analyses for those files.
    pub fn tracks(
        &self,
        data_dir: &Path,
        offset: usize,
        limit: usize,
        query: &str,
    ) -> Result<Window, StoreError> {
        let (ids, total) = track_window_on(&self.sql, self.track_count, offset, limit, query)?;
        self.project_tracks(data_dir, ids, total)
    }

    fn project_tracks(
        &self,
        data_dir: &Path,
        ids: Vec<Id>,
        total: usize,
    ) -> Result<Window, StoreError> {
        let mut tables = Tables::new();
        self.get_many(&mut tables, "track", ids.iter().copied())?;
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
        tables: Tables,
        file_evidence: bool,
    ) -> Result<Catalog, StoreError> {
        let paths = tables
            .get("file")
            .into_iter()
            .flat_map(|rows| rows.values())
            .filter_map(|row| row.field_str("path"))
            .collect::<BTreeSet<_>>();
        let retained = crate::conclusions::load(&crate::conclusions::conclusions_path(data_dir))?;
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
            "SELECT ordinal,payload FROM catalog_label
             WHERE kind='label' AND key=?",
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
            "SELECT DISTINCT lower(c.mbid) AS id
             FROM browse_label_release b JOIN catalog_release c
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
            self.rows(tables, "release", "SELECT c.ordinal,c.payload FROM browse_label_release b JOIN catalog_release c ON c.kind='release' AND c.ordinal=b.release WHERE b.label=?", [label])?;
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
