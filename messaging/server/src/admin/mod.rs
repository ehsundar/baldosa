//! Messaging's section of the admin site (messaging/docs/messaging.md §11, ADR-0024): screens under `/admin`
//! and `admin.*` actions. The screens need `messaging.admin.view`, each action
//! `messaging.<action id>` (ADR-0023; the role `messaging.admin` grants `messaging.admin.*`).
//!
//! | Route | Shows |
//! |---|---|
//! | `/admin` | Overview: configuration problems, templates without copy |
//! | `/admin/contact…` | What people wrote to us, and the answers ([`contact`]) |
//! | `/admin/messages…`, `/admin/outbox…` | Messages and the dev connector's outbox ([`messages`]) |
//! | `/admin/templates…` | Templates and their copy ([`templates`]) |
//! | `/admin/campaigns…` | Campaigns: compose, test, schedule, start, pause, cancel ([`campaigns`]) |
//! | `/admin/suppressions…` | Addresses no longer sent to ([`suppressions`]) |

pub mod actions;
pub mod campaigns;
pub mod contact;
pub mod messages;
pub mod screens;
pub mod suppressions;
pub mod templates;

use bui::{FormValue, Key, Params};

use crate::error::{ActionError, invalid};

/// Messaging's section of the admin site. A new admin screen gets its entry here, next to the screen.
pub fn admin_section() -> bui_server::admin::Section {
    bui_server::admin::Section::new(crate::auth::APP, "Messaging")
        .icon(bui::Icon::Inbox)
        .entry("Overview", "/admin", bui::Icon::Info)
        .entry("Write to us", "/admin/contact", bui::Icon::Mail)
        .entry("Messages", "/admin/messages", bui::Icon::Inbox)
        .entry("Templates", "/admin/templates", bui::Icon::Mail)
        .entry("Campaigns", "/admin/campaigns", bui::Icon::Mail)
        .entry("Suppressions", "/admin/suppressions", bui::Icon::Warning)
        .entry("Outbox", "/admin/outbox", bui::Icon::Archive)
}

/// The invalidation key every admin screen lists.
pub fn key() -> Key {
    Key("messaging_admin".to_owned())
}

/// A text value; missing is empty.
pub fn text(p: &Params, name: &str) -> Result<String, ActionError> {
    match p.get(name) {
        None => Ok(String::new()),
        Some(FormValue::Text(s)) => Ok(s.clone()),
        Some(_) => Err(invalid(name, "Expected text.")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_admin_section_is_well_formed() {
        super::admin_section().check().unwrap();
    }
}
