//! Ordered per-family tables. Only names declared here enter SQL. Typed
//! columns are removed from the remaining metadata, never duplicated.
use super::*;
use rusqlite::types::Value;

#[derive(Clone, Copy)]
enum Field {
    Text,
    Number,
    Flag,
    // Preserve all 64 bits, including values above i64::MAX. Fixed width
    // also makes lexical ordering agree with unsigned chronological order.
    Unsigned,
}

use Field::*;

struct Table {
    name: &'static str,
    fields: &'static [(&'static str, Field)],
}

const fn table(name: &'static str, fields: &'static [(&'static str, Field)]) -> Table {
    Table { name, fields }
}

const TABLES: &[Table] = &[
    table(
        "annotations",
        &[
            ("target", Text),
            ("loved", Flag),
            ("rating", Number),
            ("note", Text),
            ("created_at", Unsigned),
            ("updated_at", Unsigned),
        ],
    ),
    table(
        "plays",
        &[
            ("track", Text),
            ("at", Unsigned),
            ("ms_played", Unsigned),
            ("position_ms", Unsigned),
            ("completed", Flag),
        ],
    ),
    table(
        "counts",
        &[
            ("track", Text),
            ("count", Number),
            ("completed_count", Number),
            ("native_ms", Unsigned),
            ("native_count", Number),
            ("last_played", Unsigned),
        ],
    ),
    table("scrobbles", &[("track", Text), ("at_ms", Unsigned)]),
    table("track_identities", &[]),
    table(
        "relation_annotations",
        &[("source", Text), ("target", Text)],
    ),
    table("collections", &[("id", Text)]),
    table("playlists", &[("id", Text)]),
    table("playback_states", &[("profile", Text)]),
    table("client_queues", &[]),
    table("client_preferences", &[("key", Text)]),
    table("physical_items", &[]),
    table("set_aside", &[("release_group", Text)]),
    table("same_artist", &[("spelling", Text)]),
    table("relinks", &[("id", Unsigned)]),
    table("external_listens", &[("event_id", Text)]),
    table("video_listens", &[("event_id", Text)]),
    table("radio_history", &[("event_id", Text)]),
    table("podcast_history", &[("event_id", Text)]),
    table("video_history", &[("event_id", Text)]),
    table("external_totals", &[("key", Text)]),
    table("native_buckets", &[("start_at", Unsigned)]),
    table("native_coverage", &[]),
    table("listen_later_entries", &[("reference", Text)]),
    table("listen_later_completed", &[("reference", Text)]),
];

impl Field {
    fn encode(self, value: Option<Json>) -> Result<Value, StoreError> {
        let Some(value) = value else {
            return Ok(Value::Null);
        };
        match (self, value) {
            (Text, Json::Str(s)) => Ok(Value::Text(s)),
            (Flag, Json::Bool(b)) => Ok(Value::Integer(i64::from(b))),
            (Number, v) => v
                .as_u64()
                .and_then(|n| i64::try_from(n).ok())
                .map(Value::Integer)
                .ok_or(INVALID),
            (Unsigned, v) => v
                .as_u64()
                .map(|n| Value::Text(format!("{n:020}")))
                .ok_or(INVALID),
            _ => Err(INVALID),
        }
    }

    fn decode(self, value: Value) -> Result<Option<Json>, StoreError> {
        Ok(Some(match (self, value) {
            (_, Value::Null) => return Ok(None),
            (Text, Value::Text(s)) => Json::Str(s),
            (Flag, Value::Integer(n @ 0..=1)) => Json::Bool(n == 1),
            (Number, Value::Integer(n)) => Json::from(u64::try_from(n).map_err(|_| INVALID)?),
            (Unsigned, Value::Text(s))
                if s.len() == 20 && s.bytes().all(|c| c.is_ascii_digit()) =>
            {
                Json::from(s.parse::<u64>().map_err(|_| INVALID)?)
            }
            _ => return Err(INVALID),
        }))
    }
}

impl Table {
    fn principal(&self) -> &'static str {
        if self.name == "track_identities" {
            "path"
        } else {
            "owner"
        }
    }

    fn create(&self, sql: &Connection) -> Result<(), StoreError> {
        let name = self.name;
        let key = self.principal();
        let mut columns = format!("seq INTEGER PRIMARY KEY CHECK(seq>=0), {key} TEXT NOT NULL");
        for (field, kind) in self.fields {
            let storage = match kind {
                Text | Unsigned => "TEXT",
                Number | Flag => "INTEGER",
            };
            columns.push_str(&format!(",{field} {storage}"));
        }
        let index = self
            .fields
            .first()
            .map_or(String::new(), |(field, _)| format!(",{field}"));
        sql.execute_batch(&format!("CREATE TABLE {name} ({columns},
            metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object')) STRICT;
            CREATE INDEX {name}_lookup ON {name}({key}{index},seq);"))?;
        Ok(())
    }

    fn columns(&self) -> String {
        std::iter::once(self.principal())
            .chain(self.fields.iter().map(|(field, _)| *field))
            .chain(["metadata_json"])
            .collect::<Vec<_>>()
            .join(",")
    }

    fn write(&self, sql: &Connection, rows: Vec<Json>) -> Result<(), StoreError> {
        let name = self.name;
        sql.execute(
            &format!("DELETE FROM {name} WHERE seq>=?"),
            [rows.len() as i64],
        )?;
        if rows.is_empty() {
            return Ok(());
        }
        let columns = self.columns();
        let values = std::iter::repeat_n("?", self.fields.len() + 3)
            .collect::<Vec<_>>()
            .join(",");
        let new = columns
            .split(',')
            .map(|c| format!("excluded.{c}"))
            .collect::<Vec<_>>()
            .join(",");
        let mut upsert = sql.prepare(&format!(
            "INSERT INTO {name}(seq,{columns}) VALUES({values})
            ON CONFLICT(seq) DO UPDATE SET ({columns})=({new}) WHERE ({columns}) IS NOT ({new})"
        ))?;
        for (seq, row) in rows.into_iter().enumerate() {
            let Json::Obj(mut fields) = row else {
                return Err(INVALID);
            };
            let mut values = vec![
                Value::Integer(seq as i64),
                Text.encode(fields.remove(self.principal()))?,
            ];
            for (field, kind) in self.fields {
                values.push(kind.encode(fields.remove(*field))?);
            }
            values.push(Value::Text(Json::Obj(fields).to_string_compact()));
            upsert.execute(rusqlite::params_from_iter(values))?;
        }
        Ok(())
    }

    fn read(
        &self,
        sql: &Connection,
        owner: Option<&str>,
        target: Option<&str>,
        budget: &mut usize,
    ) -> Result<Vec<Json>, StoreError> {
        let filter = if owner.is_some() && self.name == "track_identities" {
            // Path evidence is shared by the library. Only paths referenced by
            // this owner can relocate one of their annotations.
            " WHERE path IN (SELECT substr(target,7) FROM annotations
              WHERE owner=? AND substr(target,1,6)='track:') ORDER BY seq"
        } else if target.is_some() {
            " WHERE owner=? AND target=? ORDER BY seq LIMIT 1"
        } else if owner.is_some() {
            " WHERE owner=? ORDER BY seq"
        } else {
            " ORDER BY seq"
        };
        let mut stmt = sql.prepare(&format!(
            "SELECT seq,{} FROM {}{filter}",
            self.columns(),
            self.name
        ))?;
        let mut rows = stmt.query(rusqlite::params_from_iter(owner.into_iter().chain(target)))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            if owner.is_none() && row.get::<_, i64>(0)? != out.len() as i64 {
                return Err(INVALID);
            }
            let raw: String = row.get(self.fields.len() + 2)?;
            let Json::Obj(mut fields) = crate::json::parse(&raw).map_err(StoreError::Parse)? else {
                return Err(INVALID);
            };
            if fields
                .insert(self.principal().into(), Json::Str(row.get(1)?))
                .is_some()
            {
                return Err(INVALID);
            }
            for (index, (field, kind)) in self.fields.iter().enumerate() {
                if fields.contains_key(*field) {
                    return Err(INVALID);
                }
                if let Some(value) = kind.decode(row.get(index + 2)?)? {
                    fields.insert((*field).into(), value);
                }
            }
            let item = Json::Obj(fields);
            *budget = budget
                .checked_sub(item.to_string_compact().len())
                .ok_or(INVALID)?;
            out.push(item);
        }
        Ok(out)
    }
}

pub(super) fn write(sql: &Connection, document: Json, create: bool) -> Result<(), StoreError> {
    let Json::Obj(mut families) = document else {
        return Err(INVALID);
    };
    families.remove("format_version");
    if let Some(later) = families.remove("listen_later") {
        let Json::Obj(groups) = later else {
            return Err(INVALID);
        };
        for (name, rows) in groups {
            families.insert(format!("listen_later_{name}"), rows);
        }
    }
    for table in TABLES {
        if create {
            table.create(sql)?;
        }
        let rows = match families.remove(table.name) {
            None => Vec::new(),
            Some(Json::Arr(rows)) => rows,
            _ => return Err(INVALID),
        };
        table.write(sql, rows)?;
    }
    if !families.is_empty() {
        return Err(StoreError::Invalid("unmapped personal data family"));
    }
    Ok(())
}

pub(super) fn read(
    sql: &Connection,
    annotations_for: Option<&str>,
    target: Option<&str>,
) -> Result<UserData, StoreError> {
    let mut budget = USER_MAX_BYTES;
    let mut root = Json::obj();
    root.set("format_version", super::super::USER_FORMAT_VERSION.into());
    let mut later = Json::obj();
    for table in TABLES {
        // A pending path can require full reconciliation, even when the new
        // target is not annotated yet. Identity evidence is shared internally.
        let filter = match table.name {
            "annotations" | "track_identities" => annotations_for,
            _ if annotations_for.is_some() => continue,
            _ => None,
        };
        // An existing exact reference always wins over a retained alias.
        // On a miss, also inspect this owner's other references for relocation.
        if table.name == "annotations" && annotations_for.is_some() && target.is_some() {
            let exact = table.read(sql, filter, target, &mut budget)?;
            if !exact.is_empty() {
                root.set("annotations", Json::Arr(exact));
                return super::super::from_json(&root);
            }
        }
        let rows = table.read(sql, filter, None, &mut budget)?;
        if let Some(group) = table.name.strip_prefix("listen_later_") {
            later.set(group, Json::Arr(rows));
        } else if !rows.is_empty() {
            root.set(table.name, Json::Arr(rows));
        }
    }
    if annotations_for.is_none() {
        root.set("listen_later", later);
    }
    super::super::from_json(&root)
}
