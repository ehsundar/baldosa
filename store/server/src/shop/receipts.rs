//! Receipts (store/docs/store.md §6, messaging/docs/messaging.md §15d): when an order is paid, with money or with
//! coins, the `receipt` subscription on `order.paid` asks messaging for `store.receipt` to the buyer.
//! It publishes the request in its delivery's transaction, so each paid order asks once; the store's
//! `deliver.messaging` subscription then posts it (retrying while messaging is away). Both exist only
//! while the messaging link is on (`[messaging]`).

use serde::Deserialize;
use serde_json::{Map, json};
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};

use super::short;
use crate::{currency, jobs::services};

/// The message template of a receipt.
pub const TEMPLATE: &str = "store.receipt";
/// The longest `product` the template takes.
const PRODUCT_CHARS: usize = 120;

#[derive(Deserialize)]
struct OrderPaid {
    order_id: Uuid,
}

/// `receipt`: one `store.receipt` request for the order of an `order.paid`.
pub async fn on_order_paid(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let OrderPaid { order_id } = msg.payload_as()?;
    let public_url = services(ctx)?.config.public_url.clone();
    let Some(o) = sqlx::query!(
        r#"SELECT o.user_id, o.currency, o.amount, coalesce(o.paid_at, o.created_at) AS "paid_at!",
                  r.name AS product
             FROM orders o
             JOIN product_revisions r ON r.id = o.revision_id
            WHERE o.id = $1"#,
        order_id
    )
    .fetch_optional(ctx.tx())
    .await?
    else {
        return Ok(Outcome::Skip(format!("no order {order_id}")));
    };
    let mut params = Map::new();
    params.insert(
        "product".into(),
        json!(o.product.chars().take(PRODUCT_CHARS).collect::<String>()),
    );
    params.insert(
        "amount".into(),
        json!(currency::format(&o.currency, o.amount)),
    );
    params.insert(
        "paid_at".into(),
        json!(
            o.paid_at
                .format(&Rfc3339)
                .map_err(|e| HandlerError::fatal(e.to_string()))?
        ),
    );
    params.insert("order_number".into(), json!(short(order_id)));
    params.insert(
        "order_url".into(),
        json!(format!(
            "{}/orders/{order_id}",
            public_url.trim_end_matches('/')
        )),
    );
    let request = messaging_client::request(
        &messaging_client::MessageRequest::new(TEMPLATE, vec![o.user_id], params)
            .correlation(order_id),
    );
    ctx.publish(request).await?;
    Ok(Outcome::done_with(json!({ "template": TEMPLATE })))
}
