//! `store seed` (docs/20-store.md §13): the demo catalogue for local development. Idempotent: plans are
//! upserted and an unchanged product JSON writes no revision. Products whose app is not answering (Baldosa's
//! internal listener not running) are skipped with a line in the report; run the seed again once it is up.

use std::fmt::Write as _;

use serde_json::json;

use crate::{
    app::AppState,
    catalogue::repo::{self, PlanInput, SaveError},
    subscribers,
};

fn plans() -> Vec<PlanInput> {
    vec![
        PlanInput {
            slug: "baldosa-tiles".into(),
            name: "Baldosa tiles".into(),
            description: "Passes to rent and renew tiles on the wall, each for a month.".into(),
            cms_fragment: None,
            position: 0,
            visible: true,
        },
        PlanInput {
            slug: "coins".into(),
            name: "Coins".into(),
            description: "Coins for your wallet, spendable in every app.".into(),
            cms_fragment: None,
            position: 1,
            visible: true,
        },
    ]
}

fn products() -> Vec<serde_json::Value> {
    vec![
        json!({
            "sku": "tile-1",
            "plan": "baldosa-tiles",
            "name": "One tile",
            "description": "A tile pass: rent any free tile for 30 days.",
            "prices": { "usd": 400, "eur": 380, "coin": "auto:usd" },
            "grants": [ { "type": "baldosa.tile_pass", "quantity": 1, "params": { "days": 30 } } ]
        }),
        json!({
            "sku": "tiles-3-renew-2",
            "plan": "baldosa-tiles",
            "name": "Starter pack",
            "description": "Three tiles for a month, and two extra months.",
            "prices": { "usd": 1000, "eur": 950, "gbp": 800, "coin": "auto:usd" },
            "grants": [
                { "type": "baldosa.tile_pass", "quantity": 3, "params": { "days": 30 } },
                { "type": "baldosa.renewal_pass", "quantity": 2, "params": { "days": 30 } }
            ]
        }),
        json!({
            "sku": "coins-100",
            "plan": "coins",
            "name": "100 coins",
            "prices": { "usd": 2000, "eur": 1900 },
            "grants": [ { "type": "wallet.coins", "quantity": 100 } ]
        }),
        json!({
            "sku": "coins-550",
            "plan": "coins",
            "name": "550 coins",
            "description": "500 coins and 50 more.",
            "prices": { "usd": 10000, "eur": 9500 },
            "grants": [ { "type": "wallet.coins", "quantity": 550 } ]
        }),
    ]
}

/// Loads the demo catalogue; returns a report for the terminal.
pub async fn run(state: &AppState) -> anyhow::Result<String> {
    let mut out = String::new();
    for (id, e) in subscribers::refresh(&state.db, &state.http, &state.config).await? {
        writeln!(
            out,
            "subscriber {id} is not answering ({e}); its products are skipped"
        )?;
    }
    let mut tx = state.db.begin().await?;
    for p in plans() {
        repo::save_plan(&mut tx, None, &p).await?;
        writeln!(out, "plan {}", p.slug)?;
    }
    tx.commit().await?;
    for p in products() {
        let json = serde_json::to_string_pretty(&p)?;
        let sku = p["sku"].as_str().unwrap_or_default().to_owned();
        match repo::save_product(&state.db, &state.http, &state.config, None, &json).await {
            Ok(s) if s.unchanged => writeln!(out, "product {sku}: unchanged (revision {})", s.n)?,
            Ok(s) => writeln!(out, "product {sku}: revision {}", s.n)?,
            Err(SaveError::Invalid(errors)) => {
                let errors: Vec<String> = errors.iter().map(ToString::to_string).collect();
                writeln!(out, "product {sku}: skipped ({})", errors.join("; "))?;
            }
            Err(SaveError::Database(e)) => return Err(e.into()),
        }
    }
    Ok(out)
}
