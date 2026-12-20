//! Explicit owner-private recovery, using the same inventory and reversible edits as the CLI.
use super::*;
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};
const LIMIT: usize = 50;

pub(super) fn routes() -> Router<ApiState> {
    Router::new().route("/api/me/v1/reattachments", get(list).post(change))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    view: Option<String>,
    offset: Option<usize>,
    from: Option<String>,
    q: Option<String>,
}
fn reference(raw: &str) -> Result<EntityRef, ApiError> {
    bounded_text(raw, "reference", MAX_REFERENCE_BYTES)?;
    EntityRef::parse_token(raw)
        .filter(|r| !r.key.trim().is_empty())
        .ok_or_else(|| invalid_reference("invalid personal reference"))
}
fn allowed(state: &ApiState) -> Result<(), ApiError> {
    // An unresolved reference cannot be proven outside a blocked artist's graph.
    if crate::parental::filters_catalogue(state) {
        return Err(error(
            StatusCode::FORBIDDEN,
            "reattachment_filtered",
            "reference recovery is unavailable with artist filtering",
        ));
    }
    Ok(())
}
fn summary(row: user::RelinkSummary) -> Value {
    json!({"annotations":row.annotations,"plays":row.plays,"counts":row.counts,
        "relations":row.relations,"playlists":row.playlists,"scrobbles":row.scrobbles,
        "client_queues":row.client_queues})
}
async fn list(
    State(state): State<ApiState>,
    query: Result<Query<Selection>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    allowed(&state)?;
    let selection = parsed_query(query)?;
    let view = selection.view.as_deref().unwrap_or("waiting");
    let offset = selection.offset.unwrap_or(0);
    if !["waiting", "history", "candidates"].contains(&view)
        || offset > 1_000_000
        || (view != "candidates" && (selection.from.is_some() || selection.q.is_some()))
    {
        return Err(invalid_query("invalid reattachment page"));
    }
    if let Some(q) = &selection.q {
        bounded_text(q, "q", 256)?;
    }
    spawn_personal(state.inspection_slots.clone(), move || {
        let (_guard, catalog, data) = locked_personal_read(&state)?;
        owner.recheck(&state)?;
        allowed(&state)?;
        let view = selection.view.as_deref().unwrap_or("waiting");
        if view == "history" {
            let rows = data.relinks.iter().rev().filter(|row| row.owner == owner.id);
            let total = rows.clone().count();
            let items: Vec<Value> = rows.skip(offset).take(LIMIT).map(|row| {
                json!({"id":row.id,"from":row.from.to_token(),"to":row.to.to_token(),"at":row.at,
                    "undone_at":row.undone_at,"can_undo":data.preview_undo_relink(&owner.id,row.id).is_ok()})
            }).collect();
            return owner.admit(&state, Json(json!({"view":view,"total":total,"offset":offset,"limit":LIMIT,"items":items})));
        }
        let rows: Vec<Value> = match view {
            "waiting" => user::waiting_references(&catalog, &data, &owner.id, None).into_iter().map(|row| {
                json!({"reference":row.reference.to_token(),"title":row.reference.display_name(&catalog),
                    "summary":{"annotations":row.annotations,"plays":row.plays,"counts":row.counts,
                    "relations":row.relations,"playlists":row.playlists,"scrobbles":row.scrobbles,
                    "client_queues":row.client_queues}})
            }).collect(),
            _ => {
                let from = reference(selection.from.as_deref().ok_or_else(|| invalid_query("from required"))?)?;
                if !user::waiting_references(&catalog,&data,&owner.id,None).iter().any(|r| r.reference == from) {
                    return Err(invalid_query("source is not an owned waiting reference"));
                }
                let q = selection.q.as_deref().filter(|q| !q.trim().is_empty()).ok_or_else(|| invalid_query("search text required"))?;
                catalog.search(q,usize::MAX).into_iter().filter(|r| r.kind == from.kind)
                    .filter_map(|r| EntityRef::of(&catalog,r.kind,r.id).map(|reference| json!({"reference":reference.to_token(),"title":r.name,"detail":r.detail}))).collect()
            }
        };
        owner.admit(&state, Json(json!({"view":view,"total":rows.len(),"offset":offset,"limit":LIMIT,
            "items":rows.into_iter().skip(offset).take(LIMIT).collect::<Vec<_>>()})))
    })?.await.map_err(|_| unavailable())?
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    Preview {
        from: String,
        to: String,
    },
    Apply {
        from: String,
        to: String,
        revision: String,
    },
    PreviewForgetAll,
    ForgetAll {
        revision: String,
    },
    PreviewForget {
        from: String,
    },
    Forget {
        from: String,
        revision: String,
    },
    PreviewUndo {
        id: u64,
    },
    Undo {
        id: u64,
        revision: String,
    },
}
impl Change {
    fn writes(&self) -> bool {
        matches!(
            self,
            Self::Apply { .. } | Self::Undo { .. } | Self::Forget { .. } | Self::ForgetAll { .. }
        )
    }
}
fn refused(message: String) -> ApiError {
    error(StatusCode::BAD_REQUEST, "reattachment_refused", message)
}
fn execute(
    catalog: &Catalog,
    data: &mut UserData,
    owner: &str,
    input: &Change,
) -> Result<Value, ApiError> {
    if matches!(input, Change::PreviewForgetAll | Change::ForgetAll { .. }) {
        let expected = match input {
            Change::ForgetAll { revision } => Some(revision.as_str()),
            _ => None,
        };
        let (total, measured, revision) = data
            .forget_all_waiting(owner, catalog, expected)
            .ok_or_else(|| {
                error(
                    StatusCode::CONFLICT,
                    "reattachment_changed",
                    "personal records changed; preview again",
                )
            })?;
        return Ok(
            json!({"total":total,"summary":summary(measured),"revision":revision,
            "applied":input.writes()}),
        );
    }
    if let Change::PreviewForget { from } | Change::Forget { from, .. } = input {
        let from = reference(from)?;
        let measured = data
            .preview_forget_waiting(owner, &from, catalog)
            .map_err(|message| {
                error(
                    StatusCode::BAD_REQUEST,
                    "reattachment_forget_refused",
                    message,
                )
            })?;
        let revision = data.reattachment_revision(owner, &from, &from);
        if let Change::Forget {
            revision: expected, ..
        } = input
        {
            if expected != &revision {
                return Err(error(
                    StatusCode::CONFLICT,
                    "reattachment_changed",
                    "personal records changed; preview again",
                ));
            }
            data.forget_waiting(owner, &from, catalog)
                .map_err(refused)?;
        }
        return Ok(json!({
            "from":from.to_token(),"applied":input.writes(),"revision":revision,
            "summary":summary(measured)
        }));
    }
    let undo = matches!(input, Change::PreviewUndo { .. } | Change::Undo { .. });
    let (from, to, id) = match input {
        Change::Preview { from, to } | Change::Apply { from, to, .. } => {
            let from = reference(from)?;
            let to = reference(to)?;
            let destination = to
                .resolve(catalog)
                .and_then(|id| EntityRef::of(catalog, to.kind, id))
                .ok_or_else(|| refused("the destination is not in the catalogue".into()))?;
            (from, destination, None)
        }
        Change::PreviewUndo { id } | Change::Undo { id, .. } => {
            let row = data
                .relinks
                .iter()
                .find(|r| r.owner == owner && r.id == *id)
                .ok_or_else(|| refused("unknown owned reattachment".into()))?;
            (row.from.clone(), row.to.clone(), Some(*id))
        }
        Change::PreviewForget { .. }
        | Change::Forget { .. }
        | Change::PreviewForgetAll
        | Change::ForgetAll { .. } => unreachable!(),
    };
    let measured = if let Some(id) = id {
        data.preview_undo_relink(owner, id)
    } else {
        data.preview_relink(owner, &from, &to, catalog)
    }
    .map_err(refused)?;
    let revision = data.reattachment_revision(owner, &from, &to);
    let revision = if let Some(id) = id {
        let mut hash = DefaultHasher::new();
        (id, &revision).hash(&mut hash);
        format!("{:016x}", hash.finish())
    } else {
        revision
    };
    if let Change::Apply {
        revision: expected, ..
    }
    | Change::Undo {
        revision: expected, ..
    } = input
        && expected != &revision
    {
        return Err(error(
            StatusCode::CONFLICT,
            "reattachment_changed",
            "personal records changed; preview again",
        ));
    }
    let saved_id = match input {
        Change::Apply { .. } => Some(
            data.relink(owner, &from, &to, catalog, clock::now_seconds())
                .map_err(refused)?,
        ),
        Change::Undo { id, .. } => {
            data.undo_relink(owner, *id, clock::now_seconds())
                .map_err(refused)?;
            Some(*id)
        }
        _ => id,
    };
    Ok(
        json!({"from":from.to_token(),"to":to.to_token(),"id":saved_id,"undo":undo,"applied":input.writes(),"revision":revision,"summary":summary(measured)}),
    )
}
async fn change(State(state): State<ApiState>, request: Request) -> Result<Json<Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    owner.require_mutation()?;
    no_query(&request)?;
    allowed(&state)?;
    let input: Change = json_body(request).await?;
    spawn_personal(state.inspection_slots.clone(), move || {
        if input.writes() {
            locked_update(&state.data_dir, &state, &owner, |catalog, data| {
                allowed(&state)?;
                execute(catalog, data, &owner.id, &input).map(Json)
            })
        } else {
            let (_guard, catalog, mut data) = locked_personal_read(&state)?;
            allowed(&state)?;
            owner.admit(
                &state,
                execute(&catalog, &mut data, &owner.id, &input).map(Json)?,
            )
        }
    })?
    .await
    .map_err(|_| unavailable())?
}

#[cfg(test)]
#[path = "personal_reattachments_tests.rs"]
mod tests;
