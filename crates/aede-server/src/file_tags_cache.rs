//! Catalogue-only previews carry no original-file revision and cannot authorize publication.
use super::*;
fn pair(tags: &Fields, name: &str, total: &str) -> Vec<String> {
    let numbers = tags.get(name).cloned().unwrap_or_default();
    let totals = tags.get(total).cloned().unwrap_or_default();
    if numbers.len() <= 1 && totals.len() == 1 && !numbers.first().is_some_and(|n| n.contains('/'))
    {
        vec![format!(
            "{}/{}",
            numbers.first().map(String::as_str).unwrap_or(""),
            totals[0]
        )]
    } else {
        numbers
    }
}
pub(super) fn snapshot(tags: Option<&Fields>) -> Value {
    let empty = Fields::new();
    let tags = tags.unwrap_or(&empty);
    let mut fields = Fields::from_iter(
        [
            ("title", "title"),
            ("artist", "artist"),
            ("album", "album"),
            ("album_artist", "albumartist"),
            ("composer", "composer"),
            ("year", "date"),
            ("genre", "genre"),
            ("comment", "comment"),
        ]
        .map(|(field, key)| (field.into(), tags.get(key).cloned().unwrap_or_default())),
    );
    fields.insert("track".into(), pair(tags, "tracknumber", "tracktotal"));
    fields.insert("disc".into(), pair(tags, "discnumber", "disctotal"));
    json!({"revision":null,"format":"Catalogue","fields":fields,"available":[]})
}
pub(super) fn read(catalog: &Catalog, reference: &str) -> Result<Value, ApiError> {
    let track = EntityRef::parse_token(reference)
        .and_then(|r| r.resolve(catalog))
        .and_then(|id| catalog.track(id))
        .ok_or_else(|| denied("track unavailable"))?;
    let file = catalog
        .file(track.file_id)
        .ok_or_else(|| denied("file unavailable"))?;
    let cover = track
        .release_id
        .and_then(|id| EntityRef::of(catalog, EntityKind::Release, id))
        .map(|r| r.to_token());
    Ok(
        json!({"reference":reference,"file_name":Path::new(&file.path).file_name().and_then(|n|n.to_str()).unwrap_or(""),"cover_reference":cover,"cached":true,"snapshot":snapshot(Some(&file.tags))}),
    )
}
