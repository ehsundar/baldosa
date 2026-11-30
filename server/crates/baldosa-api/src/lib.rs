//! Baldosa's API server: HTTP routes, configuration, database access, contracts and (later) jobs.
//!
//! The binary (`src/main.rs`, installed as `baldosa`) is a thin CLI over this library so integration
//! tests can build the same router.

pub mod app;
pub mod config;
pub mod contracts;
pub mod db;
pub mod error;
pub mod routes;
pub mod telemetry;
