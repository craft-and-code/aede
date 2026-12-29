//! Canonical catalogue, graph and raw table export presentation shared by CLI and HTTP.
//! The table schema and JSON typing are kept together so the export formats cannot drift.
use crate::{
    graph::GraphEdge,
    json::Json,
    model::{Catalog, EntityKind, Id, Track},
    user::{self, RelationAnnotation},
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
const NUMERIC_COLUMNS: &[&str] = &[
    "tracks",
    "albums",
    "artists",
    "discs",
    "year",
    "duration_ms",
    "size_bytes",
    "track_no",
    "disc_no",
    "bitrate_kbps",
    "sample_rate_hz",
    "bit_depth",
    "channels",
];

/// Columns holding a yes/no, which JSON has a type for.
const BOOLEAN_COLUMNS: &[&str] = &["lossless", "compilation"];

/// The same rows as the CSV, as an array of objects.
///
/// An empty cell becomes `null` rather than `""`: "this album has no year" and
/// "this album has an empty year" are different claims, and only the first is
/// true. The CSV cannot make that distinction; JSON can, so it does.
pub fn rows_json(header: &[&str], rows: &[Vec<String>]) -> String {
    let list: Vec<Value> = rows
        .iter()
        .map(|row| {
            let mut o = serde_json::Map::new();
            for (name, cell) in header.iter().zip(row) {
                o.insert((*name).to_string(), cell_json(name, cell));
            }
            Value::Object(o)
        })
        .collect();
    format!("{:#}", Value::Array(list))
}

fn cell_json(name: &str, cell: &str) -> Value {
    if cell.is_empty() {
        return Value::Null;
    }
    if BOOLEAN_COLUMNS.contains(&name) {
        match cell {
            "true" => return Value::Bool(true),
            "false" => return Value::Bool(false),
            _ => {}
        }
    }
    if NUMERIC_COLUMNS.contains(&name) {
        // Even exact source measures can add up beyond f64's integer precision.
        if let Ok(number) = cell.parse::<u64>() {
            return number.into();
        }
        if let Ok(number) = cell.parse::<i64>() {
            return number.into();
        }
        if let Ok(number) = cell.parse::<f64>() {
            return number.into();
        }
    }
    Value::String(cell.to_string())
}

/// A named album artist or the display label for a known compilation.
pub fn album_artist_label<'a>(
    catalog: &'a Catalog,
    release: &crate::model::Release,
) -> Option<&'a str> {
    release
        .album_artist_id
        .and_then(|id| catalog.artist(id))
        .map(|artist| artist.name.as_str())
        .or(release.is_compilation.then_some("Various Artists"))
}

/// One row per album: what a library looks like from above.
///
/// Built once, so that the CSV and the JSON can never drift apart.
/// Shared raw per-edition rows for JSON and CSV exports.
pub fn album_rows(catalog: &Catalog, releases: &[Id]) -> (Vec<&'static str>, Vec<Vec<String>>) {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let genres = relationship_names(
        releases,
        catalog
            .genre_links
            .iter()
            .filter(|link| link.entity_kind == EntityKind::Release)
            .map(|link| (link.entity_id, link.genre_id)),
        |id| catalog.genre(id).map(|genre| genre.name.as_str()),
    );
    let header = vec![
        "album_artist",
        "album",
        "year",
        "date",
        "tracks",
        "discs",
        "duration_ms",
        "size_bytes",
        "formats",
        "sample_rates_hz",
        "bit_depths",
        "lossless",
        "compilation",
        "label",
        "catalog_number",
        "barcode",
        "media",
        "genres",
        "integrity",
        "musicbrainz_albumid",
        "folder",
    ];
    for release in releases.iter().filter_map(|&id| catalog.release(id)) {
        let tracks: Vec<&Track> = release
            .track_ids
            .iter()
            .filter_map(|&id| catalog.track(id))
            .collect();
        let mut seen_files = BTreeSet::new();
        let files: Vec<&crate::model::AudioFile> = tracks
            .iter()
            .filter(|track| seen_files.insert(track.file_id))
            .filter_map(|t| catalog.file(t.file_id))
            .collect();
        // Technical facts describe the selected programmes; bytes and integrity
        // still belong to the distinct physical files that contain them.
        let properties: Vec<_> = tracks
            .iter()
            .filter_map(|track| catalog.track_properties(track))
            .collect();

        let discs = catalog.release_disc_count(release.id);
        let duration = tracks
            .iter()
            .filter_map(|t| t.duration_ms)
            .reduce(u64::saturating_add)
            .or(tracks.is_empty().then_some(0));
        let size = files.iter().map(|f| f.size).fold(0, u64::saturating_add);
        let formats: BTreeSet<&str> = properties
            .iter()
            .map(|p| p.codec.as_str())
            .filter(|codec| !codec.trim().is_empty())
            .collect();
        let rates: BTreeSet<_> = properties
            .iter()
            .filter_map(|p| p.sample_rate)
            .filter(|&rate| rate > 0)
            .collect();
        let depths: BTreeSet<_> = properties
            .iter()
            .filter_map(|p| p.bit_depth)
            .filter(|&depth| depth > 0)
            .collect();
        let lossless = if properties
            .iter()
            .any(|p| p.known_losslessness() == Some(false))
        {
            Some(false)
        } else {
            (!tracks.is_empty()
                && properties.len() == tracks.len()
                && properties
                    .iter()
                    .all(|p| p.known_losslessness() == Some(true)))
            .then_some(true)
        };
        let mut seen_labels = BTreeSet::new();
        let labels: Vec<&str> = release
            .label_ids
            .iter()
            .copied()
            .filter(|&id| seen_labels.insert(id))
            .filter_map(|id| catalog.label(id))
            .map(|label| label.name.as_str())
            .collect();

        let row = [
            album_artist_label(catalog, release)
                .unwrap_or_default()
                .into(),
            release.title.clone(),
            number(release.known_year()),
            release.date.clone().unwrap_or_default(),
            tracks.len().to_string(),
            discs.to_string(),
            number(duration),
            size.to_string(),
            join(formats.iter().map(|c| c.to_string())),
            join(rates.iter().map(|r| r.to_string())),
            join(depths.iter().map(|d| d.to_string())),
            number(lossless),
            bool_cell(release.is_compilation),
            labels.join(" / "),
            release.catalog_number.clone().unwrap_or_default(),
            release.barcode.clone().unwrap_or_default(),
            release.media.clone().unwrap_or_default(),
            genres
                .get(&release.id)
                .map(|names| names.join(" / "))
                .unwrap_or_default(),
            integrity_of(&files).into(),
            release.mbid.clone().unwrap_or_default(),
            release.folder.clone(),
        ];
        rows.push(row.to_vec());
    }
    (header, rows)
}

/// One row per track, for when the album view is too coarse.
/// The track table, once, for the same reason.
pub fn track_rows(catalog: &Catalog, tracks: &[Id]) -> (Vec<&'static str>, Vec<Vec<String>>) {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let performers = relationship_names(
        tracks,
        catalog
            .credits
            .iter()
            .filter(|credit| credit.entity_kind == EntityKind::Track && credit.role == "main")
            .map(|credit| (credit.entity_id, credit.artist_id)),
        |id| catalog.artist(id).map(|artist| artist.name.as_str()),
    );
    let header = vec![
        "artist",
        "album_artist",
        "album",
        "year",
        "disc_no",
        "track_no",
        "title",
        "duration_ms",
        "size_bytes",
        "codec",
        "container",
        "sample_rate_hz",
        "bit_depth",
        "channels",
        "bitrate_kbps",
        "lossless",
        "integrity",
        "isrc",
        "musicbrainz_recordingid",
        "path",
    ];
    for track in tracks.iter().filter_map(|&id| catalog.track(id)) {
        let release = track.release_id.and_then(|id| catalog.release(id));
        let file = catalog.file(track.file_id);
        let properties = catalog.track_properties(track);
        let year = catalog
            .track_date(track)
            .and_then(|(_, year)| year)
            .or_else(|| release.and_then(crate::model::Release::known_year));

        let row = [
            performers
                .get(&track.id)
                .map(|names| names.join(" / "))
                .unwrap_or_default(),
            release
                .and_then(|r| album_artist_label(catalog, r))
                .unwrap_or_default()
                .into(),
            release.map(|r| r.title.clone()).unwrap_or_default(),
            number(year),
            track.disc_no.map(|d| d.to_string()).unwrap_or_default(),
            track.track_no.map(|n| n.to_string()).unwrap_or_default(),
            track.title.clone(),
            track.duration_ms.map(|d| d.to_string()).unwrap_or_default(),
            file.map(|f| f.size.to_string()).unwrap_or_default(),
            properties.map(|p| p.codec.clone()).unwrap_or_default(),
            properties.map(|p| p.container.clone()).unwrap_or_default(),
            number(
                properties
                    .and_then(|p| p.sample_rate)
                    .filter(|&rate| rate > 0),
            ),
            number(
                properties
                    .and_then(|p| p.bit_depth)
                    .filter(|&depth| depth > 0),
            ),
            number(
                properties
                    .and_then(|p| p.channels)
                    .filter(|&channels| channels > 0),
            ),
            number(
                properties
                    .and_then(|p| p.bitrate_kbps)
                    .filter(|&rate| rate > 0),
            ),
            number(properties.and_then(|p| p.known_losslessness())),
            integrity_of(file.as_slice()).into(),
            track.isrc.clone().unwrap_or_default(),
            track.mbid.clone().unwrap_or_default(),
            file.map(|f| f.path.clone()).unwrap_or_default(),
        ];
        rows.push(row.to_vec());
    }
    (header, rows)
}

/// Visit each relationship once and keep the first occurrence of each identity.
fn relationship_names<'a>(
    selected: &[Id],
    links: impl Iterator<Item = (Id, Id)>,
    name: impl Fn(Id) -> Option<&'a str>,
) -> BTreeMap<Id, Vec<&'a str>> {
    let mut names: BTreeMap<Id, Vec<&str>> = BTreeMap::new();
    if selected.is_empty() {
        return names;
    }
    let selected: BTreeSet<_> = selected.iter().copied().collect();
    let mut seen = BTreeSet::new();
    for (entity_id, linked_id) in links {
        if selected.contains(&entity_id)
            && seen.insert((entity_id, linked_id))
            && let Some(name) = name(linked_id)
        {
            names.entry(entity_id).or_default().push(name);
        }
    }
    names
}

/// Integrity of a set of files, in one word.
///
/// The worst verdict wins: an album holding one damaged track is a damaged
/// album, and one unverified track is enough for the album not to be vouched
/// for. Anything else would let a problem hide behind an average.
pub fn integrity_of(files: &[&crate::model::AudioFile]) -> &'static str {
    use crate::audit::integrity::Verdict;
    if files.is_empty() {
        return "";
    }
    let mut all_nothing = true;
    let mut any_unverified = false;
    for file in files {
        match file.integrity.as_ref().map(|r| &r.verdict) {
            Some(Verdict::Damaged { .. }) => return "damaged",
            Some(Verdict::Intact) => all_nothing = false,
            Some(Verdict::NothingToCheck) => any_unverified = true,
            None => {
                any_unverified = true;
                all_nothing = false;
            }
        }
    }
    match (any_unverified, all_nothing) {
        (_, true) => "nothing_to_check",
        (true, false) => "not_verified",
        (false, false) => "intact",
    }
}

fn number<T: ToString>(value: Option<T>) -> String {
    value.map(|v| v.to_string()).unwrap_or_default()
}

/// `true`/`false` rather than 1/0: a spreadsheet filters on words, and 1/0
/// invites arithmetic on something that is not a quantity.
fn bool_cell(value: bool) -> String {
    if value { "true" } else { "false" }.to_string()
}

fn join(values: impl Iterator<Item = String>) -> String {
    values.collect::<Vec<_>>().join(" / ")
}

/// Append one RFC 4180 row using the selected separator.
pub fn push_row(out: &mut String, cells: &[String], separator: char) {
    let line: Vec<String> = cells.iter().map(|c| escape(c, separator)).collect();
    out.push_str(&line.join(&separator.to_string()));
    // CRLF, as RFC 4180 asks: it is what Excel expects, and every other reader
    // copes with it.
    out.push_str("\r\n");
}

/// Quotes a field when it has to be, doubling the quotes inside it.
///
/// Album titles carry commas and quotation marks, and a few carry line breaks
/// left by a tagger. Getting this wrong shifts every following column.
pub fn escape(value: &str, separator: char) -> String {
    let needs_quotes = value.contains(separator)
        || value.contains('"')
        || value.contains('\n')
        || value.contains('\r');
    if !needs_quotes {
        return value.to_string();
    }
    format!("\"{}\"", value.replace('"', "\"\""))
}

/// Render the full attributed edge, including an optional owner-scoped annotation.
pub fn edge_json(edge: &GraphEdge, annotation: Option<&RelationAnnotation>) -> Json {
    let mut row = Json::obj();
    row.set("id", edge.reference.id().into());
    row.set("source", edge.reference.source.to_token().into());
    row.set("source_name", edge.source_name.clone().into());
    row.set("relation", edge.reference.kind.clone().into());
    row.set("target", edge.reference.target.to_token().into());
    row.set("target_name", edge.target_name.clone().into());
    row.set("provenance", edge.reference.provenance.clone().into());
    row.set(
        "source_id",
        edge.reference
            .provider_source_id()
            .map(Json::from)
            .unwrap_or(Json::Null),
    );
    row.set("weight", edge.weight.into());
    row.set("trusted", Json::Bool(edge.trusted));
    row.set("excluded", Json::Bool(edge.excluded));
    row.set(
        "confidence",
        edge.confidence
            .map(|confidence| match confidence {
                crate::sources::Confidence::Identified => "identified".into(),
                crate::sources::Confidence::Matched(score) => format!("matched:{score}"),
            })
            .map(Json::Str)
            .unwrap_or(Json::Null),
    );
    row.set(
        "review",
        edge.review
            .map(|review| match review {
                crate::sources::ReviewDecision::Accepted => "accepted",
                crate::sources::ReviewDecision::Rejected => "rejected",
            })
            .map(|value| value.into())
            .unwrap_or(Json::Null),
    );
    row.set(
        "fetched_at",
        edge.fetched_at.map(Json::from).unwrap_or(Json::Null),
    );
    row.set(
        "relationship_type_id",
        edge.relationship_type_id
            .clone()
            .map(Json::Str)
            .unwrap_or(Json::Null),
    );
    row.set(
        "direction",
        edge.direction.clone().map(Json::Str).unwrap_or(Json::Null),
    );
    row.set(
        "credited_as",
        edge.credited_as
            .clone()
            .map(Json::Str)
            .unwrap_or(Json::Null),
    );
    row.set(
        "attributes",
        Json::Arr(edge.attributes.iter().map(attribute_json).collect()),
    );
    row.set(
        "began",
        edge.began.clone().map(Json::Str).unwrap_or(Json::Null),
    );
    row.set(
        "ended",
        edge.ended.clone().map(Json::Str).unwrap_or(Json::Null),
    );
    row.set("over", edge.over.map(Json::Bool).unwrap_or(Json::Null));
    row.set("order", edge.order.map(Json::from).unwrap_or(Json::Null));
    if let Some(annotation) = annotation {
        let mut personal = Json::obj();
        personal.set(
            "note",
            annotation.note.clone().map(Json::Str).unwrap_or(Json::Null),
        );
        personal.set(
            "tags",
            Json::Arr(annotation.tags.iter().cloned().map(Json::Str).collect()),
        );
        personal.set("updated_at", annotation.updated_at.into());
        row.set("annotation", personal);
    } else {
        row.set("annotation", Json::Null);
    }
    row
}

fn attribute_json(attribute: &crate::model::CreditAttribute) -> Json {
    let mut row = Json::obj();
    row.set(
        "id",
        attribute.id.clone().map(Json::Str).unwrap_or(Json::Null),
    );
    row.set("name", attribute.name.clone().into());
    row.set(
        "value",
        attribute.value.clone().map(Json::Str).unwrap_or(Json::Null),
    );
    row.set(
        "credited_as",
        attribute
            .credited_as
            .clone()
            .map(Json::Str)
            .unwrap_or(Json::Null),
    );
    row
}

/// A portable attributed graph. The caller supplies only the private user scope it is authorized to export.
pub fn graph_document(
    catalog: &Catalog,
    sources: &crate::sources::Sources,
    personal: &user::UserData,
    conclusions: &crate::conclusions::Conclusions,
    owner: &str,
) -> Json {
    let mut root = Json::obj();
    root.set("format", "aede-graph".into());
    root.set("format_version", 1u32.into());
    root.set("exported_at", crate::clock::now_seconds().into());
    root.set("catalog", crate::store::to_json(catalog));
    root.set("conclusions", crate::conclusions::to_json(conclusions));
    root.set("sources", crate::sources::to_json(sources));
    root.set("user", user::to_json(personal));
    root.set(
        "relations",
        Json::Arr(
            crate::graph::edges(catalog, sources)
                .iter()
                .map(|edge| {
                    edge_json(
                        edge,
                        personal.find_relation_in(catalog, owner, &edge.reference),
                    )
                })
                .collect(),
        ),
    );
    root
}

/// Read each independent graph layer once. `owner` limits personal data for
/// account-scoped exports. Local CLI exports use `None` for the whole layer.
pub fn graph_document_from_store(
    data: &Path,
    catalog: &Catalog,
    owner: Option<&str>,
) -> Result<Json, crate::store::StoreError> {
    use crate::{conclusions, sources, store::load_snapshot_part};

    let sources =
        load_snapshot_part(&sources::sources_path(data), sources::load)?.unwrap_or_default();
    let personal = load_snapshot_part(&user::user_path(data), user::load)?.unwrap_or_default();
    let personal = match owner {
        Some(owner) => personal_for_owner(&personal, owner),
        None => personal,
    };
    let conclusions = load_snapshot_part(&conclusions::conclusions_path(data), conclusions::load)?
        .unwrap_or_else(|| conclusions::Conclusions::from_catalog(catalog));
    Ok(graph_document(
        catalog,
        &sources,
        &personal,
        &conclusions,
        owner.unwrap_or(user::LOCAL_USER),
    ))
}

/// Restrict a graph's personal tables to its authenticated owner, retaining installation-wide filing rules and file identities.
pub fn personal_for_owner(data: &user::UserData, owner: &str) -> user::UserData {
    let mut scoped = crate::account_backup::for_owner(data, owner);
    scoped.same_artist = data
        .same_artist
        .iter()
        .filter(|r| r.owner == user::LOCAL_USER)
        .cloned()
        .collect();
    scoped.disc_names = data.disc_names.clone();
    scoped.track_identities = data.track_identities.clone();
    scoped
}
/// Render a complete raw table; values are literal data, not executable spreadsheet formulas.
pub fn csv(header: &[&str], rows: &[Vec<String>], separator: char) -> String {
    let mut out = String::new();
    push_row(
        &mut out,
        &header.iter().map(|s| (*s).into()).collect::<Vec<_>>(),
        separator,
    );
    for row in rows {
        push_row(&mut out, row, separator);
    }
    out
}

#[cfg(test)]
#[path = "catalog_export_tests.rs"]
mod tests;
