//! Content administration as BUI (docs/18-crm.md §5, ADR-0021 decision 4): screens under `/admin`
//! and `admin.*` actions, built like any other screen and action. The screens need `crm.admin.view`,
//! each action `crm.<action id>` (ADR-0023; the role `crm.editor` grants `crm.admin.*`). Hiding a button
//! is never the boundary.

pub mod actions;
pub mod screens;

use bui::{FormValue, Key, Params};
use uuid::Uuid;

use crate::error::{ActionError, ApiError, invalid};

/// The invalidation key every admin screen lists.
pub fn key() -> Key {
    Key("crm_admin".to_owned())
}

/// A text value; missing is empty.
pub fn text(p: &Params, name: &str) -> Result<String, ActionError> {
    match p.get(name) {
        None => Ok(String::new()),
        Some(FormValue::Text(s)) => Ok(s.clone()),
        Some(_) => Err(invalid(name, "Expected text.")),
    }
}

/// An id the client was given; anything else is a 404 (the same answer as a missing page).
pub fn id(p: &Params, name: &str) -> Result<Uuid, ActionError> {
    match p.get(name) {
        Some(FormValue::Text(s)) => s.parse().map_err(|_| ApiError::NotFound.into()),
        _ => Err(ApiError::NotFound.into()),
    }
}

/// An integer sent as a number or as its text.
pub fn int(p: &Params, name: &str) -> Result<i64, ActionError> {
    match p.get(name) {
        Some(FormValue::Integer(n)) => Ok(*n),
        Some(FormValue::Text(s)) => s
            .trim()
            .parse()
            .map_err(|_| ApiError::InvalidRequest(format!("{name} must be an integer")).into()),
        _ => Err(ApiError::InvalidRequest(format!("{name} is required")).into()),
    }
}

/// The draft version a write was made against.
pub fn version(p: &Params) -> Result<i32, ActionError> {
    i32::try_from(int(p, "version")?)
        .map_err(|_| ApiError::InvalidRequest("version out of range".into()).into())
}
