//! What the CMS publishes when a document changes (docs/22-content-templates.md §8.1). Subscriptions
//! `deliver.<app>` send these to the app owning the template ([`crate::jobs`]).
//!
//! | Topic | Payload |
//! |---|---|
//! | `document.saved` | `{document_id, template, space, owner_id, version, hidden, projection}` (also after a moderation change, and when one of its pictures settles) |
//! | `document.deleted` | `{document_id, template, space, owner_id}` |

use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

use super::repo;
use crate::{
    config::Config,
    templates::{Template, validate},
};

pub const SAVED: &str = "document.saved";
pub const DELETED: &str = "document.deleted";

/// What [`saved`] needs to know about the document.
pub struct Saved<'a> {
    pub id: Uuid,
    pub owner: Uuid,
    pub version: i32,
    pub hidden: bool,
    pub data: &'a Map<String, Value>,
}

/// The `document.saved` payload, with the template's projection.
pub async fn saved_payload(
    conn: &mut PgConnection,
    config: &Config,
    t: &Template,
    d: &Saved<'_>,
) -> Result<Value, sqlx::Error> {
    let ids: Vec<Uuid> = t
        .fields
        .iter()
        .filter(|f| f.kind.is_image())
        .flat_map(|f| validate::image_ids(d.data, &f.name))
        .collect();
    let images = if ids.is_empty() {
        Vec::new()
    } else {
        repo::images(&mut *conn, &ids).await?
    };
    let projection = validate::project(t, d.data, &config.limits.documents, |id| {
        images
            .iter()
            .find(|i| i.id == id)
            .map(|i| validate::ImageFacts {
                status: if i.withdrawn_at.is_some() {
                    "withdrawn".into()
                } else {
                    i.status.clone()
                },
                accent_color: i.accent_color.clone(),
                master_sha256: i.master_sha256.clone(),
            })
    });
    Ok(json!({
        "document_id": d.id,
        "template": t.id,
        "space": t.space,
        "owner_id": d.owner,
        "version": d.version,
        "hidden": d.hidden,
        "projection": projection,
    }))
}

/// Publishes `document.saved` in `conn`'s transaction.
pub async fn saved(
    conn: &mut PgConnection,
    publisher: &bus::Publisher,
    config: &Config,
    t: &Template,
    d: &Saved<'_>,
) -> Result<(), bus::Error> {
    let payload = saved_payload(conn, config, t, d).await?;
    publisher
        .publish(
            conn,
            bus::Message::new(SAVED, payload).key(d.id.to_string()),
        )
        .await?;
    Ok(())
}

/// Publishes `document.deleted` in `conn`'s transaction.
pub async fn deleted(
    conn: &mut PgConnection,
    publisher: &bus::Publisher,
    t: &Template,
    id: Uuid,
    owner: Uuid,
) -> Result<(), bus::Error> {
    publisher
        .publish(
            conn,
            bus::Message::new(
                DELETED,
                json!({ "document_id": id, "template": t.id, "space": t.space, "owner_id": owner }),
            )
            .key(id.to_string()),
        )
        .await?;
    Ok(())
}
