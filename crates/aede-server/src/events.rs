//! Bounded WebSocket notification streams.

use super::*;

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum CatalogEvent {
    Snapshot {
        scanned_at: Option<u64>,
    },
    CatalogChanged {
        scanned_at: Option<u64>,
    },
    TaskStarted {
        task_id: u64,
        task_kind: &'static str,
    },
    TaskProgress {
        task_id: u64,
        task_kind: &'static str,
        phase: &'static str,
        done: usize,
        total: usize,
    },
    TaskCompleted {
        task_id: u64,
        task_kind: &'static str,
        scanned_at: Option<u64>,
    },
    TaskFailed {
        task_id: u64,
        task_kind: &'static str,
        code: &'static str,
        message: String,
    },
    Error {
        operation: &'static str,
        code: &'static str,
        message: String,
    },
}

pub(super) async fn events(
    ws: WebSocketUpgrade,
    State(state): State<ApiState>,
    principal: Option<axum::Extension<auth::Principal>>,
    admin: Option<axum::Extension<auth::AdministrativeAccess>>,
    request: Request,
) -> Result<Response, ApiError> {
    personal::no_query(&request)?;
    upgrade_notifications(
        ws,
        state,
        false,
        auth::SocketIdentity {
            session: principal.map(|p| p.0),
            administrative: admin.is_some(),
        },
    )
}

pub(super) async fn activity(
    ws: WebSocketUpgrade,
    State(state): State<ApiState>,
    principal: Option<axum::Extension<auth::Principal>>,
    admin: Option<axum::Extension<auth::AdministrativeAccess>>,
    request: Request,
) -> Result<Response, ApiError> {
    personal::no_query(&request)?;
    upgrade_notifications(
        ws,
        state,
        true,
        auth::SocketIdentity {
            session: principal.map(|p| p.0),
            administrative: admin.is_some(),
        },
    )
}

pub(super) fn upgrade_notifications(
    ws: WebSocketUpgrade,
    state: ApiState,
    include_tasks: bool,
    identity: auth::SocketIdentity,
) -> Result<Response, ApiError> {
    let permit = state
        .websocket_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "connection_limit",
                "too many notification connections",
            )
        })?;
    // An accepted upgrade must retain a shutdown sent before its callback runs.
    let shutdown = state.shutdown.subscribe();
    Ok(ws
        .max_message_size(MAX_WEBSOCKET_MESSAGE)
        .max_frame_size(MAX_WEBSOCKET_MESSAGE)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            event_stream(socket, state, include_tasks, identity, shutdown).await;
        }))
}

pub(super) async fn event_stream(
    mut socket: WebSocket,
    state: ApiState,
    include_tasks: bool,
    identity: auth::SocketIdentity,
    mut shutdown: crate::shutdown::Receiver,
) {
    let mut receiver = state.events.subscribe();
    let mut authorization = tokio::time::interval(Duration::from_secs(1));
    // The first snapshot can wait behind a catalog writer. Keep the same
    // revocation/shutdown boundary here as for every subsequent notification.
    let initial = async {
        if !notification_live(&state, &identity).await {
            return None;
        }
        let publication = crate::runtime::catalog_scanned_at(&state);
        tokio::pin!(publication);
        let scanned_at = loop {
            tokio::select! {
                _ = authorization.tick() => {
                    if !notification_live(&state, &identity).await { return None; }
                }
                scanned_at = &mut publication => break scanned_at,
            }
        };
        if !notification_live(&state, &identity).await {
            return None;
        }
        Some(CatalogEvent::Snapshot { scanned_at })
    };
    let Some(initial) = await_notification(&mut socket, &mut shutdown, initial).await else {
        return;
    };
    if send_event(&mut socket, &initial).await.is_err() {
        return;
    }
    enum Notification {
        Event(CatalogEvent),
        Lagged,
    }
    loop {
        let next = async {
            loop {
                tokio::select! {
                    _ = authorization.tick() => {
                        if !notification_live(&state, &identity).await {
                            return None;
                        }
                    }
                    event = receiver.recv() => match event {
                        Ok(event) => {
                            if !notification_live(&state, &identity).await { return None; }
                            if include_tasks || matches!(event, CatalogEvent::CatalogChanged { .. }) {
                                return Some(Notification::Event(event));
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            return Some(Notification::Lagged);
                        }
                        Err(broadcast::error::RecvError::Closed) => return None,
                    },
                }
            }
        };
        let Some(notification) = await_notification(&mut socket, &mut shutdown, next).await else {
            return;
        };
        let event = match notification {
            Notification::Event(event) => event,
            Notification::Lagged => {
                // The missing range may contain the last catalogue change.
                // Reconnecting provides a fresh snapshot through the usual admission.
                let _ = send_message(
                    &mut socket,
                    Message::Close(Some(CloseFrame {
                        code: close_code::AGAIN,
                        reason: "Notification backlog exceeded. Reconnect for a snapshot.".into(),
                    })),
                )
                .await;
                return;
            }
        };
        if send_event(&mut socket, &event).await.is_err() {
            return;
        }
    }
}

async fn notification_live(state: &ApiState, identity: &auth::SocketIdentity) -> bool {
    if state.parental_scope.is_none() {
        return auth::socket_live(state, identity).await;
    }
    // Queue bounded notification bursts instead of treating healthy policy-read
    // contention as revocation. Detached reads retain their permit until exit.
    let permit = match tokio::time::timeout(
        Duration::from_secs(2),
        state.parental.read_slots.clone().acquire_owned(),
    )
    .await
    {
        Ok(Ok(permit)) => permit,
        _ => return false,
    };
    auth::socket_live_with(state, identity, move |for_check| {
        let _permit = &permit;
        // Catalog publications are the purpose of this stream; only a
        // changed or unavailable policy invalidates its captured scope.
        parental::confirm(for_check).is_ok()
    })
    .await
}

// Catalog, credential and policy waits cannot prevent connection retirement.
// Detached blocking reads retain their own admission permits until they finish.
async fn await_notification<T>(
    socket: &mut WebSocket,
    shutdown: &mut crate::shutdown::Receiver,
    prepared: impl Future<Output = Option<T>>,
) -> Option<T> {
    tokio::pin!(prepared);
    loop {
        tokio::select! {
            biased;
            _ = shutdown.recv() => {
                let _ = send_message(socket, Message::Close(None)).await;
                return None;
            },
            event = &mut prepared => {
                if event.is_none() {
                    let _ = send_message(socket, Message::Close(Some(CloseFrame {
                        code: close_code::POLICY,
                        reason: "notification access could not be verified".into(),
                    }))).await;
                }
                return event;
            },
            incoming = socket.recv() => {
                if !notification_input(socket, incoming).await { return None; }
            },
        }
    }
}

// The initial catalog wait and the established stream share one input policy.
async fn notification_input(
    socket: &mut WebSocket,
    incoming: Option<Result<Message, axum::Error>>,
) -> bool {
    match incoming {
        Some(Ok(Message::Ping(_) | Message::Pong(_))) => true,
        Some(Ok(Message::Text(_) | Message::Binary(_))) => {
            let _ = send_message(
                socket,
                Message::Close(Some(CloseFrame {
                    code: close_code::POLICY,
                    reason: "notification sockets accept no application messages".into(),
                })),
            )
            .await;
            false
        }
        Some(Ok(Message::Close(_))) | None | Some(Err(_)) => false,
    }
}

pub(super) async fn send_event(socket: &mut WebSocket, event: &CatalogEvent) -> Result<(), ()> {
    let payload = serde_json::to_string(event).map_err(|_| ())?;
    send_message(socket, Message::Text(payload)).await
}

pub(super) async fn send_message(socket: &mut WebSocket, message: Message) -> Result<(), ()> {
    tokio::time::timeout(WEBSOCKET_SEND_TIMEOUT, socket.send(message))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
