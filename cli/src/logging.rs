//! The process's one logging subscriber (kit/docs/app-template.md §5): pretty in development, JSON lines in
//! production. `RUST_LOG`, when set, wins over `[log] filter`.

use tracing_subscriber::{EnvFilter, fmt, prelude::*};

use crate::config::{LogFormat, Process};

pub fn init(process: &Process) -> anyhow::Result<()> {
    let filter = match EnvFilter::try_from_default_env() {
        Ok(filter) => filter,
        Err(_) => EnvFilter::try_new(&process.log.filter)?,
    };
    let format = process.log.format.unwrap_or(if process.production() {
        LogFormat::Json
    } else {
        LogFormat::Pretty
    });
    let registry = tracing_subscriber::registry().with(filter);
    match format {
        LogFormat::Json => registry
            .with(
                fmt::layer()
                    .json()
                    .flatten_event(true)
                    .with_current_span(true),
            )
            .try_init()?,
        LogFormat::Pretty => registry.with(fmt::layer()).try_init()?,
    }
    Ok(())
}
