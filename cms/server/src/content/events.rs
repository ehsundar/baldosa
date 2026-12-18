//! Page events on the CMS's bus (cms/docs/cms.md §8, ADR-0029): every admin change of a page is published
//! in the transaction that makes it, keyed by the page id. Nothing subscribes yet; they are history
//! (the admin site's Bus section) and the hook for later consumers. Documents publish their own
//! (`crate::documents::events`).
//!
//! | Topic | Payload |
//! |---|---|
//! | `page.created`, `page.updated`, `page.published`, `page.unpublished`, `page.deleted` | `page_id`, `space`, `path`, `kind`, `title`, `by`, `revision` (published only) |
//!
//! Block edits and revision restores are `page.updated`.

use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

pub const CREATED: &str = "cms.page.created";
pub const UPDATED: &str = "cms.page.updated";
pub const PUBLISHED: &str = "cms.page.published";
pub const UNPUBLISHED: &str = "cms.page.unpublished";
pub const DELETED: &str = "cms.page.deleted";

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
    let mut payload = json!({
        "page_id": page.id,
        "space": page.space,
        "path": page.path,
        "kind": page.kind,
        "title": page.title,
        "by": by,
    });
    if let (Some(n), Some(o)) = (revision, payload.as_object_mut()) {
        o.insert("revision".into(), n.into());
    }
    publisher
        .publish(
            conn,
            bus::Message::new(topic, payload).key(page.id.to_string()),
        )
        .await?;
    Ok(())
}
