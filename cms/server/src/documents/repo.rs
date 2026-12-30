//! Documents, their revisions and the pictures they use (migration 0002). SQL only.

use serde_json::{Map, Value};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

/// A document as stored.
#[derive(Debug, Clone)]
pub struct Doc {
    pub id: Uuid,
    pub template: String,
    pub space: String,
    /// `None`: an editor document (`create = "editor"`), owned by nobody.
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    /// Its name in the app that uses it (`message:platform.invitation`), unique per template.
    pub external_ref: Option<String>,
    pub data: Map<String, Value>,
    pub version: i32,
    pub hidden_at: Option<OffsetDateTime>,
    pub hidden_reason: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

struct DocRow {
    id: Uuid,
    template: String,
    space: String,
    owner_id: Option<Uuid>,
    owner_name: Option<String>,
    external_ref: Option<String>,
    data: Value,
    version: i32,
    hidden_at: Option<OffsetDateTime>,
    hidden_reason: Option<String>,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

impl From<DocRow> for Doc {
    fn from(r: DocRow) -> Self {
        Self {
            id: r.id,
            template: r.template,
            space: r.space,
            owner_id: r.owner_id,
            owner_name: r.owner_name,
            external_ref: r.external_ref,
            data: match r.data {
                Value::Object(m) => m,
                _ => Map::new(),
            },
            version: r.version,
            hidden_at: r.hidden_at,
            hidden_reason: r.hidden_reason,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

pub async fn get(db: &PgPool, id: Uuid) -> Result<Option<Doc>, sqlx::Error> {
    let r = sqlx::query_as!(
        DocRow,
        r#"SELECT d.id, d.template, d.space, d.owner_id AS "owner_id?", u.name AS "owner_name?",
                  d.external_ref, d.data,
                  d.version, d.hidden_at, d.hidden_reason, d.created_at, d.updated_at
           FROM documents d LEFT JOIN people u ON u.id = d.owner_id
           WHERE d.id = $1"#,
        id
    )
    .fetch_optional(db)
    .await?;
    Ok(r.map(Doc::from))
}

/// The document locked for an update, in `conn`'s transaction.
pub async fn lock(conn: &mut PgConnection, id: Uuid) -> Result<Option<Doc>, sqlx::Error> {
    let r = sqlx::query_as!(
        DocRow,
        r#"SELECT d.id, d.template, d.space, d.owner_id AS "owner_id?", u.name AS "owner_name?",
                  d.external_ref, d.data,
                  d.version, d.hidden_at, d.hidden_reason, d.created_at, d.updated_at
           FROM documents d LEFT JOIN people u ON u.id = d.owner_id
           WHERE d.id = $1
           FOR UPDATE OF d"#,
        id
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(r.map(Doc::from))
}

pub async fn insert(
    conn: &mut PgConnection,
    id: Uuid,
    template: &str,
    space: &str,
    owner: Option<Uuid>,
    external_ref: Option<&str>,
    data: &Map<String, Value>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO documents (id, template, space, owner_id, external_ref, data)
         VALUES ($1, $2, $3, $4, $5, $6)",
        id,
        template,
        space,
        owner,
        external_ref,
        Value::Object(data.clone())
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Keeps the current version as a revision and stores `data` as the next one. Returns the new version.
pub async fn update(
    conn: &mut PgConnection,
    doc: &Doc,
    data: &Map<String, Value>,
    saved_by: Option<Uuid>,
    revisions_kept: i64,
) -> Result<i32, sqlx::Error> {
    sqlx::query!(
        "INSERT INTO document_revisions (document_id, version, data, saved_by)
         VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
        doc.id,
        doc.version,
        Value::Object(doc.data.clone()),
        saved_by
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "DELETE FROM document_revisions WHERE document_id = $1 AND version <= $2",
        doc.id,
        i32::try_from(i64::from(doc.version) - revisions_kept).unwrap_or(0)
    )
    .execute(&mut *conn)
    .await?;
    let v = sqlx::query_scalar!(
        "UPDATE documents SET data = $2, version = version + 1, updated_at = now()
         WHERE id = $1 RETURNING version",
        doc.id,
        Value::Object(data.clone())
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(v)
}

/// Everything somebody owns.
pub async fn ids_of(conn: &mut PgConnection, owner: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT id FROM documents WHERE owner_id = $1 ORDER BY id",
        owner
    )
    .fetch_all(conn)
    .await
}

pub async fn delete(conn: &mut PgConnection, id: Uuid) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!("DELETE FROM documents WHERE id = $1", id)
        .execute(&mut *conn)
        .await?
        .rows_affected()
        == 1)
}

/// Records which pictures the live version uses.
pub async fn set_images(
    conn: &mut PgConnection,
    id: Uuid,
    images: &[Uuid],
) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM document_images WHERE document_id = $1", id)
        .execute(&mut *conn)
        .await?;
    sqlx::query!(
        "INSERT INTO document_images (document_id, image_id)
         SELECT $1, i FROM unnest($2::uuid[]) AS i ON CONFLICT DO NOTHING",
        id,
        images
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Hides (`Some(reason)`) or unhides a document.
pub async fn set_hidden(
    conn: &mut PgConnection,
    id: Uuid,
    reason: Option<&str>,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "UPDATE documents
         SET hidden_at = CASE WHEN $2::text IS NULL THEN NULL ELSE now() END, hidden_reason = $2
         WHERE id = $1",
        id,
        reason
    )
    .execute(&mut *conn)
    .await?
    .rows_affected()
        == 1)
}

/// The document of `template` named `external_ref`, if any.
pub async fn by_ref(
    db: &PgPool,
    template: &str,
    external_ref: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT id FROM documents WHERE template = $1 AND external_ref = $2",
        template,
        external_ref
    )
    .fetch_optional(db)
    .await
}

pub async fn count_owned(db: &PgPool, owner: Uuid, template: &str) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM documents WHERE owner_id = $1 AND template = $2"#,
        owner,
        template
    )
    .fetch_one(db)
    .await
}

/// A person's documents of a template, newest first.
pub async fn list_owned(
    db: &PgPool,
    owner: Uuid,
    template: &str,
    limit: i64,
    offset: i64,
) -> Result<Vec<Doc>, sqlx::Error> {
    let rows = sqlx::query_as!(
        DocRow,
        r#"SELECT d.id, d.template, d.space, d.owner_id AS "owner_id?", u.name AS "owner_name?",
                  d.external_ref, d.data,
                  d.version, d.hidden_at, d.hidden_reason, d.created_at, d.updated_at
           FROM documents d LEFT JOIN people u ON u.id = d.owner_id
           WHERE d.owner_id = $1 AND d.template = $2
           ORDER BY d.updated_at DESC, d.id
           LIMIT $3 OFFSET $4"#,
        owner,
        template,
        limit,
        offset
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Doc::from).collect())
}

/// Every document, newest first (admin), optionally of one template.
pub async fn list_all(
    db: &PgPool,
    template: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<Vec<Doc>, sqlx::Error> {
    let rows = sqlx::query_as!(
        DocRow,
        r#"SELECT d.id, d.template, d.space, d.owner_id AS "owner_id?", u.name AS "owner_name?",
                  d.external_ref, d.data,
                  d.version, d.hidden_at, d.hidden_reason, d.created_at, d.updated_at
           FROM documents d LEFT JOIN people u ON u.id = d.owner_id
           WHERE $1::text IS NULL OR d.template = $1
           ORDER BY d.updated_at DESC, d.id
           LIMIT $2 OFFSET $3"#,
        template,
        limit,
        offset
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Doc::from).collect())
}

/// A picture as documents see it.
#[derive(Debug, Clone)]
pub struct ImageRow {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub shape: String,
    pub status: String,
    pub failure_reason: Option<String>,
    pub accent_color: Option<String>,
    pub master_sha256: Option<String>,
    pub withdrawn_at: Option<OffsetDateTime>,
}

pub async fn images<'e>(
    db: impl sqlx::PgExecutor<'e>,
    ids: &[Uuid],
) -> Result<Vec<ImageRow>, sqlx::Error> {
    sqlx::query_as!(
        ImageRow,
        "SELECT id, owner_id, shape, status, failure_reason, accent_color, master_sha256, withdrawn_at
         FROM images WHERE id = ANY($1)",
        ids
    )
    .fetch_all(db)
    .await
}

/// Documents whose live version uses `image`.
pub async fn documents_using<'e>(
    db: impl sqlx::PgExecutor<'e>,
    image: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT document_id FROM document_images WHERE image_id = $1 ORDER BY document_id",
        image
    )
    .fetch_all(db)
    .await
}

/// Writes an audit entry.
pub async fn audit(
    conn: &mut PgConnection,
    user: Option<Uuid>,
    action: &str,
    document: Uuid,
    summary: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO audit_log (id, user_id, action, document_id, summary) VALUES ($1, $2, $3, $4, $5)",
        Uuid::now_v7(),
        user,
        action,
        document,
        summary
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}
