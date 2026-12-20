//! Invoices (store/docs/store.md §6): a paid money order gets one, numbered without gaps per year
//! (`EHS-2026-000042`): the counter row of the series and year is incremented in the transaction that
//! writes the invoice, so a rolled-back transaction gives its number back and two invoices never share
//! one. Credit notes (phase 2, with refunds) use their own series, `EHS-CN-2026-000001`. Invoices are
//! immutable and in the currency charged; the settled amount is not on them.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{config::Config, subscribers::Display};

/// One line of an invoice: the app's description of the grant and its quantity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvoiceLine {
    pub title: String,
    #[serde(default)]
    pub lines: Vec<String>,
    pub quantity: i64,
}

/// The number for `seq` in `series` and `year`.
pub fn number(config: &Config, series: &str, year: i32, seq: i64) -> String {
    let prefix = &config.invoices.prefix;
    let width = config.invoices.sequence_digits;
    match series {
        "credit_note" => format!("{prefix}-CN-{year}-{seq:0width$}"),
        _ => format!("{prefix}-{year}-{seq:0width$}"),
    }
}

/// Issues the invoice of paid money order `order` in the caller's transaction; returns its id (the
/// existing one when it already has an invoice).
pub async fn issue(
    conn: &mut PgConnection,
    config: &Config,
    order: Uuid,
    hosted_url: Option<&str>,
) -> Result<Uuid, sqlx::Error> {
    if let Some(id) = sqlx::query_scalar!(
        "SELECT id FROM invoices WHERE order_id = $1 AND series = 'invoice'",
        order
    )
    .fetch_optional(&mut *conn)
    .await?
    {
        return Ok(id);
    }
    let o = sqlx::query!(
        r#"SELECT o.currency, o.amount, r.name AS product, r.displays, u.email AS "email?", u.name AS "buyer_name?"
             FROM orders o
             JOIN product_revisions r ON r.id = o.revision_id
             LEFT JOIN people u ON u.id = o.user_id
            WHERE o.id = $1"#,
        order
    )
    .fetch_one(&mut *conn)
    .await?;
    let displays: Vec<Display> = serde_json::from_value(o.displays).unwrap_or_default();
    let quantities = sqlx::query_scalar!(
        "SELECT quantity FROM order_lines WHERE order_id = $1 ORDER BY n",
        order
    )
    .fetch_all(&mut *conn)
    .await?;
    let lines: Vec<InvoiceLine> = displays
        .into_iter()
        .zip(quantities)
        .map(|(d, quantity)| InvoiceLine {
            title: d.title,
            lines: d.lines,
            quantity,
        })
        .collect();
    let year = OffsetDateTime::now_utc().year();
    // Locks the counter row until commit: numbers are gapless and unique.
    let seq = sqlx::query_scalar!(
        "INSERT INTO invoice_counters (series, year, last) VALUES ('invoice', $1, 1)
         ON CONFLICT (series, year) DO UPDATE SET last = invoice_counters.last + 1
         RETURNING last",
        year
    )
    .fetch_one(&mut *conn)
    .await?;
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO invoices (id, number, series, year, seq, order_id, seller, buyer, lines, currency, total,
                               hosted_url)
         VALUES ($1, $2, 'invoice', $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        id,
        number(config, "invoice", year, seq),
        year,
        seq,
        order,
        json!(config.seller),
        json!({ "name": o.buyer_name, "email": o.email, "product": o.product }),
        json!(lines),
        o.currency,
        o.amount,
        hosted_url
    )
    .execute(&mut *conn)
    .await?;
    Ok(id)
}

/// Issues the credit note of refund `payment` (`amount` of `currency`) in the caller's transaction,
/// referencing the order's invoice; `None` when the order has no invoice in that currency.
pub async fn credit_note(
    conn: &mut PgConnection,
    config: &Config,
    order: Uuid,
    payment: Uuid,
    currency: &str,
    amount: i64,
    reason: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    let Some(inv) = sqlx::query!(
        "SELECT id, number, seller, buyer, currency FROM invoices WHERE order_id = $1 AND series = 'invoice'",
        order
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };
    if inv.currency != currency {
        // A charge in another currency than the invoice (a mismatched payment) was never invoiced.
        return Ok(None);
    }
    let year = OffsetDateTime::now_utc().year();
    let seq = sqlx::query_scalar!(
        "INSERT INTO invoice_counters (series, year, last) VALUES ('credit_note', $1, 1)
         ON CONFLICT (series, year) DO UPDATE SET last = invoice_counters.last + 1
         RETURNING last",
        year
    )
    .fetch_one(&mut *conn)
    .await?;
    let lines = vec![InvoiceLine {
        title: format!("Refund for invoice {}", inv.number),
        lines: vec![reason.to_owned()],
        quantity: 1,
    }];
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO invoices (id, number, series, year, seq, order_id, invoice_id, payment_id, seller, buyer,
                               lines, currency, total)
         VALUES ($1, $2, 'credit_note', $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
        id,
        number(config, "credit_note", year, seq),
        year,
        seq,
        order,
        inv.id,
        payment,
        inv.seller,
        inv.buyer,
        json!(lines),
        inv.currency,
        amount
    )
    .execute(&mut *conn)
    .await?;
    Ok(Some(id))
}

/// An invoice as its screen shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Invoice {
    pub id: Uuid,
    pub number: String,
    pub series: String,
    pub order_id: Uuid,
    pub user_id: Uuid,
    pub seller: serde_json::Value,
    pub buyer: serde_json::Value,
    pub lines: Vec<InvoiceLine>,
    pub currency: String,
    pub total: i64,
    pub taxes: serde_json::Value,
    pub hosted_url: Option<String>,
    pub issued_at: OffsetDateTime,
    /// A credit note's invoice number.
    pub refers_to: Option<String>,
}

pub async fn get(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Invoice>, sqlx::Error> {
    let r = sqlx::query!(
        r#"SELECT i.id, i.number, i.series, i.order_id, o.user_id, i.seller, i.buyer, i.lines, i.currency,
                i.total, i.taxes,
                coalesce(i.hosted_url,
                         (SELECT p.hosted_invoice_url FROM payments p
                           WHERE p.order_id = i.order_id AND p.kind = 'charge' AND i.series = 'invoice'
                             AND p.hosted_invoice_url IS NOT NULL
                           ORDER BY p.created_at LIMIT 1)) AS hosted_url,
                i.issued_at, ref.number AS "refers_to?"
           FROM invoices i JOIN orders o ON o.id = i.order_id
           LEFT JOIN invoices ref ON ref.id = i.invoice_id
          WHERE i.id = $1"#,
        id
    )
    .fetch_optional(db)
    .await?;
    Ok(r.map(|r| Invoice {
        id: r.id,
        number: r.number,
        series: r.series,
        order_id: r.order_id,
        user_id: r.user_id,
        seller: r.seller,
        buyer: r.buyer,
        lines: serde_json::from_value(r.lines).unwrap_or_default(),
        currency: r.currency,
        total: r.total,
        taxes: r.taxes,
        hosted_url: r.hosted_url,
        issued_at: r.issued_at,
        refers_to: r.refers_to,
    }))
}

/// An order's invoices and credit notes: `(id, number, series)`.
pub async fn of_order(
    db: impl PgExecutor<'_>,
    order: Uuid,
) -> Result<Vec<(Uuid, String, String)>, sqlx::Error> {
    Ok(sqlx::query!(
        "SELECT id, number, series FROM invoices WHERE order_id = $1 ORDER BY issued_at",
        order
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| (r.id, r.number, r.series))
    .collect())
}

/// The newest invoices for the admin: `(id, number, email, currency, total, issued_at)`.
pub async fn recent(
    db: impl PgExecutor<'_>,
    limit: i64,
) -> Result<Vec<(Uuid, String, String, String, i64, OffsetDateTime)>, sqlx::Error> {
    Ok(sqlx::query!(
        r#"SELECT i.id, i.number, coalesce(u.email, o.user_id::text) AS "email!", i.currency, i.total,
                  i.issued_at
           FROM invoices i JOIN orders o ON o.id = i.order_id LEFT JOIN people u ON u.id = o.user_id
          ORDER BY i.issued_at DESC LIMIT $1"#,
        limit
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| (r.id, r.number, r.email, r.currency, r.total, r.issued_at))
    .collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_are_padded_per_series() {
        let c = crate::config::Config::defaults().unwrap();
        assert_eq!(super::number(&c, "invoice", 2026, 42), "EHS-2026-000042");
        assert_eq!(
            super::number(&c, "credit_note", 2026, 1),
            "EHS-CN-2026-000001"
        );
    }
}
