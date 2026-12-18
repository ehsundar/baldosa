//! Whether a BUI document that failed validation may be served (bui/docs/server-driven-ui.md §10).
//!
//! Debug builds refuse any issue, so bugs surface in development and tests. Release builds refuse URL,
//! route and structural errors too, and only log-and-serve documents whose issues are all advisory
//! (such as the size cap).

use bui::InvalidDocument;

/// `Ok` to serve (after logging), `Err` to answer with a 500. `what` and `id` name the document in the
/// log.
pub fn verdict(
    err: InvalidDocument,
    strict: bool,
    what: &str,
    id: &str,
) -> Result<(), InvalidDocument> {
    if strict || !err.is_advisory_only() {
        return Err(err);
    }
    tracing::error!(what, id, %err, "serving a BUI document with advisory issues");
    Ok(())
}

/// [`verdict`] with `strict` = this is a debug build.
pub fn check(
    result: Result<(), InvalidDocument>,
    what: &str,
    id: &str,
) -> Result<(), InvalidDocument> {
    result.or_else(|err| verdict(err, cfg!(debug_assertions), what, id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bui::{Policy, Screen, build::*};

    fn policy() -> Policy {
        Policy {
            max_document_bytes: 100_000,
            insecure_media_hosts: Vec::new(),
        }
    }

    #[test]
    fn release_builds_refuse_unsafe_documents_and_serve_oversized_ones() {
        let tiny = Policy {
            max_document_bytes: 10,
            ..policy()
        };
        let oversized = Screen::root("big", "/big").body(ui![text("a long enough body")]);
        let unsafe_link = Screen::root("bad", "/bad")
            .body(ui![button("Go", Action::open_url("javascript:alert(1)"))]);
        assert!(
            verdict(
                oversized.validate(&tiny).unwrap_err(),
                false,
                "screen",
                "big"
            )
            .is_ok()
        );
        assert!(
            verdict(
                oversized.validate(&tiny).unwrap_err(),
                true,
                "screen",
                "big"
            )
            .is_err()
        );
        assert!(
            verdict(
                unsafe_link.validate(&policy()).unwrap_err(),
                false,
                "screen",
                "bad"
            )
            .is_err()
        );
    }
}
