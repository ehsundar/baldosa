//! Content in SQL (ADR-0009): hand-written queries, bound parameters only.
//!
//! Draft writes name the `version` they saw and bump it; `None` from a write means the page changed
//! meanwhile (or is gone), which the caller answers as stale.

use sqlx::{PgConnection, PgPool, types::Json};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{Block, Layout, Space};

pub async fn space(db: &PgPool, id: &str) -> Result<Option<Space>, sqlx::Error> {
    sqlx::query_as!(
        Space,
        "SELECT id, name, description, base_path, mounted FROM spaces WHERE id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

/// A space with its page counts (admin home).
pub struct SpaceCount {
    pub id: String,
    pub name: String,
    pub description: String,
    pub pages: i64,
    pub published: i64,
}

pub async fn spaces(db: &PgPool) -> Result<Vec<SpaceCount>, sqlx::Error> {
    sqlx::query_as!(
        SpaceCount,
        r#"SELECT s.id, s.name, s.description,
                  count(p.id) AS "pages!",
                  count(p.published_revision_id) AS "published!"
             FROM spaces s LEFT JOIN pages p ON p.space_id = s.id
            GROUP BY s.id ORDER BY s.created_at, s.id"#
    )
    .fetch_all(db)
    .await
}

/// What readers see of a page: its published revision.
pub struct Published {
    pub page_id: Uuid,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub blocks: Json<Vec<Block>>,
    pub layout: Json<Layout>,
    pub first_published_at: Option<OffsetDateTime>,
    pub published_at: OffsetDateTime,
    /// `public` or `restricted` ([`super::Visibility`]).
    pub visibility: String,
}

pub async fn published(
    db: &PgPool,
    space: &str,
    path: &str,
) -> Result<Option<Published>, sqlx::Error> {
    sqlx::query_as!(
        Published,
        r#"SELECT p.id AS page_id, r.kind, r.title, r.summary,
                  r.blocks AS "blocks: Json<Vec<Block>>", r.layout AS "layout: Json<Layout>",
                  p.first_published_at, r.published_at, p.visibility
             FROM pages p JOIN page_revisions r ON r.id = p.published_revision_id
            WHERE p.space_id = $1 AND p.path = $2"#,
        space,
        path
    )
    .fetch_optional(db)
    .await
}

/// The published blocks of these fragments of a space, by path.
pub async fn published_fragments(
    db: &PgPool,
    space: &str,
    paths: &[String],
) -> Result<Vec<(String, Vec<Block>)>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT p.path, r.blocks AS "blocks: Json<Vec<Block>>"
             FROM pages p JOIN page_revisions r ON r.id = p.published_revision_id
            WHERE p.space_id = $1 AND p.path = ANY($2) AND r.kind = 'fragment'"#,
        space,
        paths
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.path, r.blocks.0)).collect())
}

/// A post on the blog.
pub struct PostSummary {
    pub path: String,
    pub title: String,
    pub summary: String,
    pub first_published_at: Option<OffsetDateTime>,
}

/// Whether `page` is shared with `user`.
pub async fn is_shared(db: &PgPool, page: Uuid, user: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM page_shares WHERE page_id = $1 AND user_id = $2) AS "shared!""#,
        page,
        user
    )
    .fetch_one(db)
    .await
}

/// Published public posts of a space, newest first; one more than `limit` tells there is a next page.
pub async fn posts(
    db: &PgPool,
    space: &str,
    limit: i64,
    offset: i64,
) -> Result<Vec<PostSummary>, sqlx::Error> {
    sqlx::query_as!(
        PostSummary,
        r#"SELECT p.path, r.title, r.summary, p.first_published_at
             FROM pages p JOIN page_revisions r ON r.id = p.published_revision_id
            WHERE p.space_id = $1 AND r.kind = 'post' AND p.visibility = 'public'
            ORDER BY p.first_published_at DESC NULLS LAST, p.id DESC
            LIMIT $2 OFFSET $3"#,
        space,
        limit,
        offset
    )
    .fetch_all(db)
    .await
}

// --- Admin ---------------------------------------------------------------------------------------

/// A page's draft and publishing state.
pub struct Page {
    pub id: Uuid,
    pub space_id: String,
    pub path: String,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub blocks: Json<Vec<Block>>,
    pub layout: Json<Layout>,
    pub version: i32,
    pub published_revision_id: Option<Uuid>,
    pub published_version: Option<i32>,
    pub published_number: Option<i32>,
    pub revisions: i64,
    pub updated_at: OffsetDateTime,
    pub updated_by_email: Option<String>,
    pub visibility: String,
    /// People it is shared with.
    pub shares: i64,
}

impl Page {
    pub fn is_published(&self) -> bool {
        self.published_revision_id.is_some()
    }

    /// The draft differs from what readers see (or nothing is published).
    pub fn has_changes(&self) -> bool {
        self.published_version != Some(self.version)
    }
}

pub async fn page(db: &PgPool, id: Uuid) -> Result<Option<Page>, sqlx::Error> {
    // Sub-selects, not LEFT JOINs: sqlx reads from Postgres's plan which side of an outer join may be null,
    // so whether this compiles would depend on what the dev database holds.
    sqlx::query_as!(
        Page,
        r#"SELECT p.id, p.space_id, p.path, p.kind, p.title, p.summary,
                  p.blocks AS "blocks: Json<Vec<Block>>", p.layout AS "layout: Json<Layout>",
                  p.version,
                  p.published_revision_id, p.published_version,
                  (SELECT r.number FROM page_revisions r WHERE r.id = p.published_revision_id)
                      AS "published_number",
                  (SELECT count(*) FROM page_revisions x WHERE x.page_id = p.id) AS "revisions!",
                  p.updated_at,
                  (SELECT u.email FROM people u WHERE u.id = p.updated_by) AS "updated_by_email",
                  p.visibility,
                  (SELECT count(*) FROM page_shares s WHERE s.page_id = p.id) AS "shares!"
             FROM pages p
            WHERE p.id = $1"#,
        id
    )
    .fetch_optional(db)
    .await
}

/// A page in a space's list.
pub struct PageListItem {
    pub id: Uuid,
    pub path: String,
    pub kind: String,
    pub title: String,
    pub version: i32,
    pub published_version: Option<i32>,
    pub updated_at: OffsetDateTime,
    pub visibility: String,
}

pub async fn pages_in_space(
    db: &PgPool,
    space: &str,
    limit: i64,
) -> Result<Vec<PageListItem>, sqlx::Error> {
    sqlx::query_as!(
        PageListItem,
        r#"SELECT id, path, kind, title, version,
                  CASE WHEN published_revision_id IS NULL THEN NULL ELSE published_version END
                      AS "published_version?",
                  updated_at, visibility
             FROM pages WHERE space_id = $1
            ORDER BY kind, path LIMIT $2"#,
        space,
        limit
    )
    .fetch_all(db)
    .await
}

pub async fn path_taken(
    c: &mut PgConnection,
    space: &str,
    path: &str,
    except: Option<Uuid>,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM pages WHERE space_id = $1 AND path = $2
                            AND id IS DISTINCT FROM $3) AS "taken!""#,
        space,
        path,
        except
    )
    .fetch_one(&mut *c)
    .await
}

pub struct NewPage<'a> {
    pub space: &'a str,
    pub path: &'a str,
    pub kind: &'a str,
    pub title: &'a str,
    pub summary: &'a str,
    pub blocks: &'a [Block],
    pub by: Option<Uuid>,
}

pub async fn create_page(c: &mut PgConnection, p: &NewPage<'_>) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO pages (id, space_id, path, kind, title, summary, blocks, created_by, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8)",
        id,
        p.space,
        p.path,
        p.kind,
        p.title,
        p.summary,
        Json(p.blocks) as _,
        p.by
    )
    .execute(&mut *c)
    .await?;
    Ok(id)
}

/// Locks a page for a write; its space, path, version and blocks.
pub struct Locked {
    pub space_id: String,
    pub path: String,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub version: i32,
    pub blocks: Json<Vec<Block>>,
    pub layout: Json<Layout>,
    pub published_revision_id: Option<Uuid>,
    /// The draft version readers see.
    pub published_version: Option<i32>,
    pub visibility: String,
}

pub async fn lock(c: &mut PgConnection, id: Uuid) -> Result<Option<Locked>, sqlx::Error> {
    sqlx::query_as!(
        Locked,
        r#"SELECT space_id, path, kind, title, summary, version,
                  blocks AS "blocks: Json<Vec<Block>>", layout AS "layout: Json<Layout>",
                  published_revision_id, published_version, visibility
             FROM pages WHERE id = $1 FOR UPDATE"#,
        id
    )
    .fetch_optional(&mut *c)
    .await
}

pub struct Meta<'a> {
    pub path: &'a str,
    pub kind: &'a str,
    pub title: &'a str,
    pub summary: &'a str,
    pub layout: &'a Layout,
}

/// Writes the draft's details and blocks; the new version.
pub async fn write_draft(
    c: &mut PgConnection,
    id: Uuid,
    version: i32,
    meta: &Meta<'_>,
    blocks: &[Block],
    by: Uuid,
) -> Result<Option<i32>, sqlx::Error> {
    sqlx::query_scalar!(
        "UPDATE pages SET path = $3, kind = $4, title = $5, summary = $6, blocks = $7,
                layout = $9, version = version + 1, updated_by = $8, updated_at = now()
          WHERE id = $1 AND version = $2
          RETURNING version",
        id,
        version,
        meta.path,
        meta.kind,
        meta.title,
        meta.summary,
        Json(blocks) as _,
        by,
        Json(meta.layout) as _
    )
    .fetch_optional(&mut *c)
    .await
}

/// Publishes the draft at `version` as a new revision; its number.
pub async fn publish(
    c: &mut PgConnection,
    id: Uuid,
    version: i32,
    by: Option<Uuid>,
) -> Result<Option<i32>, sqlx::Error> {
    let revision = Uuid::now_v7();
    let number = sqlx::query_scalar!(
        r#"INSERT INTO page_revisions
                  (id, page_id, number, kind, title, summary, blocks, layout, published_by)
           SELECT $3, p.id,
                  COALESCE((SELECT max(number) FROM page_revisions WHERE page_id = p.id), 0) + 1,
                  p.kind, p.title, p.summary, p.blocks, p.layout, $4
             FROM pages p WHERE p.id = $1 AND p.version = $2
           RETURNING number"#,
        id,
        version,
        revision,
        by
    )
    .fetch_optional(&mut *c)
    .await?;
    if number.is_some() {
        sqlx::query!(
            "UPDATE pages SET published_revision_id = $2, published_version = version,
                    first_published_at = COALESCE(first_published_at, now())
              WHERE id = $1",
            id,
            revision
        )
        .execute(&mut *c)
        .await?;
    }
    Ok(number)
}

pub async fn unpublish(c: &mut PgConnection, id: Uuid) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "UPDATE pages SET published_revision_id = NULL, published_version = NULL
          WHERE id = $1 AND published_revision_id IS NOT NULL",
        id
    )
    .execute(&mut *c)
    .await?
    .rows_affected()
        == 1)
}

pub async fn delete(c: &mut PgConnection, id: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query!(
        "UPDATE pages SET published_revision_id = NULL WHERE id = $1",
        id
    )
    .execute(&mut *c)
    .await?;
    Ok(sqlx::query!("DELETE FROM pages WHERE id = $1", id)
        .execute(&mut *c)
        .await?
        .rows_affected()
        == 1)
}

/// Sets who may read the page (live: no new version, no publish). `false` when it was already so.
pub async fn set_visibility(
    c: &mut PgConnection,
    id: Uuid,
    visibility: &str,
    by: Uuid,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "UPDATE pages SET visibility = $2, updated_by = $3, updated_at = now()
          WHERE id = $1 AND visibility <> $2",
        id,
        visibility,
        by
    )
    .execute(&mut *c)
    .await?
    .rows_affected()
        == 1)
}

/// A person a page is shared with (admin).
pub struct Share {
    pub user_id: Uuid,
    pub email: String,
    pub added_at: OffsetDateTime,
    pub added_by_email: Option<String>,
}

pub async fn shares(db: &PgPool, page: Uuid, limit: i64) -> Result<Vec<Share>, sqlx::Error> {
    sqlx::query_as!(
        Share,
        r#"SELECT s.user_id, s.email, s.added_at, u.email AS "added_by_email?"
             FROM page_shares s LEFT JOIN people u ON u.id = s.added_by
            WHERE s.page_id = $1 ORDER BY s.email, s.user_id LIMIT $2"#,
        page,
        limit
    )
    .fetch_all(db)
    .await
}

pub async fn share_count(c: &mut PgConnection, page: Uuid) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM page_shares WHERE page_id = $1"#,
        page
    )
    .fetch_one(&mut *c)
    .await
}

/// Shares the page with the person; `false` when it already was.
pub async fn add_share(
    c: &mut PgConnection,
    page: Uuid,
    user: Uuid,
    email: &str,
    by: Uuid,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "INSERT INTO page_shares (page_id, user_id, email, added_by) VALUES ($1, $2, $3, $4)
         ON CONFLICT (page_id, user_id) DO NOTHING",
        page,
        user,
        email,
        by
    )
    .execute(&mut *c)
    .await?
    .rows_affected()
        == 1)
}

/// Stops sharing the page with the person; their email, or `None` when it was not shared with them.
pub async fn remove_share(
    c: &mut PgConnection,
    page: Uuid,
    user: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar!(
        "DELETE FROM page_shares WHERE page_id = $1 AND user_id = $2 RETURNING email",
        page,
        user
    )
    .fetch_optional(&mut *c)
    .await
}

/// Forgets a person identity erased (`identity.user.erased`): how many shares went.
pub async fn erase_shares_of(c: &mut PgConnection, user: Uuid) -> Result<u64, sqlx::Error> {
    Ok(
        sqlx::query!("DELETE FROM page_shares WHERE user_id = $1", user)
            .execute(&mut *c)
            .await?
            .rows_affected(),
    )
}

/// A published revision.
pub struct Revision {
    pub id: Uuid,
    pub page_id: Uuid,
    pub number: i32,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub blocks: Json<Vec<Block>>,
    pub layout: Json<Layout>,
    pub published_at: OffsetDateTime,
    pub published_by_email: Option<String>,
    pub live: bool,
}

pub async fn revisions(db: &PgPool, page: Uuid, limit: i64) -> Result<Vec<Revision>, sqlx::Error> {
    sqlx::query_as!(
        Revision,
        r#"SELECT r.id, r.page_id, r.number, r.kind, r.title, r.summary,
                  r.blocks AS "blocks: Json<Vec<Block>>", r.layout AS "layout: Json<Layout>",
                  r.published_at,
                  (SELECT u.email FROM people u WHERE u.id = r.published_by) AS "published_by_email",
                  (p.published_revision_id IS NOT DISTINCT FROM r.id) AS "live!"
             FROM page_revisions r JOIN pages p ON p.id = r.page_id
            WHERE r.page_id = $1 ORDER BY r.number DESC LIMIT $2"#,
        page,
        limit
    )
    .fetch_all(db)
    .await
}

pub async fn revision(db: &PgPool, id: Uuid) -> Result<Option<Revision>, sqlx::Error> {
    sqlx::query_as!(
        Revision,
        r#"SELECT r.id, r.page_id, r.number, r.kind, r.title, r.summary,
                  r.blocks AS "blocks: Json<Vec<Block>>", r.layout AS "layout: Json<Layout>",
                  r.published_at,
                  (SELECT u.email FROM people u WHERE u.id = r.published_by) AS "published_by_email",
                  (p.published_revision_id IS NOT DISTINCT FROM r.id) AS "live!"
             FROM page_revisions r JOIN pages p ON p.id = r.page_id
            WHERE r.id = $1"#,
        id
    )
    .fetch_optional(db)
    .await
}

pub async fn audit(
    c: &mut PgConnection,
    user: Option<Uuid>,
    action: &str,
    page: Option<Uuid>,
    summary: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO audit_log (id, user_id, action, page_id, summary) VALUES ($1, $2, $3, $4, $5)",
        Uuid::now_v7(),
        user,
        action,
        page,
        summary
    )
    .execute(&mut *c)
    .await?;
    Ok(())
}

/// Like [`audit`], but one person's entries for the same `action` on a page within `session_secs` are one,
/// moved to now: the page editor saves every few seconds.
pub async fn audit_session(
    c: &mut PgConnection,
    user: Uuid,
    action: &str,
    page: Uuid,
    summary: &str,
    session_secs: i64,
) -> Result<(), sqlx::Error> {
    let joined = sqlx::query!(
        "UPDATE audit_log SET at = now(), summary = $4
          WHERE id = (SELECT id FROM audit_log WHERE page_id = $3 ORDER BY at DESC, id DESC LIMIT 1)
            AND user_id = $1 AND action = $2 AND at > now() - make_interval(secs => $5::bigint)",
        user,
        action,
        page,
        summary,
        session_secs
    )
    .execute(&mut *c)
    .await?
    .rows_affected();
    if joined == 0 {
        audit(c, Some(user), action, Some(page), summary).await?;
    }
    Ok(())
}

pub struct AuditEntry {
    pub summary: String,
    pub email: Option<String>,
    pub page_id: Option<Uuid>,
    pub at: OffsetDateTime,
}

pub async fn recent_audit(db: &PgPool, limit: i64) -> Result<Vec<AuditEntry>, sqlx::Error> {
    sqlx::query_as!(
        AuditEntry,
        r#"SELECT a.summary, u.email AS "email?", a.page_id, a.at
             FROM audit_log a LEFT JOIN people u ON u.id = a.user_id
            ORDER BY a.at DESC, a.id DESC LIMIT $1"#,
        limit
    )
    .fetch_all(db)
    .await
}
