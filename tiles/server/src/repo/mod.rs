//! Repositories: hand-written SQL through `sqlx` macros (ADR-0009). No business rules here beyond
//! what the database enforces; callers own transactions.

pub mod audit;
pub mod chunks;
pub mod idempotency;
pub mod images;
pub mod listing_images;
pub mod listings;
pub mod members;
pub mod passes;
pub mod people;
pub mod publish_jobs;
pub mod rentals;
pub mod reports;
pub mod tiles;
pub mod wallet;
pub mod world;
