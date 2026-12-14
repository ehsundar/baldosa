//! Baldosa's API server: HTTP routes, configuration, database access, contracts and background jobs.
//!
//! The binary (`src/main.rs`, installed as `baldosa`) is a thin CLI over this library so integration
//! tests can build the same router.

pub mod admin;
pub mod ads;
pub mod app;
pub mod auth;
pub mod coins;
pub mod config;
pub mod contracts;
pub mod db;
pub mod error;
pub mod events;
pub mod jobs;
pub mod listings;
pub mod media;
pub mod outbox;
pub mod passes;
pub mod published;
pub mod publisher;
pub mod ratelimit;
pub mod rentals;
pub mod repo;
pub mod routes;
pub mod seed;
pub mod storage;
pub mod store;
pub mod telemetry;
pub mod ui;
pub mod wallet;
pub mod warmup;
