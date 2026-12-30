//! `POST /v1/events`: a batch of events from a web app, signed in or not. Each goes on the bus under the topic
//! of its type, all in one transaction, and the answer is 202; counting happens later, on the bus ([`crate::jobs`]).

use std::collections::HashSet;

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use bui_server::ratelimit::{client_ip, ip_key};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::{MaybeViewer, Viewer},
    error::ApiError,
    events::Sent,
};

#[derive(Debug, Deserialize)]
pub struct Batch {
    /// Read one by one: an event this version does not know is left out, and the others count.
    events: Vec<Value>,
}

pub async fn post_events(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    headers: HeaderMap,
    Json(batch): Json<Batch>,
) -> Result<Response, ApiError> {
    let most = state.config.limits.events.per_request;
    if batch.events.len() > most {
        return Err(ApiError::InvalidRequest(format!(
            "at most {most} events at a time"
        )));
    }
    within_limits(&state, viewer.as_ref(), &headers)?;
    let sent: Vec<Sent> = batch
        .events
        .into_iter()
        .filter_map(|e| serde_json::from_value(e).ok())
        .collect();
    let own = match &viewer {
        Some(v) => own_listings(&state, v.user_id, &sent).await?,
        None => HashSet::new(),
    };
    let mut taken = 0;
    let mut tx = state.db.begin().await?;
    for Sent { id, event } in &sent {
        // Looking at one's own tile is not somebody opening it
        if event.listing().is_some_and(|l| own.contains(&l)) {
            continue;
        }
        let message = bus::Message::new(event.topic(), json!(event)).dedup(format!("event:{id}"));
        state.bus.publish(&mut tx, message).await?;
        taken += 1;
    }
    tx.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "taken": taken }))).into_response())
}

fn within_limits(
    state: &AppState,
    viewer: Option<&Viewer>,
    headers: &HeaderMap,
) -> Result<(), ApiError> {
    let checked = match viewer {
        Some(v) => state.members.check(v.user_id),
        None => match client_ip(headers, state.config.server.trust_cf_connecting_ip) {
            Some(ip) => state.visitors.check(ip_key(ip)),
            None => Ok(()),
        },
    };
    checked.map_err(|retry_after| ApiError::RateLimited { retry_after })
}

/// Which of the tiles in `sent` this person put up.
async fn own_listings(
    state: &AppState,
    person: Uuid,
    sent: &[Sent],
) -> Result<HashSet<Uuid>, sqlx::Error> {
    let listings: Vec<Uuid> = sent.iter().filter_map(|s| s.event.listing()).collect();
    if listings.is_empty() {
        return Ok(HashSet::new());
    }
    let own = sqlx::query_scalar!(
        r#"SELECT DISTINCT listing_id AS "listing_id!" FROM rentals
            WHERE listing_id = ANY($1) AND renter_id = $2"#,
        &listings,
        person
    )
    .fetch_all(&state.db)
    .await?;
    Ok(own.into_iter().collect())
}
