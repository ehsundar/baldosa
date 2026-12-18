//! `store seed` (store/docs/store.md §13): the repository's catalogue (`store/catalogue.json`) for local
//! development, applied like the deploy applies it ([`crate::catalogue::apply`]). Products whose app is
//! not answering (Baldosa's internal listener not running) fail with a line in the report; run the seed
//! again once it is up.

use crate::{
    app::AppState,
    catalogue::apply::{self, CATALOGUE},
};

/// Applies the repository's catalogue; returns a report for the terminal.
pub async fn run(state: &AppState) -> anyhow::Result<String> {
    Ok(apply::apply(state, CATALOGUE, false).await?.to_string())
}
