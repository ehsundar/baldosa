//! The app's connections to the one database (ADR-0034): every app has its own schema, named after it,
//! in `baldosa` (`baldosa_dev`, `baldosa_staging`), and its own role owning that schema.

use std::str::FromStr;

use sqlx::postgres::PgConnectOptions;

/// `url`'s options with the session's `search_path` set to `<schema>, public`, so the app's unqualified
/// SQL reads and writes its own schema whatever the role's defaults are. The bus is always qualified
/// (`bus.…`); `public` holds the extensions.
pub fn connect_options(url: &str, schema: &str) -> Result<PgConnectOptions, sqlx::Error> {
    Ok(PgConnectOptions::from_str(url)?.options([("search_path", format!("{schema}, public"))]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_the_search_path() {
        let o = connect_options(
            "postgres://tiles@localhost/baldosa?host=/var/run/postgresql",
            "tiles",
        )
        .expect("valid url");
        assert_eq!(o.get_options(), Some("-c search_path=tiles,\\ public"));
        assert_eq!(o.get_database(), Some("baldosa"));
    }
}
