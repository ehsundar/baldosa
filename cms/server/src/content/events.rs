//! Page events on the CMS's bus (cms/docs/cms.md §8, ADR-0029): every admin change of a page is published
//! in the transaction that makes it, keyed by the page id. Nothing subscribes yet; they are history
//! (the admin site's Bus section) and the hook for later consumers. Documents publish their own
//! (`crate::documents::events`).
//!
//! | Topic | Payload |
//! |---|---|
//! | `page.created`, `page.updated`, `page.published`, `page.unpublished`, `page.deleted` | `page_id`, `space`, `path`, `kind`, `title`, `by`, `revision` (published only); `visibility` when it changed or a person was removed |
//! | `page.shared` | the above, `url`, `published`, `user_id`, `email` (the person), `shared_by`, `shared_by_name` |
//!
//! Block edits, revision restores, visibility changes and removing a person are `page.updated`;
//! adding a person is `page.shared` (cms/docs/shared-pages-and-print.md §1.5), for an app (Messaging)
//! to tell them.

use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

pub const CREATED: &str = "cms.page.created";
pub const UPDATED: &str = "cms.page.updated";
pub const PUBLISHED: &str = "cms.page.published";
pub const UNPUBLISHED: &str = "cms.page.unpublished";
pub const DELETED: &str = "cms.page.deleted";
pub const SHARED: &str = "cms.page.shared";

/// What a page event says about the page.
pub struct PageFacts<'a> {
    pub id: Uuid,
    pub space: &'a str,
    pub path: &'a str,
    pub kind: &'a str,
    pub title: &'a str,
}

/// Publishes `topic` about `page`, done by `by`, in `conn`'s transaction.
pub async fn publish(
    conn: &mut PgConnection,
    publisher: &bus::Publisher,
    topic: &str,
    page: &PageFacts<'_>,
    by: Uuid,
    revision: Option<i32>,
) -> Result<(), bus::Error> {
    publish_with(
        conn,
        publisher,
        topic,
        page,
        by,
        revision,
        serde_json::Map::new(),
    )
    .await
}

/// [`publish`] with more fields in the payload.
pub async fn publish_with(
    conn: &mut PgConnection,
    publisher: &bus::Publisher,
    topic: &str,
    page: &PageFacts<'_>,
    by: Uuid,
    revision: Option<i32>,
    extra: serde_json::Map<String, serde_json::Value>,
) -> Result<(), bus::Error> {
    let mut payload = json!({
        "page_id": page.id,
        "space": page.space,
        "path": page.path,
        "kind": page.kind,
        "title": page.title,
        "by": by,
    });
    if let Some(o) = payload.as_object_mut() {
        if let Some(n) = revision {
            o.insert("revision".into(), n.into());
        }
        o.extend(extra);
    }
    publisher
        .publish(
            conn,
            bus::Message::new(topic, payload).key(page.id.to_string()),
        )
        .await?;
    Ok(())
}
