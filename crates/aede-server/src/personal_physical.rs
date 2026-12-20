//! Owner-private physical inventory; no catalogue hydration is needed for manual items.
use super::*;
use aede_core::physical::{self, Item, Loan, Photo, Record};
#[path = "personal_physical_providers.rs"]
mod providers;
#[cfg(feature = "fetch")]
pub(crate) use providers::Providers;
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Filter {
    id: Option<String>,
    offset: usize,
    limit: Option<usize>,
    q: String,
    format: String,
    status: String,
    barcode: String,
    parent: Option<String>,
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Save {
        id: String,
        expected: u64,
        #[serde(deserialize_with = "jobs::object")]
        item: Box<Item>,
    },
    Delete {
        id: String,
        expected: u64,
    },
    Lend {
        id: String,
        expected: u64,
        #[serde(deserialize_with = "jobs::object")]
        loan: Loan,
    },
    Return {
        id: String,
        expected: u64,
        date: String,
    },
    Photo {
        id: String,
        expected: u64,
        #[serde(deserialize_with = "jobs::object")]
        photo: Photo,
        hex: String,
    },
    RemovePhoto {
        id: String,
        expected: u64,
        photo: String,
    },
    PrimaryPhoto {
        id: String,
        expected: u64,
        photo: String,
    },
}

type ObjectFields = BTreeMap<String, serde::de::IgnoredAny>;

// Check nested object shapes at the HTTP boundary without changing Core's
// persisted deserializers. Ignored values avoid copying the metadata again.
#[derive(Default, Deserialize)]
#[serde(default)]
struct AcquisitionObjects {
    #[serde(rename = "paid")]
    _paid: Option<ObjectFields>,
    #[serde(rename = "shipping")]
    _shipping: Option<ObjectFields>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct ItemObjects {
    #[serde(rename = "condition")]
    _condition: ObjectFields,
    #[serde(rename = "wear")]
    _wear: ObjectFields,
    #[serde(rename = "acquisition", deserialize_with = "jobs::object")]
    _acquisition: AcquisitionObjects,
    #[serde(rename = "expected")]
    _expected: Vec<ObjectFields>,
    #[serde(rename = "estimated")]
    _estimated: Option<ObjectFields>,
    #[serde(rename = "asking")]
    _asking: Option<ObjectFields>,
    #[serde(rename = "sold")]
    _sold: Option<ObjectFields>,
}
#[derive(Deserialize)]
struct SaveObjects {
    #[serde(rename = "item", deserialize_with = "jobs::object")]
    _item: ItemObjects,
}
pub(super) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/me/v1/physical-items", get(read).post(write))
        .route("/api/me/v1/physical-photo", get(photo))
        .merge(providers::routes())
}
fn admit_owner(state: &ApiState, request: &Request) -> Result<PersonalOwner, ApiError> {
    let owner = PersonalOwner::from_request(state, request)?;
    if crate::parental::supervised(state) {
        return Err(error(
            StatusCode::FORBIDDEN,
            "physical_unavailable",
            "physical inventory is not available in a supervised session",
        ));
    }
    Ok(owner)
}
fn physical_error(e: impl std::fmt::Display) -> ApiError {
    let detail = e.to_string();
    error(
        if detail.contains("changed; reload") {
            StatusCode::CONFLICT
        } else {
            StatusCode::BAD_REQUEST
        },
        "physical_invalid",
        detail,
    )
}
fn view(rows: &[Record], filter: &Filter) -> Result<serde_json::Value, ApiError> {
    if filter.offset > 50_000
        || filter.limit.is_some_and(|v| v == 0 || v > 100)
        || filter.q.len() > 1024
        || filter.barcode.len() > 64
    {
        return Err(invalid_query("invalid physical collection window"));
    }
    if let Some(id) = &filter.id {
        if !physical::valid_id(id)
            || filter.offset != 0
            || filter.limit.is_some()
            || !filter.q.is_empty()
            || !filter.format.is_empty()
            || !filter.status.is_empty()
            || !filter.barcode.is_empty()
            || filter.parent.is_some()
        {
            return Err(invalid_query(
                "copy identity cannot be combined with collection filters",
            ));
        }
        return rows
            .iter()
            .find(|r| r.id == *id)
            .map(|r| serde_json::json!({"item":r}))
            .ok_or_else(|| {
                error(
                    StatusCode::NOT_FOUND,
                    "physical_not_found",
                    "physical copy not found",
                )
            });
    }
    if (!filter.format.is_empty()
        && ![
            "vinyl",
            "cassette",
            "cd",
            "sacd",
            "dvd",
            "bluray",
            "minidisc",
            "reel",
            "eight_track",
            "boxset",
            "book",
            "poster",
            "accessory",
            "other",
        ]
        .contains(&filter.format.as_str()))
        || (!filter.status.is_empty()
            && ![
                "owned", "borrowed", "wanted", "for_sale", "sold", "gifted", "lost", "archived",
                "loaned",
            ]
            .contains(&filter.status.as_str()))
        || filter
            .parent
            .as_ref()
            .is_some_and(|p| !physical::valid_id(p))
    {
        return Err(invalid_query("invalid physical collection filter"));
    }
    let query = text::SearchText::new(&filter.q);
    let mut selected: Vec<_> = rows
        .iter()
        .filter(|r| {
            (filter.format.is_empty() || r.item.format == filter.format)
                && (filter.status.is_empty()
                    || r.item.status == filter.status
                    || filter.status == "loaned" && r.loans.iter().any(|l| l.returned.is_none()))
                && (filter.barcode.is_empty() || r.item.barcode == filter.barcode)
                && filter
                    .parent
                    .as_ref()
                    .is_none_or(|p| r.item.parent.as_deref() == Some(p))
                && query.as_ref().is_none_or(|query| {
                    query.occurs_in(&format!(
                        "{} {} {} {} {}",
                        r.item.artist,
                        r.item.title,
                        r.item.location,
                        r.item.barcode,
                        r.item.tags.join(" ")
                    ))
                })
        })
        .collect();
    selected.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut values = BTreeMap::<String, u64>::new();
    let mut valued = 0;
    for r in rows.iter().filter(|r| {
        r.item.parent.is_none() && ["owned", "for_sale"].contains(&r.item.status.as_str())
    }) {
        if let Some(value) = &r.item.estimated {
            let total = values.entry(value.currency.clone()).or_default();
            *total = total
                .checked_add(value.minor)
                .filter(|v| *v <= 9_007_199_254_740_991)
                .ok_or_else(|| invalid_query("physical collection value overflow"))?;
            valued += 1;
        }
    }
    Ok(
        serde_json::json!({"total":selected.len(),"offset":filter.offset,"items":selected.into_iter().skip(filter.offset).take(filter.limit.unwrap_or(40)).collect::<Vec<_>>(),"statistics":{"copies":rows.len(),"roots":rows.iter().filter(|r|r.item.parent.is_none()).count(),"loaned":rows.iter().filter(|r|r.loans.iter().any(|l|l.returned.is_none())).count(),"incomplete":rows.iter().filter(|r|r.item.expected.iter().any(|c|c.present<c.quantity)).count(),"valued":valued,"values":values}}),
    )
}
async fn read(
    State(state): State<ApiState>,
    input: Result<Query<Filter>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let filter = parsed_query(input)?;
    let owner = admit_owner(&state, &request)?;
    empty_body(&body(request).await?)?;
    spawn_personal(state.inspection_slots.clone(), move || {
        let _guard = StoreLock::try_read(&state.data_dir).map_err(personal_lock_failure)?;
        owner.recheck(&state)?;
        let data = read_personal(&state.data_dir)?;
        let rows: Vec<_> = data
            .physical_items
            .into_iter()
            .filter(|r| r.owner == owner.id)
            .collect();
        owner.admit(&state, Json(view(&rows, &filter)?))
    })?
    .await
    .map_err(|_| unavailable())?
}
async fn write(
    State(state): State<ApiState>,
    input: Result<Query<BTreeMap<String, String>>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !parsed_query(input)?.is_empty() {
        return Err(invalid_query("physical writes do not accept selectors"));
    }
    let owner = admit_owner(&state, &request)?;
    owner.require_mutation()?;
    let bytes =
        body_with_limit(request, physical::assets::MAX_PHOTO_BYTES * 2 + 256 * 1024).await?;
    let edit: Edit = jobs::decode(&bytes)?;
    if matches!(&edit, Edit::Save { .. }) {
        let _: SaveObjects = jobs::decode(&bytes)?;
    }
    spawn_personal(state.inspection_slots.clone(), move || {
        let _guard = StoreLock::try_acquire(&state.data_dir).map_err(personal_lock_failure)?;
        owner.recheck(&state)?;
        let mut data = read_personal(&state.data_dir)?;
        let now = clock::now_seconds();
        let result = match edit {
            Edit::Save { id, expected, item } => Some(
                physical::put(&mut data, &owner.id, &id, expected, *item, now)
                    .map_err(physical_error)?,
            ),
            Edit::Delete { id, expected } => {
                physical::remove(&mut data, &owner.id, &id, expected).map_err(physical_error)?;
                None
            }
            Edit::Lend { id, expected, loan } => Some(
                physical::lend(&mut data, &owner.id, &id, expected, loan, now)
                    .map_err(physical_error)?,
            ),
            Edit::Return { id, expected, date } => Some(
                physical::give_back(&mut data, &owner.id, &id, expected, date, now)
                    .map_err(physical_error)?,
            ),
            Edit::Photo {
                id,
                expected,
                photo,
                hex,
            } => {
                if photo.source.is_some() || !photo.credit.is_empty() {
                    return Err(invalid_query(
                        "manual photographs cannot claim provider provenance",
                    ));
                }
                let item = physical::find(&data, &owner.id, &id)
                    .ok_or_else(|| invalid_query("physical item not found"))?
                    .item
                    .clone();
                let mut row = physical::put(&mut data, &owner.id, &id, expected, item, now)
                    .map_err(physical_error)?;
                row.photos.push(photo.clone());
                physical::replace(&mut data, row.clone()).map_err(physical_error)?;
                let bytes = physical::assets::decode(&hex).map_err(physical_error)?;
                owner.recheck(&state)?;
                physical::assets::save(&state.data_dir, &owner.id, &id, &photo, &bytes)
                    .map_err(physical_error)?;
                Some(row)
            }
            Edit::PrimaryPhoto {
                id,
                expected,
                photo,
            } => {
                let item = physical::find(&data, &owner.id, &id)
                    .ok_or_else(|| invalid_query("physical item not found"))?
                    .item
                    .clone();
                let mut row = physical::put(&mut data, &owner.id, &id, expected, item, now)
                    .map_err(physical_error)?;
                let at = row
                    .photos
                    .iter()
                    .position(|p| p.id == photo)
                    .ok_or_else(|| invalid_query("physical photo not found"))?;
                let selected = row.photos.remove(at);
                row.photos.insert(0, selected);
                physical::replace(&mut data, row.clone()).map_err(physical_error)?;
                Some(row)
            }
            Edit::RemovePhoto {
                id,
                expected,
                photo,
            } => {
                let item = physical::find(&data, &owner.id, &id)
                    .ok_or_else(|| invalid_query("physical item not found"))?
                    .item
                    .clone();
                let mut row = physical::put(&mut data, &owner.id, &id, expected, item, now)
                    .map_err(physical_error)?;
                if !row.photos.iter().any(|p| p.id == photo) {
                    return Err(invalid_query("physical photo not found"));
                }
                row.photos.retain(|p| p.id != photo);
                physical::replace(&mut data, row.clone()).map_err(physical_error)?;
                Some(row)
            }
        };
        owner.recheck(&state)?;
        user::save(&data, &user::user_path(&state.data_dir)).map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "store_error",
                "physical inventory could not be saved",
            )
        })?;
        owner.admit(&state, Json(serde_json::json!({"item":result})))
    })?
    .await
    .map_err(|_| unavailable())?
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PhotoQuery {
    item: String,
    id: String,
    size: Option<u32>,
}
async fn photo(
    State(state): State<ApiState>,
    input: Result<Query<PhotoQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<serde_json::Value>, ApiError> {
    let query = parsed_query(input)?;
    let owner = admit_owner(&state, &request)?;
    empty_body(&body(request).await?)?;
    spawn_personal(state.inspection_slots.clone(),move||{
        let _guard=StoreLock::try_read(&state.data_dir).map_err(personal_lock_failure)?;owner.recheck(&state)?;
        let data=read_personal(&state.data_dir)?;let row=physical::find(&data,&owner.id,&query.item).ok_or_else(||error(StatusCode::NOT_FOUND,"physical_not_found","physical copy not found"))?;
        let photo=row.photos.iter().find(|p|p.id==query.id).ok_or_else(||error(StatusCode::NOT_FOUND,"physical_not_found","physical photo not found"))?;
        let bytes=physical::assets::read(&state.data_dir,&owner.id,&row.id,photo).map_err(physical_error)?;
        let size=query.size.unwrap_or(400);if !(1..=1600).contains(&size){return Err(invalid_query("invalid physical photo thumbnail size"));}
        let rendered=aede_core::coverart::render_image(&bytes,Some(size)).map_err(physical_error)?;
        owner.admit(&state,Json(serde_json::json!({"hex":physical::assets::encode(&rendered.bytes),"extension":rendered.format})))
    })?.await.map_err(|_|unavailable())?
}
#[cfg(test)]
#[path = "personal_physical_tests.rs"]
mod tests;
