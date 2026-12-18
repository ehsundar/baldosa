//! Documents made from templates (cms/docs/content-templates.md, ADR-0029): stored here, shown and edited
//! inside apps through the gateway's `cms_content` mount.
//!
//! - [`render`] — a document as BUI (the view nodes of its template) and its edit form.
//! - [`screens`] — `/content/…` routes, standalone and mounted.
//! - [`actions`] — `content.document.create|save|delete`, mounted per app.
//! - [`events`] — what is published on the bus when a document changes (delivered to apps).
//! - [`repo`] — SQL.

pub mod actions;
pub mod events;
pub mod render;
pub mod repo;
pub mod screens;

use std::collections::BTreeMap;

use bui::Key;
use uuid::Uuid;

use crate::{auth::Viewer, templates::Template};

/// Editors may see and moderate every document.
pub const MODERATE: &str = "cms.admin.document.hide";

/// Refetched when a document changes.
pub fn key(id: Uuid) -> Key {
    Key(format!("document:{id}"))
}

/// Refetched when someone's list of a template changes.
pub fn list_key(template: &str) -> Key {
    Key(format!("documents:{}", template.replace('.', "-")))
}

/// The permission for a content action in a mount: `<app>.content.<action>` (`content.document.save`
/// in Baldosa → `baldosa.content.document.save`), as the gateway filters permissions per app.
pub fn permission(app: &str, action_id: &str) -> String {
    format!("{app}.{action_id}")
}

/// Where a screen or action is served: inside an app (`mounts/<app>`) or on the CMS's own path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Mounted(String),
    Standalone,
}

impl Place {
    /// The space whose templates may be used here (`None`: any, read-only).
    pub fn app(&self) -> Option<&str> {
        match self {
            Self::Mounted(a) => Some(a),
            Self::Standalone => None,
        }
    }

    /// May `template` be used here?
    pub fn allows(&self, template: &Template) -> bool {
        self.app().is_none_or(|a| a == template.space)
    }
}

/// Whether `viewer` may read `doc` (its template's `read` policy, hidden documents, moderators).
pub fn can_read(template: &Template, doc: &repo::Doc, viewer: Option<&Viewer>) -> bool {
    let owner = viewer.is_some_and(|v| doc.owner_id == Some(v.user_id));
    let moderator = viewer.is_some_and(|v| v.can(MODERATE));
    if owner || moderator {
        return true;
    }
    doc.hidden_at.is_none() && template.policy.read == crate::templates::Read::Public
}

/// Query parameters passed on by the picker (`then` and its extras).
pub fn passthrough(query: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    query
        .iter()
        .filter(|(k, _)| k.as_str() != "page")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}
