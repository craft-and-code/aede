//! Explicit fixed-provider requests; neither browsing nor saving inventory starts enrichment.
use super::*;
#[cfg(feature = "fetch")]
pub(crate) struct Providers {
    mb: aede_core::http::Client,
    discogs: aede_core::http::Client,
}
#[cfg(feature = "fetch")]
impl Default for Providers {
    fn default() -> Self {
        let identity = aede_core::http::Client::identify(
            "Aede",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_REPOSITORY"),
        );
        Self {
            mb: aede_core::http::Client::new(&identity, std::time::Duration::from_secs(1)),
            discogs: aede_core::http::Client::new(identity, aede_core::discogs::REQUEST_INTERVAL),
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Identify {
    barcode: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Price {
    id: String,
    currency: String,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route(
            "/api/me/v1/physical-identify",
            axum::routing::post(identify),
        )
        .route("/api/me/v1/physical-price", axum::routing::post(price))
        .route("/api/me/v1/physical-cover", axum::routing::post(cover))
}
#[cfg(not(feature = "fetch"))]
fn unsupported() -> ApiError {
    error(
        StatusCode::NOT_IMPLEMENTED,
        "physical_provider_unavailable",
        "online physical identification is not available in this build",
    )
}
async fn identify(
    State(state): State<ApiState>,
    input: Result<Query<BTreeMap<String, String>>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !parsed_query(input)?.is_empty() {
        return Err(invalid_query("identification accepts no query"));
    }
    let owner = admit_owner(&state, &request)?;
    let query: Identify = json_body(request).await?;
    if !physical::barcode(&query.barcode) {
        return Err(invalid_query("invalid EAN/UPC/GTIN check digit"));
    }
    #[cfg(not(feature = "fetch"))]
    {
        let _ = (state, owner, query);
        Err(unsupported())
    }
    #[cfg(feature = "fetch")]
    spawn_personal(state.inspection_slots.clone(), move || {
        owner.recheck(&state)?;
        let mut provider = state
            .physical_providers
            .try_lock()
            .map_err(|_| personal_busy())?;
        let response =
            identify_response(&mut provider.mb, &query.barcode).map_err(identification_failure)?;
        let value: serde_json::Value =
            serde_json::from_str(&response.to_string_compact()).map_err(|_| provider_failure())?;
        let candidates = identify_candidates(&value, &query.barcode)?;
        owner.admit(
            &state,
            Json(serde_json::json!({"barcode":query.barcode,"candidates":candidates})),
        )
    })?
    .await
    .map_err(|_| unavailable())?
}

#[cfg(feature = "fetch")]
fn identify_response(
    client: &mut aede_core::http::Client,
    barcode: &str,
) -> Result<aede_core::json::Json, aede_core::http::Error> {
    let url =
        format!("https://musicbrainz.org/ws/2/release/?query=barcode:{barcode}&fmt=json&limit=25");
    request_identification(
        || client.get_json(&url),
        || std::thread::sleep(std::time::Duration::from_secs(2)),
    )
}

/// One short retry for a transient 503, never for 429, refusal or transport failure.
#[cfg(feature = "fetch")]
fn request_identification(
    mut request: impl FnMut() -> Result<aede_core::json::Json, aede_core::http::Error>,
    wait: impl FnOnce(),
) -> Result<aede_core::json::Json, aede_core::http::Error> {
    match request() {
        Err(aede_core::http::Error::RateLimited) => {
            wait();
            request()
        }
        result => result,
    }
}

#[cfg(feature = "fetch")]
fn identification_failure(failure: aede_core::http::Error) -> ApiError {
    use aede_core::http::Error;
    let (status, code, message) = match failure {
        Error::RateLimited => (
            StatusCode::SERVICE_UNAVAILABLE,
            "physical_provider_busy",
            "MusicBrainz remains busy (HTTP 503) after one retry; try again later or continue manually",
        ),
        Error::Status(429) => (
            StatusCode::TOO_MANY_REQUESTS,
            "physical_provider_limited",
            "MusicBrainz limited this lookup (HTTP 429); wait before retrying",
        ),
        Error::Network(_) => (
            StatusCode::BAD_GATEWAY,
            "physical_provider_network",
            "MusicBrainz could not be reached; check connectivity or continue manually",
        ),
        Error::NotJson(_) | Error::BodyTooLarge(_) => (
            StatusCode::BAD_GATEWAY,
            "physical_provider_invalid_response",
            "MusicBrainz returned an invalid response; continue manually",
        ),
        Error::Status(_) => (
            StatusCode::BAD_GATEWAY,
            "physical_provider_failed",
            "MusicBrainz refused the lookup; try again later or continue manually",
        ),
    };
    error(status, code, message)
}
async fn price(
    State(state): State<ApiState>,
    input: Result<Query<BTreeMap<String, String>>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !parsed_query(input)?.is_empty() {
        return Err(invalid_query("price lookup accepts no query"));
    }
    let owner = admit_owner(&state, &request)?;
    let query: Price = json_body(request).await?;
    if !physical::valid_id(&query.id)
        || !["EUR", "USD", "GBP", "CHF", "JPY", "CAD", "AUD"].contains(&query.currency.as_str())
    {
        return Err(invalid_query(
            "unsupported physical price identity or currency",
        ));
    }
    #[cfg(not(feature = "fetch"))]
    {
        let _ = (state, owner, query);
        Err(unsupported())
    }
    #[cfg(feature = "fetch")]
    spawn_personal(state.inspection_slots.clone(), move || {
        owner.recheck(&state)?;
        let (discogs, mbid) = {
            let _guard = StoreLock::try_read(&state.data_dir).map_err(personal_lock_failure)?;
            let data = read_personal(&state.data_dir)?;
            let row = physical::find(&data, &owner.id, &query.id)
                .ok_or_else(|| invalid_query("physical copy not found"))?;
            (row.item.discogs, row.item.musicbrainz.clone())
        };
        let mut provider = state.physical_providers.try_lock().map_err(|_| personal_busy())?;
        let discogs = match discogs {
            Some(id) => id,
            None => {
                let mbid = mbid.ok_or_else(|| invalid_query("confirm an edition before consulting its price"))?;
                let edition = release_metadata(&mut provider.mb, &mbid)?;
                discogs_release(&edition).ok_or_else(|| error(StatusCode::NOT_FOUND,
                    "physical_discogs_unlinked", "MusicBrainz has no unambiguous Discogs release link; enter the exact Discogs release ID"))?
            }
        };
        let response = provider
            .discogs
            .get_json(&format!(
                "https://api.discogs.com/marketplace/stats/{discogs}?curr_abbr={}",
                query.currency
            ))
            .map_err(|_| provider_failure())?;
        let value: serde_json::Value =
            serde_json::from_str(&response.to_string_compact()).map_err(|_| provider_failure())?;
        let (lowest_price, num_for_sale) = price_values(&value, &query.currency)?;
        let now = clock::now_seconds();
        owner.admit(
            &state,
            Json(serde_json::json!({
                "source": format!("https://www.discogs.com/sell/release/{discogs}"),
                "fetched_at": now,
                "expires_at": now + aede_core::discogs::MAX_AGE_SECONDS,
                "kind": "lowest_asking_price",
                "lowest_price": lowest_price,
                "num_for_sale": num_for_sale,
                "attribution": "Data provided by Discogs."
            })),
        )
    })?
    .await
    .map_err(|_| unavailable())?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cover {
    id: String,
    expected: u64,
}
async fn cover(
    State(state): State<ApiState>,
    input: Result<Query<BTreeMap<String, String>>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !parsed_query(input)?.is_empty() {
        return Err(invalid_query("cover lookup accepts no query"));
    }
    let owner = admit_owner(&state, &request)?;
    owner.require_mutation()?;
    let query: Cover = json_body(request).await?;
    if !physical::valid_id(&query.id)
        || query.expected == 0
        || query.expected > 9_007_199_254_740_991
    {
        return Err(invalid_query("invalid physical cover identity or revision"));
    }
    #[cfg(not(feature = "fetch"))]
    {
        let _ = (state, owner, query);
        Err(unsupported())
    }
    #[cfg(feature = "fetch")]
    spawn_personal(state.inspection_slots.clone(), move || {
        let mbid = {
            let _guard = StoreLock::try_read(&state.data_dir).map_err(personal_lock_failure)?;
            owner.recheck(&state)?;
            let data = read_personal(&state.data_dir)?;
            let row = physical::find(&data, &owner.id, &query.id)
                .ok_or_else(|| invalid_query("physical copy not found"))?;
            if row.revision != query.expected {
                return Err(physical_error(
                    "physical item changed; reload before saving",
                ));
            }
            row.item.musicbrainz.clone().ok_or_else(|| {
                invalid_query("confirm the MusicBrainz edition before retrieving its cover")
            })?
        };
        let mut provider = state
            .physical_providers
            .try_lock()
            .map_err(|_| personal_busy())?;
        let edition_source = format!("https://coverartarchive.org/release/{mbid}");
        let (bytes, source, caption) = match provider
            .mb
            .get_bytes(&format!("{edition_source}/front-500"))
        {
            Ok(bytes) => (bytes, edition_source, "Cover Art Archive"),
            Err(aede_core::http::Error::Status(404)) => {
                let edition = release_metadata(&mut provider.mb, &mbid)?;
                let group = edition["release-group"]["id"]
                    .as_str()
                    .filter(|id| aede_core::musicbrainz::valid_id(id))
                    .ok_or_else(cover_unavailable)?;
                let source = format!("https://coverartarchive.org/release-group/{group}");
                let bytes = provider
                    .mb
                    .get_bytes(&format!("{source}/front-500"))
                    .map_err(|_| cover_unavailable())?;
                (bytes, source, "Album illustration — verify the pressing")
            }
            Err(failure) => return Err(identification_failure(failure)),
        };
        let extension = aede_core::coverart::image_kind(&bytes)
            .ok_or_else(|| invalid_query("invalid archive cover"))?;
        let photo = Photo {
            id: aede_core::accounts::random_token().map_err(|_| unavailable())?,
            kind: "cover".into(),
            caption: caption.into(),
            extension: extension.into(),
            source: Some(source),
            credit: "Original rights holders".into(),
        };
        let _guard = StoreLock::try_acquire(&state.data_dir).map_err(personal_lock_failure)?;
        owner.recheck(&state)?;
        let mut data = read_personal(&state.data_dir)?;
        let item = physical::find(&data, &owner.id, &query.id)
            .ok_or_else(|| invalid_query("physical copy not found"))?
            .item
            .clone();
        let now = clock::now_seconds();
        let mut row = physical::put(&mut data, &owner.id, &query.id, query.expected, item, now)
            .map_err(physical_error)?;
        row.photos.insert(0, photo.clone());
        physical::replace(&mut data, row.clone()).map_err(physical_error)?;
        physical::assets::save(&state.data_dir, &owner.id, &query.id, &photo, &bytes)
            .map_err(physical_error)?;
        owner.recheck(&state)?;
        user::save(&data, &user::user_path(&state.data_dir)).map_err(|_| unavailable())?;
        owner.admit(&state, Json(serde_json::json!({"item":row})))
    })?
    .await
    .map_err(|_| unavailable())?
}

#[cfg(feature = "fetch")]
fn release_metadata(
    client: &mut aede_core::http::Client,
    mbid: &str,
) -> Result<serde_json::Value, ApiError> {
    let response = request_identification(
        || {
            client.get_json(&format!(
                "https://musicbrainz.org/ws/2/release/{mbid}?inc=release-groups+url-rels&fmt=json"
            ))
        },
        || std::thread::sleep(std::time::Duration::from_secs(2)),
    )
    .map_err(identification_failure)?;
    release_metadata_response(&response, mbid)
}
#[cfg(any(feature = "fetch", test))]
fn release_metadata_response(
    response: &aede_core::json::Json,
    mbid: &str,
) -> Result<serde_json::Value, ApiError> {
    let value: serde_json::Value =
        serde_json::from_str(&response.to_string_compact()).map_err(|_| provider_failure())?;
    if !value["id"]
        .as_str()
        .is_some_and(|id| aede_core::musicbrainz::same_id(id, mbid))
    {
        return Err(provider_failure());
    }
    Ok(value)
}
#[cfg(feature = "fetch")]
fn cover_unavailable() -> ApiError {
    error(
        StatusCode::NOT_FOUND,
        "physical_cover_unavailable",
        "no archive cover is available for this edition or album; import a photograph instead",
    )
}
#[cfg(feature = "fetch")]
fn discogs_release(value: &serde_json::Value) -> Option<u64> {
    let ids: BTreeSet<_> = value["relations"]
        .as_array()?
        .iter()
        .filter(|row| row["type"] == "discogs")
        .filter_map(|row| row["url"]["resource"].as_str())
        .filter_map(|url| {
            url.strip_prefix("https://www.discogs.com/release/")
                .or_else(|| url.strip_prefix("http://www.discogs.com/release/"))
        })
        .filter_map(|tail| tail.split('-').next()?.parse::<u64>().ok())
        .filter(|id| *id > 0)
        .collect();
    (ids.len() == 1).then(|| ids.first().copied()).flatten()
}

#[cfg(any(feature = "fetch", test))]
fn provider_failure() -> ApiError {
    error(
        StatusCode::BAD_GATEWAY,
        "physical_provider_failed",
        "the physical provider returned an unavailable or invalid response; manual entry remains available",
    )
}
#[cfg(any(feature = "fetch", test))]
fn identify_candidates(
    value: &serde_json::Value,
    barcode: &str,
) -> Result<Vec<serde_json::Value>, ApiError> {
    let rows = value["releases"].as_array().ok_or_else(provider_failure)?;
    let text = |value: &serde_json::Value| {
        value
            .as_str()
            .filter(|s| s.len() <= 1024)
            .map(str::to_owned)
    };
    let mut candidates = Vec::new();
    for row in rows {
        let (Some(id), Some(title), Some(code)) = (
            row["id"].as_str(),
            row["title"].as_str(),
            row["barcode"].as_str(),
        ) else {
            continue;
        };
        if !aede_core::musicbrainz::valid_id(id)
            || title.trim().is_empty()
            || title.len() > 512
            || (code != barcode && code.trim_start_matches('0') != barcode.trim_start_matches('0'))
        {
            continue;
        }
        let artist = row["artist-credit"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .take(32)
                    .filter_map(|row| text(&row["name"]))
                    .collect::<Vec<_>>()
                    .join(" / ")
            })
            .unwrap_or_default();
        if artist.len() > 512 {
            continue;
        }
        let label = row["label-info"].as_array().and_then(|rows| rows.first());
        let formats = row["media"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .take(32)
                    .filter_map(|row| text(&row["format"]))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        candidates.push(serde_json::json!({
            "id": id, "title": title, "artist": artist,
            "date": text(&row["date"]), "country": text(&row["country"]),
            "label": label.and_then(|row| text(&row["label"]["name"])),
            "catalogue_number": label.and_then(|row| text(&row["catalog-number"])),
            "formats": formats, "source": format!("https://musicbrainz.org/release/{id}")
        }));
        if candidates.len() == 25 {
            break;
        }
    }
    Ok(candidates)
}
#[cfg(any(feature = "fetch", test))]
fn price_values(
    value: &serde_json::Value,
    currency: &str,
) -> Result<(serde_json::Value, serde_json::Value), ApiError> {
    let price = value.get("lowest_price").ok_or_else(provider_failure)?;
    let count = value.get("num_for_sale").ok_or_else(provider_failure)?;
    let price_is_valid = price.is_null()
        || (price["currency"].as_str() == Some(currency)
            && price["value"]
                .as_f64()
                .is_some_and(|v| v.is_finite() && v >= 0.0));
    let count_is_valid =
        count.is_null() || count.as_u64().is_some_and(|v| v <= 9_007_199_254_740_991);
    if price_is_valid && count_is_valid {
        Ok((price.clone(), count.clone()))
    } else {
        Err(provider_failure())
    }
}
#[cfg(test)]
#[path = "personal_physical_provider_tests.rs"]
mod tests;
