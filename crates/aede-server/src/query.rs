//! Strict list query validation.

use super::*;

pub(super) use aede_http_query::{MAX_REFERENCE_BYTES, MAX_SEARCH_TEXT_BYTES};

pub(super) fn bounded_text(value: &str, field: &str, maximum: usize) -> Result<(), ApiError> {
    aede_http_query::bounded_text(value, field, maximum).map_err(invalid_query)
}

// Stable references include native paths and release keys, so their limit is
// larger than a name search. Check the prefix without allocating a reference.
pub(super) fn bounded_selector(value: &str, field: &str) -> Result<(), ApiError> {
    let maximum = if value
        .split_once(':')
        .is_some_and(|(kind, _)| EntityKind::parse_kind(kind).is_some())
    {
        MAX_REFERENCE_BYTES
    } else {
        MAX_SEARCH_TEXT_BYTES
    };
    bounded_text(value, field, maximum)
}

pub(super) fn decimal(value: &str, field: &str, pagination: bool) -> Result<usize, ApiError> {
    aede_http_query::decimal(value, field).map_err(|message| {
        if pagination {
            invalid_pagination(message)
        } else {
            invalid_query(message)
        }
    })
}

fn invalid_pagination(message: String) -> ApiError {
    error(StatusCode::BAD_REQUEST, "invalid_pagination", message)
}

pub(super) fn page_bounds(
    offset: Option<&str>,
    limit: Option<&str>,
) -> Result<(usize, usize), ApiError> {
    let window = aede_http_query::Window::parse(offset, limit).map_err(invalid_pagination)?;
    Ok((window.offset, window.limit))
}

pub(super) fn list_query(
    query: Result<Query<ListQuery>, QueryRejection>,
    kind: ListKind,
) -> Result<ListOptions, ApiError> {
    let Query(query) = query.map_err(|rejection| invalid_query(rejection.body_text()))?;
    for (field, value) in [("q", &query.q), ("mbid", &query.mbid)] {
        if let Some(value) = value {
            bounded_text(value, field, MAX_SEARCH_TEXT_BYTES)?;
        }
    }
    for (field, value) in [
        ("artist", &query.artist),
        ("release", &query.release),
        ("work", &query.work),
    ] {
        if let Some(value) = value {
            bounded_text(value, field, MAX_REFERENCE_BYTES)?;
        }
    }
    let (offset, limit) = page_bounds(query.offset.as_deref(), query.limit.as_deref())?;
    if query
        .q
        .as_deref()
        .is_some_and(|value| value.trim().is_empty())
    {
        return Err(invalid_query("q must contain searchable text"));
    }
    let sort = match query.sort.as_deref().unwrap_or("catalog") {
        "catalog" => SortMode::Catalog,
        "name" if kind == ListKind::Artist => SortMode::Name,
        "title" if kind != ListKind::Artist => SortMode::Title,
        "year" if kind == ListKind::Release => SortMode::Year,
        _ => return Err(invalid_query("sort is not supported for this list")),
    };
    let descending = aede_http_query::descending(query.order.as_deref()).map_err(invalid_query)?;
    if query.mbid.is_some() && kind != ListKind::Artist
        || query.year.is_some() && kind != ListKind::Release
        || query.artist.is_some() && kind != ListKind::Release
        || query.release.is_some() && kind != ListKind::Track
        || query.work.is_some() && kind != ListKind::Recording
    {
        return Err(invalid_query("filter is not supported for this list"));
    }
    if query.mbid.as_deref() == Some("") {
        return Err(invalid_query("mbid cannot be empty"));
    }
    let year = query
        .year
        .as_deref()
        .map(|value| decimal(value, "year", false))
        .transpose()?
        .map(|value| u32::try_from(value).map_err(|_| invalid_query("year is too large")))
        .transpose()?;
    Ok(ListOptions {
        offset,
        limit,
        q: query.q,
        sort,
        descending,
        mbid: query.mbid,
        year,
        artist: query.artist,
        release: query.release,
        work: query.work,
    })
}
