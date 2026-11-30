//! Repositories: hand-written SQL through `sqlx` macros (ADR-0009). No business rules here beyond
//! what the database enforces; callers own transactions.

pub mod audit;
pub mod chunks;
pub mod idempotency;
pub mod ledger;
pub mod listings;
pub mod nonces;
pub mod publish_jobs;
pub mod rentals;
pub mod reports;
pub mod sessions;
pub mod tiles;
pub mod users;
pub mod vouchers;
pub mod world;
