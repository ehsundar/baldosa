//! Baldosa's pure domain logic.
//!
//! Nothing in this crate performs I/O: no database, network, clock or file access. Callers pass
//! everything in and get plain values back, which keeps the rules exhaustively unit-testable.

pub mod grid;
pub mod ledger;
pub mod media;
pub mod passes;
pub mod pricing;
pub mod rentals;
pub mod voucher;
