//! The admin kit (ADR-0024, admin/docs/admin.md): how an app adds itself to the admin site at `/admin/`.
//!
//! An app describes its admin **section** next to the code of its admin screens: a name, an icon and
//! the entries of its navigation, each a screen route under `/admin` and the permission it needs. It
//! serves the section at `GET /v1/admin` with [`respond`]. The admin site asks every app the identity
//! service has registered for it, shows each section the caller may see and draws the app's own BUI
//! screens inside it. Nothing about the app lives in the admin site, so stopping an app takes its section
//! offline and removing an app takes its section away.
//!
//! - The screens and actions stay the app's: `/admin/…` screens need `<app>.admin.view` and every
//!   action its own permission, checked by the app as always (ADR-0023). The manifest only decides
//!   what the navigation offers; hiding an entry is never the boundary.
//! - The admin site shows the app's route `/admin/<rest>` as `/<app>/<rest>`, so admin screens link to
//!   each other with ordinary routes and work unchanged in the app's own client.

use axum::{
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use bui::Icon;
use serde::Serialize;

use crate::permissions::Permissions;

/// Where an app serves its section.
pub const ROUTE: &str = "/v1/admin";
/// The version of the manifest format.
pub const VERSION: u32 = 1;
/// Every admin route starts here; the admin site mounts it at `/<app>`.
pub const ROUTE_PREFIX: &str = "/admin";

/// An app's admin section, built once at start-up (or per request; it is cheap).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    app: String,
    name: String,
    icon: Icon,
    home: String,
    entries: Vec<Entry>,
}

/// One item of a section's navigation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub label: String,
    /// A screen route of the app, under `/admin`.
    pub route: String,
    pub icon: Icon,
    /// What the caller needs to see the entry; the section's view permission when `None`.
    pub permission: Option<String>,
}

/// What `GET /v1/admin` answers: the section as this caller may see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Manifest {
    pub admin: u32,
    pub app: String,
    pub name: String,
    pub icon: Icon,
    /// The section's first screen (`/admin` normally).
    pub home: String,
    pub entries: Vec<ManifestEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManifestEntry {
    pub label: String,
    pub route: String,
    pub icon: Icon,
}

impl Section {
    /// A section for `app` (its id at the identity service and its permission prefix), shown as
    /// `name`, whose home is `/admin`.
    pub fn new(app: &str, name: &str) -> Self {
        Self {
            app: app.to_owned(),
            name: name.to_owned(),
            icon: Icon::Admin,
            home: ROUTE_PREFIX.to_owned(),
            entries: Vec::new(),
        }
    }

    /// The section's icon (default `admin`).
    #[must_use]
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = icon;
        self
    }

    /// An entry anyone who sees the section sees.
    #[must_use]
    pub fn entry(mut self, label: &str, route: &str, icon: Icon) -> Self {
        self.entries.push(Entry {
            label: label.to_owned(),
            route: route.to_owned(),
            icon,
            permission: None,
        });
        self
    }

    /// An entry shown only to callers with `permission` as well (e.g. `tiles.admin.voucher.create`
    /// for a screen that is only useful to people who may create vouchers).
    #[must_use]
    pub fn entry_needing(mut self, label: &str, route: &str, icon: Icon, permission: &str) -> Self {
        self.entries.push(Entry {
            label: label.to_owned(),
            route: route.to_owned(),
            icon,
            permission: Some(permission.to_owned()),
        });
        self
    }

    pub fn app(&self) -> &str {
        &self.app
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// `<app>.admin.view`: what every admin screen of the app needs.
    pub fn view_permission(&self) -> String {
        view_permission(&self.app)
    }

    /// The section as a caller with `permissions` sees it; `None` without the view permission.
    pub fn manifest(&self, permissions: &Permissions) -> Option<Manifest> {
        if !permissions.allows(&self.view_permission()) {
            return None;
        }
        Some(Manifest {
            admin: VERSION,
            app: self.app.clone(),
            name: self.name.clone(),
            icon: self.icon,
            home: self.home.clone(),
            entries: self
                .entries
                .iter()
                .filter(|e| e.permission.as_ref().is_none_or(|p| permissions.allows(p)))
                .map(|e| ManifestEntry {
                    label: e.label.clone(),
                    route: e.route.clone(),
                    icon: e.icon,
                })
                .collect(),
        })
    }

    /// Whether the section is well formed: routes under `/admin`, entries listed once, permissions of
    /// this app. Apps call it from a unit test.
    pub fn check(&self) -> Result<(), String> {
        let routes = std::iter::once(self.home.as_str())
            .chain(self.entries.iter().map(|e| e.route.as_str()));
        for route in routes {
            if !is_admin_route(route) {
                return Err(format!(
                    "{route:?} is not an admin route (/admin or /admin/…)"
                ));
            }
        }
        let prefix = format!("{}.", self.app);
        for p in self.entries.iter().filter_map(|e| e.permission.as_deref()) {
            if !p.starts_with(&prefix) || !crate::permissions::is_pattern(p) || p.ends_with(".*") {
                return Err(format!("{p:?} is not a permission of {}", self.app));
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        if let Some(dup) = self.entries.iter().find(|e| !seen.insert(e.route.as_str())) {
            return Err(format!("{:?} is listed twice", dup.route));
        }
        Ok(())
    }
}

/// `<app>.admin.view`.
pub fn view_permission(app: &str) -> String {
    format!("{app}.admin.view")
}

/// The route of `app`'s admin screen `rest` (`/wallet/requests`, or nothing for its home), for a link or an
/// `embed` in another app's admin screen (ADR-0072): `/admin/~store/wallet/requests`. The admin site asks that
/// app with that app's permissions; nothing else understands it.
pub fn elsewhere(app: &str, rest: &str) -> String {
    format!("{ROUTE_PREFIX}/~{app}{rest}")
}

/// A place in `app` itself (`/@3,1` on Baldosa's wall), from an admin screen that another app embeds.
pub fn in_app(app: &str, route: &str) -> String {
    format!("/~{app}{route}")
}

/// `/admin` or `/admin/…` (with an optional query).
pub fn is_admin_route(route: &str) -> bool {
    let path = route.split('?').next().unwrap_or(route);
    path == ROUTE_PREFIX
        || path
            .strip_prefix(ROUTE_PREFIX)
            .is_some_and(|r| r.starts_with('/'))
}

/// The answer to `GET /v1/admin`: 401 signed out (`permissions` is `None`), 403 without the view
/// permission, else the manifest. Never cached.
pub fn respond(section: &Section, permissions: Option<&Permissions>) -> Response {
    let (status, body) = match permissions.map(|p| section.manifest(p)) {
        None => (
            StatusCode::UNAUTHORIZED,
            serde_json::json!({ "error": "unauthenticated" }),
        ),
        Some(None) => (
            StatusCode::FORBIDDEN,
            serde_json::json!({ "error": "forbidden" }),
        ),
        Some(Some(m)) => (StatusCode::OK, serde_json::to_value(m).unwrap_or_default()),
    };
    (
        status,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (header::VARY, HeaderValue::from_static(crate::http::VARY)),
        ],
        body.to_string(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section() -> Section {
        Section::new("shop", "Shop")
            .icon(Icon::Wallet)
            .entry("Overview", "/admin", Icon::Admin)
            .entry("People", "/admin/users", Icon::User)
            .entry_needing(
                "New voucher",
                "/admin/vouchers/new",
                Icon::Gift,
                "shop.admin.voucher.create",
            )
    }

    #[test]
    fn the_manifest_follows_the_callers_permissions() {
        let s = section();
        s.check().unwrap();
        assert_eq!(s.manifest(&Permissions::new(["shop.cart.add"])), None);
        let viewer = s.manifest(&Permissions::new(["shop.admin.view"])).unwrap();
        assert_eq!(viewer.entries.len(), 2);
        assert_eq!(viewer.home, "/admin");
        let all = s.manifest(&Permissions::new(["shop.admin.*"])).unwrap();
        assert_eq!(all.entries.len(), 3);
        assert_eq!(s.manifest(&Permissions::new(["*"])).unwrap(), all);
        assert_eq!(
            serde_json::to_value(&all).unwrap()["entries"][2]["route"],
            "/admin/vouchers/new"
        );
    }

    #[test]
    fn respond_answers_401_403_and_the_manifest() {
        let s = section();
        assert_eq!(respond(&s, None).status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            respond(&s, Some(&Permissions::default())).status(),
            StatusCode::FORBIDDEN
        );
        let ok = respond(&s, Some(&Permissions::new(["shop.admin.view"])));
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers()[header::CACHE_CONTROL], "no-store");
    }

    #[test]
    fn check_refuses_routes_and_permissions_from_elsewhere() {
        assert!(
            Section::new("shop", "Shop")
                .entry("x", "/users", Icon::User)
                .check()
                .is_err()
        );
        assert!(
            Section::new("shop", "Shop")
                .entry("x", "/administer", Icon::User)
                .check()
                .is_err()
        );
        assert!(
            Section::new("shop", "Shop")
                .entry_needing("x", "/admin/x", Icon::User, "other.admin.view")
                .check()
                .is_err()
        );
        assert!(
            Section::new("shop", "Shop")
                .entry("x", "/admin/x", Icon::User)
                .entry("y", "/admin/x", Icon::User)
                .check()
                .is_err()
        );
        assert!(is_admin_route("/admin?q=1") && is_admin_route("/admin/a/b"));
    }
}
