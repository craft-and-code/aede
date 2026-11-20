use super::*;
use crate::json::Json;

fn string(row: &Json, key: &str) -> Result<String, StoreError> {
    row.field_str(key).ok_or_else(invalid)
}
fn number(row: &Json, key: &str) -> Result<u64, StoreError> {
    row.field_u64(key).ok_or_else(invalid)
}
fn table<'a>(root: &'a Json, key: &str) -> Result<&'a [Json], StoreError> {
    root.get(key)
        .map_or(Ok(&[]), |rows| rows.as_arr().ok_or_else(invalid))
}
pub(crate) fn read_sessions(root: &Json, key: &str) -> Result<Vec<ExternalListen>, StoreError> {
    table(root, key)?
        .iter()
        .map(|row| {
            Ok(ExternalListen {
                broadcasts: table(row, "broadcasts")?
                    .iter()
                    .map(|s| s.as_string().ok_or_else(invalid))
                    .collect::<Result<_, _>>()?,
                artist: row
                    .get("artist")
                    .map(|v| v.as_string().ok_or_else(invalid))
                    .transpose()?,
                album: row
                    .get("album")
                    .map(|v| v.as_string().ok_or_else(invalid))
                    .transpose()?,
                owner: string(row, "owner")?,
                kind: string(row, "kind")?,
                event_id: string(row, "event_id")?,
                key: string(row, "key")?,
                title: string(row, "title")?,
                started_at: number(row, "started_at")?,
                updated_at: number(row, "updated_at")?,
                duration_ms: number(row, "duration_ms")?,
            })
        })
        .collect()
}
pub(crate) use read_sessions as read_history;
pub(crate) fn read(root: &Json) -> Result<(Vec<ExternalListen>, Vec<ExternalTotal>), StoreError> {
    let mut sessions = read_sessions(root, "external_listens")?;
    sessions.extend(read_sessions(root, "video_listens")?);
    let totals = table(root, "external_totals")?
        .iter()
        .map(|row| {
            Ok(ExternalTotal {
                owner: string(row, "owner")?,
                kind: string(row, "kind")?,
                key: string(row, "key")?,
                title: string(row, "title")?,
                duration_ms: number(row, "duration_ms")?,
                listens: number(row, "listens")?,
                first_at: number(row, "first_at")?,
                last_at: number(row, "last_at")?,
            })
        })
        .collect::<Result<_, StoreError>>()?;
    Ok((sessions, totals))
}
pub(crate) fn write(data: &UserData, root: &mut Json) {
    // Keep the original two-kind tables readable by older engines.
    for (key, rows, video) in [
        ("external_listens", &data.external_listens, false),
        ("video_listens", &data.external_listens, true),
        ("radio_history", &data.radio_history, false),
        ("podcast_history", &data.podcast_history, false),
        ("video_history", &data.video_history, true),
    ] {
        let rows: Vec<_> = rows
            .iter()
            .filter(|row| (row.kind == "video") == video)
            .map(|row| {
                let mut out = Json::obj();
                for (key, value) in [
                    ("owner", row.owner.as_str()),
                    ("kind", &row.kind),
                    ("event_id", &row.event_id),
                    ("key", &row.key),
                    ("title", &row.title),
                ] {
                    out.set(key, value.into());
                }
                for (key, value) in [
                    ("started_at", row.started_at),
                    ("updated_at", row.updated_at),
                    ("duration_ms", row.duration_ms),
                ] {
                    out.set(key, value.into());
                }
                for (key, label) in [("artist", &row.artist), ("album", &row.album)] {
                    if let Some(label) = label {
                        out.set(key, label.as_str().into());
                    }
                }
                if !row.broadcasts.is_empty() {
                    out.set(
                        "broadcasts",
                        Json::Arr(row.broadcasts.iter().cloned().map(Json::from).collect()),
                    );
                }
                out
            })
            .collect();
        if !rows.is_empty() {
            root.set(key, Json::Arr(rows));
        }
    }
    if !data.external_totals.is_empty() {
        root.set(
            "external_totals",
            Json::Arr(
                data.external_totals
                    .iter()
                    .map(|row| {
                        let mut out = Json::obj();
                        for (key, value) in [
                            ("owner", row.owner.as_str()),
                            ("kind", &row.kind),
                            ("key", &row.key),
                            ("title", &row.title),
                        ] {
                            out.set(key, value.into());
                        }
                        for (key, value) in [
                            ("duration_ms", row.duration_ms),
                            ("listens", row.listens),
                            ("first_at", row.first_at),
                            ("last_at", row.last_at),
                        ] {
                            out.set(key, value.into());
                        }
                        out
                    })
                    .collect(),
            ),
        );
    }
}
