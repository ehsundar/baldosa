//! Catalogue tables: plans, products and their immutable revisions. Saving a product's JSON validates it,
//! asks each app to describe its grants (outside the transaction) and writes a new revision unless the
//! JSON is unchanged. Nothing is ever deleted; archiving hides a product.

use serde_json::json;
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{FieldError, Price, Validated, err, is_slug, validate};
use crate::{
    audit,
    config::{Config, STORE_GRANT_PREFIX},
    subscribers::{self, CallError, Display, Grant, Registry, owner},
};

/// A plan: a page of products.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub cms_fragment: Option<String>,
    pub position: i32,
    pub visible: bool,
}

/// Plans in display order (hidden ones only when `all`).
pub async fn plans(db: impl PgExecutor<'_>, all: bool) -> Result<Vec<Plan>, sqlx::Error> {
    sqlx::query_as!(
        Plan,
        "SELECT id, slug, name, description, cms_fragment, position, visible FROM plans
          WHERE visible OR $1 ORDER BY position, name",
        all
    )
    .fetch_all(db)
    .await
}

pub async fn plan(db: impl PgExecutor<'_>, slug: &str) -> Result<Option<Plan>, sqlx::Error> {
    sqlx::query_as!(
        Plan,
        "SELECT id, slug, name, description, cms_fragment, position, visible FROM plans WHERE slug = $1",
        slug
    )
    .fetch_optional(db)
    .await
}

/// What an admin writes for a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanInput {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub cms_fragment: Option<String>,
    pub position: i32,
    pub visible: bool,
}

/// Checks a plan.
pub fn check_plan(p: &PlanInput, config: &Config) -> Vec<FieldError> {
    let l = &config.limits.shop;
    let mut e = Vec::new();
    if !is_slug(&p.slug, l.slug_chars) {
        e.push(err(
            "slug",
            "Lower-case letters and digits in groups joined by -.",
        ));
    }
    if p.name.trim().is_empty() || p.name.chars().count() > l.name_chars {
        e.push(err("name", format!("1 to {} characters.", l.name_chars)));
    }
    if p.description.chars().count() > l.description_chars {
        e.push(err(
            "description",
            format!("Up to {} characters.", l.description_chars),
        ));
    }
    if let Some(f) = &p.cms_fragment
        && !is_slug(f, l.slug_chars)
    {
        e.push(err(
            "cms_fragment",
            "The name of a CMS fragment, like tiles-passes.",
        ));
    }
    e
}

/// Creates or updates the plan with `p.slug` (audited); returns its id.
pub async fn save_plan(
    conn: &mut PgConnection,
    actor: Option<Uuid>,
    p: &PlanInput,
) -> Result<Uuid, sqlx::Error> {
    let id = sqlx::query_scalar!(
        "INSERT INTO plans (id, slug, name, description, cms_fragment, position, visible)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (slug) DO UPDATE SET name = EXCLUDED.name, description = EXCLUDED.description,
             cms_fragment = EXCLUDED.cms_fragment, position = EXCLUDED.position,
             visible = EXCLUDED.visible, updated_at = now()
         RETURNING id",
        Uuid::now_v7(),
        p.slug,
        p.name.trim(),
        p.description.trim(),
        p.cms_fragment,
        p.position,
        p.visible
    )
    .fetch_one(&mut *conn)
    .await?;
    audit::record(
        conn,
        actor,
        "plan.save",
        json!({ "plan_id": id, "slug": p.slug, "name": p.name }),
    )
    .await?;
    Ok(id)
}

/// A product with its current revision.
#[derive(Debug, Clone, PartialEq)]
pub struct Product {
    pub id: Uuid,
    pub sku: String,
    pub plan_id: Uuid,
    pub plan_slug: String,
    pub plan_name: String,
    /// The plan is on show. A hidden plan's products cannot be bought either.
    pub plan_visible: bool,
    pub archived: bool,
    pub position: i32,
    pub revision: Revision,
}

/// An immutable revision.
#[derive(Debug, Clone, PartialEq)]
pub struct Revision {
    pub id: Uuid,
    pub n: i32,
    pub name: String,
    pub description: String,
    pub prices: Vec<Price>,
    pub grants: Vec<Grant>,
    pub displays: Vec<Display>,
    pub max_per_user: Option<i32>,
    pub starts_at: Option<OffsetDateTime>,
    pub ends_at: Option<OffsetDateTime>,
    pub source: String,
    pub created_at: OffsetDateTime,
}

impl Revision {
    /// The price in `currency`, if listed.
    pub fn price(&self, currency: &str) -> Option<i64> {
        self.prices
            .iter()
            .find(|p| p.currency == currency)
            .map(|p| p.amount)
    }

    /// Whether the active window (if any) contains `now`.
    pub fn on_sale_at(&self, now: OffsetDateTime) -> bool {
        self.starts_at.is_none_or(|s| s <= now) && self.ends_at.is_none_or(|e| now < e)
    }
}

fn parse<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> Result<T, sqlx::Error> {
    serde_json::from_value(v).map_err(|e| sqlx::Error::Decode(Box::new(e)))
}

macro_rules! product_from_row {
    ($r:expr) => {{
        let r = $r;
        Product {
            id: r.id,
            sku: r.sku,
            plan_id: r.plan_id,
            plan_slug: r.plan_slug,
            plan_name: r.plan_name,
            plan_visible: r.plan_visible,
            archived: r.archived_at.is_some(),
            position: r.position,
            revision: Revision {
                id: r.revision_id,
                n: r.n,
                name: r.name,
                description: r.description,
                prices: parse(r.prices)?,
                grants: parse(r.grants)?,
                displays: parse(r.displays)?,
                max_per_user: r.max_per_user,
                starts_at: r.starts_at,
                ends_at: r.ends_at,
                source: r.source,
                created_at: r.revision_created_at,
            },
        }
    }};
}

/// The products of `plan` (archived ones only when `all`), in display order.
pub async fn products_of_plan(
    db: &PgPool,
    plan: Uuid,
    all: bool,
) -> Result<Vec<Product>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT p.id, p.sku, p.plan_id, pl.slug AS plan_slug, pl.name AS plan_name,
                  pl.visible AS plan_visible, p.archived_at,
                  p.position, r.id AS revision_id, r.n, r.name, r.description, r.prices, r.grants,
                  r.displays, r.max_per_user, r.starts_at, r.ends_at, r.source,
                  r.created_at AS revision_created_at
             FROM products p
             JOIN plans pl ON pl.id = p.plan_id
             JOIN product_revisions r ON r.id = p.current_revision_id
            WHERE p.plan_id = $1 AND (p.archived_at IS NULL OR $2)
            ORDER BY p.position, r.name"#,
        plan,
        all
    )
    .fetch_all(db)
    .await?;
    rows.into_iter().map(|r| Ok(product_from_row!(r))).collect()
}

/// Every product (archived ones only when `all`), by plan.
pub async fn all_products(db: &PgPool, all: bool, limit: i64) -> Result<Vec<Product>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT p.id, p.sku, p.plan_id, pl.slug AS plan_slug, pl.name AS plan_name,
                  pl.visible AS plan_visible, p.archived_at,
                  p.position, r.id AS revision_id, r.n, r.name, r.description, r.prices, r.grants,
                  r.displays, r.max_per_user, r.starts_at, r.ends_at, r.source,
                  r.created_at AS revision_created_at
             FROM products p
             JOIN plans pl ON pl.id = p.plan_id
             JOIN product_revisions r ON r.id = p.current_revision_id
            WHERE p.archived_at IS NULL OR $1
            ORDER BY pl.position, pl.name, p.position, r.name
            LIMIT $2"#,
        all,
        limit
    )
    .fetch_all(db)
    .await?;
    rows.into_iter().map(|r| Ok(product_from_row!(r))).collect()
}

pub async fn product(db: impl PgExecutor<'_>, sku: &str) -> Result<Option<Product>, sqlx::Error> {
    let row = sqlx::query!(
        r#"SELECT p.id, p.sku, p.plan_id, pl.slug AS plan_slug, pl.name AS plan_name,
                  pl.visible AS plan_visible, p.archived_at,
                  p.position, r.id AS revision_id, r.n, r.name, r.description, r.prices, r.grants,
                  r.displays, r.max_per_user, r.starts_at, r.ends_at, r.source,
                  r.created_at AS revision_created_at
             FROM products p
             JOIN plans pl ON pl.id = p.plan_id
             JOIN product_revisions r ON r.id = p.current_revision_id
            WHERE p.sku = $1"#,
        sku
    )
    .fetch_optional(db)
    .await?;
    match row {
        None => Ok(None),
        Some(r) => Ok(Some(product_from_row!(r))),
    }
}

/// Revision `id` (any product's).
pub async fn revision(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Revision>, sqlx::Error> {
    let row = sqlx::query!(
        "SELECT id, n, name, description, prices, grants, displays, max_per_user, starts_at, ends_at,
                source, created_at
           FROM product_revisions WHERE id = $1",
        id
    )
    .fetch_optional(db)
    .await?;
    match row {
        None => Ok(None),
        Some(r) => Ok(Some(Revision {
            id: r.id,
            n: r.n,
            name: r.name,
            description: r.description,
            prices: parse(r.prices)?,
            grants: parse(r.grants)?,
            displays: parse(r.displays)?,
            max_per_user: r.max_per_user,
            starts_at: r.starts_at,
            ends_at: r.ends_at,
            source: r.source,
            created_at: r.created_at,
        })),
    }
}

/// A product's revisions, newest first: `(id, n, created_at, author email)`.
pub async fn revisions(
    db: &PgPool,
    product: Uuid,
) -> Result<Vec<(Uuid, i32, OffsetDateTime, Option<String>)>, sqlx::Error> {
    Ok(sqlx::query!(
        r#"SELECT r.id, r.n, r.created_at, u.email AS "email?"
             FROM product_revisions r LEFT JOIN people u ON u.id = r.created_by
            WHERE r.product_id = $1 ORDER BY r.n DESC"#,
        product
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| (r.id, r.n, r.created_at, r.email))
    .collect())
}

/// What saving did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub product_id: Uuid,
    pub sku: String,
    pub n: i32,
    /// A new product.
    pub created: bool,
    /// The JSON is the current revision's: nothing was written.
    pub unchanged: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("the product JSON has errors")]
    Invalid(Vec<FieldError>),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

fn check_display(d: &Display, config: &Config) -> Result<(), String> {
    let l = &config.limits.shop;
    let size = serde_json::to_vec(d).map_or(usize::MAX, |b| b.len());
    if d.title.trim().is_empty() || size > l.display_bytes || d.lines.len() > l.display_lines {
        return Err(format!(
            "the app described it with an empty title, more than {} lines or over {} bytes",
            l.display_lines, l.display_bytes
        ));
    }
    Ok(())
}

/// Asks each app to describe its grants (the store describes its own), in the grants' order.
pub async fn describe_all(
    http: &reqwest::Client,
    config: &Config,
    grants: &[Grant],
) -> Result<Vec<Display>, Vec<FieldError>> {
    let mut out: Vec<Option<Display>> = vec![None; grants.len()];
    let mut errors = Vec::new();
    let mut apps: Vec<&str> = grants.iter().filter_map(|g| owner(&g.kind)).collect();
    apps.sort_unstable();
    apps.dedup();
    for app in apps {
        let idx: Vec<usize> = (0..grants.len())
            .filter(|i| owner(&grants[*i].kind) == Some(app))
            .collect();
        if app == STORE_GRANT_PREFIX {
            for i in idx {
                out[i] = Some(subscribers::describe_store_grant(&grants[i]));
            }
            continue;
        }
        let Some(sub) = config.subscribers.get(app) else {
            for i in idx {
                errors.push(err(
                    format!("grants[{i}].type"),
                    format!("no app {app} is subscribed"),
                ));
            }
            continue;
        };
        if let Some(why) = config.subscriber_problem(app) {
            errors.push(err(
                format!("grants[{}].type", idx[0]),
                format!("{app} is switched off by a configuration problem ({why})"),
            ));
            continue;
        }
        let batch: Vec<Grant> = idx.iter().map(|i| grants[*i].clone()).collect();
        match subscribers::describe(http, &config.limits.events, sub, &batch).await {
            Ok(ds) => {
                for (i, d) in idx.iter().zip(ds) {
                    match check_display(&d, config) {
                        Ok(()) => out[*i] = Some(d),
                        Err(m) => errors.push(err(format!("grants[{i}]"), m)),
                    }
                }
            }
            Err(CallError::Refused(es)) => {
                if es.is_empty() {
                    errors.push(err(
                        format!("grants[{}]", idx[0]),
                        format!("{app} refused it"),
                    ));
                }
                for (local, message) in es {
                    let i = idx.get(local).copied().unwrap_or(idx[0]);
                    errors.push(err(
                        format!("grants[{i}]"),
                        format!("{app} refused it: {message}"),
                    ));
                }
            }
            Err(CallError::Unavailable(m)) => {
                errors.push(err(
                    format!("grants[{}].type", idx[0]),
                    format!("{app} could not describe it ({m}); try again when it answers"),
                ));
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(out.into_iter().flatten().collect())
}

/// Validates `json`, describes its grants and writes a new revision (audited) unless the JSON is the
/// current revision's.
pub async fn save_product(
    pool: &PgPool,
    http: &reqwest::Client,
    config: &Config,
    actor: Option<Uuid>,
    json: &str,
) -> Result<Saved, SaveError> {
    let registry = Registry::load(pool).await?;
    let v: Validated = validate(json, config, &registry).map_err(SaveError::Invalid)?;
    let Some(plan) = plan(pool, &v.plan).await? else {
        return Err(SaveError::Invalid(vec![err(
            "plan",
            format!("there is no plan {:?}", v.plan),
        )]));
    };
    // Unchanged JSON needs no app.
    if let Some(p) = product(pool, &v.sku).await?
        && super::Validated::hash_of(&p.revision.source) == v.hash
        && p.plan_id == plan.id
    {
        return Ok(Saved {
            product_id: p.id,
            sku: p.sku,
            n: p.revision.n,
            created: false,
            unchanged: true,
        });
    }
    let displays = describe_all(http, config, &v.grants)
        .await
        .map_err(SaveError::Invalid)?;
    let mut tx = pool.begin().await?;
    let existing = sqlx::query!(
        "SELECT p.id, coalesce(max(r.n), 0) AS \"last!\"
           FROM products p LEFT JOIN product_revisions r ON r.product_id = p.id
          WHERE p.sku = $1 GROUP BY p.id",
        v.sku
    )
    .fetch_optional(&mut *tx)
    .await?;
    let (product_id, n, created) = match existing {
        Some(e) => {
            sqlx::query!("SELECT id FROM products WHERE id = $1 FOR UPDATE", e.id)
                .fetch_one(&mut *tx)
                .await?;
            (e.id, e.last + 1, false)
        }
        None => {
            let id = Uuid::now_v7();
            let position = sqlx::query_scalar!(
                "SELECT coalesce(max(position) + 1, 0) AS \"next!\" FROM products WHERE plan_id = $1",
                plan.id
            )
            .fetch_one(&mut *tx)
            .await?;
            sqlx::query!(
                "INSERT INTO products (id, sku, plan_id, position) VALUES ($1, $2, $3, $4)",
                id,
                v.sku,
                plan.id,
                position
            )
            .execute(&mut *tx)
            .await?;
            (id, 1, true)
        }
    };
    let revision_id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO product_revisions (id, product_id, n, source, hash, name, description, prices,
                                        grants, displays, max_per_user, starts_at, ends_at, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
        revision_id,
        product_id,
        n,
        v.source,
        v.hash,
        v.name,
        v.description,
        json!(v.prices),
        json!(v.grants),
        json!(displays),
        v.max_per_user,
        v.starts_at,
        v.ends_at,
        actor
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE products SET current_revision_id = $2, plan_id = $3, updated_at = now() WHERE id = $1",
        product_id,
        revision_id,
        plan.id
    )
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        actor,
        "product.save",
        json!({ "product_id": product_id, "sku": v.sku, "revision": n }),
    )
    .await?;
    tx.commit().await?;
    Ok(Saved {
        product_id,
        sku: v.sku,
        n,
        created,
        unchanged: false,
    })
}

/// Archives (hides) or restores a product (audited); `false` when nothing changed.
pub async fn set_archived(
    pool: &PgPool,
    actor: Option<Uuid>,
    sku: &str,
    archived: bool,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let n = sqlx::query!(
        "UPDATE products SET archived_at = CASE WHEN $2 THEN now() END, updated_at = now()
          WHERE sku = $1 AND (archived_at IS NULL) = $2",
        sku,
        archived
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n > 0 {
        audit::record(
            &mut tx,
            actor,
            if archived {
                "product.archive"
            } else {
                "product.restore"
            },
            json!({ "sku": sku }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(n > 0)
}
