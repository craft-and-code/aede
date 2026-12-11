use super::*;
use aede_audio::integrity::TransportDigest;
use std::collections::{HashMap, HashSet};

const MAX_PICTURE_BYTES: usize = 8 * 1024 * 1024;
const MAX_PICTURES: usize = 256;

#[derive(Deserialize)]
#[serde(untagged)]
enum RequestBody {
    Inventory(Inventory),
    Preview(Preview),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    references: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    reference: String,
    id: String,
    role: u8,
}

#[derive(serde::Serialize)]
struct Picture {
    id: String,
    role: u8,
    format: &'static str,
    bytes: usize,
    reference: String,
    count: usize,
}

pub(super) async fn read(
    State(state): State<ApiState>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let identity = access(&state, &request)?;
    let (_, bytes) = jobs::administrative_body(&state, request, 1024 * 1024).await?;
    let input: RequestBody = jobs::decode(&bytes)?;
    let permit = state
        .inspection_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| auth::busy())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let current = || auth::confirm_access(&state, &identity);
        current()?;
        let catalogue = catalog(&state)?;
        let result = match input {
            RequestBody::Inventory(input) => inventory(&catalogue, &input.references, current)?,
            RequestBody::Preview(input) => preview(&catalogue, input)?,
        };
        current()?;
        Ok(Json(result))
    })
    .await
    .map_err(|_| denied("picture reader unavailable"))?
}

fn original(catalogue: &Catalog, reference: &str) -> Result<PathBuf, ApiError> {
    if !reference.starts_with("track:") {
        return Err(denied("select exact audio files"));
    }
    selected(catalogue, reference)
}

fn inventory(
    catalogue: &Catalog,
    references: &[String],
    current: impl Fn() -> Result<(), ApiError>,
) -> Result<Value, ApiError> {
    if references.is_empty() || references.len() > 256 {
        return Err(denied("select 1 to 256 audio files"));
    }
    let mut files = HashSet::new();
    let mut positions = HashMap::new();
    let mut items: Vec<Picture> = Vec::new();
    let mut partial = false;
    for reference in references {
        current()?;
        let path = match original(catalogue, reference) {
            Ok(path) => path,
            Err(_) => {
                partial = true;
                continue;
            }
        };
        if !files.insert(path.clone()) {
            continue;
        }
        let Ok(pictures) = tag_edit::read_pictures(&path) else {
            partial = true;
            continue;
        };
        let mut seen = HashSet::new();
        for (role, data) in pictures {
            let Some(format) = preview_format(&data) else {
                partial = true;
                continue;
            };
            let id = picture_id(&data);
            let key = (role, id.clone());
            if !seen.insert(key.clone()) {
                continue;
            }
            if let Some(&index) = positions.get(&key) {
                let item: &mut Picture = &mut items[index];
                item.count += 1;
            } else if items.len() < MAX_PICTURES {
                positions.insert(key, items.len());
                items.push(Picture {
                    id,
                    role,
                    format,
                    bytes: data.len(),
                    reference: reference.clone(),
                    count: 1,
                });
            } else {
                partial = true;
            }
        }
    }
    Ok(json!({ "items": items, "partial": partial }))
}

fn preview(catalogue: &Catalog, input: Preview) -> Result<Value, ApiError> {
    if input.id.len() != 64 || !input.id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(denied("invalid picture identity"));
    }
    let path = original(catalogue, &input.reference)?;
    let pictures = tag_edit::read_pictures(&path).map_err(denied)?;
    for (role, data) in pictures {
        if role != input.role {
            continue;
        }
        let Some(format) = preview_format(&data) else {
            continue;
        };
        if picture_id(&data) == input.id {
            return Ok(json!({
                "id": input.id, "role": role, "format": format, "encoded": hex_image(&data)
            }));
        }
    }
    Err(error(
        StatusCode::CONFLICT,
        "file_tag_picture_changed",
        "picture changed or unavailable",
    ))
}

fn preview_format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() > MAX_PICTURE_BYTES {
        return None;
    }
    match bytes {
        [0xff, 0xd8, 0xff, ..] => Some("jpeg"),
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some("png"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("webp"),
        [b'B', b'M', ..] => Some("bmp"),
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => Some("tiff"),
        _ => None,
    }
}

fn picture_id(bytes: &[u8]) -> String {
    let mut digest = TransportDigest::new(0, 1).expect("one-byte digest width");
    digest
        .push(0, bytes)
        .expect("byte-aligned image within size limit");
    digest.digest()
}

fn hex_image(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

#[cfg(test)]
#[path = "file_tags_pictures_tests.rs"]
mod tests;
