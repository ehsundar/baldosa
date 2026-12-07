//! Permissions (ADR-0023): every action an app runs needs one, named `<app>.<action id>`
//! (`baldosa.rental.create`, `crm.admin.page.publish`). The identity service turns a user's roles into
//! permission patterns and the gateway sends the ones for this app in `X-Auth-Permissions`
//! (comma-separated): an exact name, `<prefix>.*` (that prefix and everything under it) or `*`.
//! Apps only ask [`Permissions::allows`]; they never look at roles.

/// The gateway header with the caller's permission patterns for this app.
pub const HEADER: &str = "x-auth-permissions";

/// A caller's permission patterns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Permissions(Vec<String>);

impl Permissions {
    pub fn new<S: Into<String>>(patterns: impl IntoIterator<Item = S>) -> Self {
        Self(patterns.into_iter().map(Into::into).collect())
    }

    /// Parses the header value; malformed patterns are dropped.
    pub fn from_header(value: Option<&str>) -> Self {
        Self(
            value
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .filter(|p| is_pattern(p))
                .map(str::to_owned)
                .collect(),
        )
    }

    /// Whether any pattern grants `permission`.
    pub fn allows(&self, permission: &str) -> bool {
        self.0.iter().any(|p| matches(p, permission))
    }

    pub fn patterns(&self) -> &[String] {
        &self.0
    }

    /// Adds patterns (an app's own bootstrap grants, e.g. Baldosa's `auth.admin_emails`).
    pub fn extend<S: Into<String>>(&mut self, patterns: impl IntoIterator<Item = S>) {
        self.0.extend(patterns.into_iter().map(Into::into));
    }
}

/// The permission an action needs: `<app>.<action id>`.
pub fn for_action(app: &str, action_id: &str) -> String {
    format!("{app}.{action_id}")
}

/// Whether `pattern` grants `permission`.
pub fn matches(pattern: &str, permission: &str) -> bool {
    if pattern == "*" || pattern == permission {
        return true;
    }
    pattern.strip_suffix(".*").is_some_and(|prefix| {
        permission
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('.'))
    })
}

/// `*`, or dotted lower-case words (`[a-z][a-z0-9_]*`), optionally ending in `.*`.
pub fn is_pattern(s: &str) -> bool {
    if s == "*" {
        return true;
    }
    let body = s.strip_suffix(".*").unwrap_or(s);
    !body.is_empty()
        && body.split('.').all(|w| {
            w.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && w.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match_names_prefixes_and_everything() {
        let p = Permissions::from_header(Some("baldosa.rental.*, crm.admin.view ,bad pattern,"));
        assert_eq!(p.patterns(), ["baldosa.rental.*", "crm.admin.view"]);
        assert!(p.allows("baldosa.rental.create"));
        assert!(
            !p.allows("baldosa.rental"),
            "a prefix needs something under it"
        );
        assert!(!p.allows("baldosa.rentals.create"));
        assert!(p.allows("crm.admin.view"));
        assert!(!p.allows("crm.admin.page.create"));
        assert!(Permissions::new(["*"]).allows("anything.at.all"));
        assert!(!Permissions::from_header(None).allows("baldosa.rental.create"));
        assert_eq!(
            for_action("crm", "admin.page.create"),
            "crm.admin.page.create"
        );
        for bad in ["", ".x", "x.", "X.y", "x.*.y", "1x", "x-y"] {
            assert!(!is_pattern(bad), "{bad}");
        }
    }
}
