//! Repositories: hand-written SQL through `sqlx` macros (ADR-0009). No business rules here beyond
//! what the database enforces; callers own transactions.

pub mod chunks;
pub mod publish_jobs;
pub mod world;
