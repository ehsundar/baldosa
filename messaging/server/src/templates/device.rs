//! A template's `[device]` table (messaging/docs/messaging.md §5a): which mosaic app a notification belongs to,
//! where in it a tap goes, and its sound. `app` and `route` may hold placeholders of the template's
//! `text` and `integer` parameters, so the result is checked again for every message.

use serde::{Deserialize, Serialize};

use super::params::{Param, ParamType, Value, Values};
use crate::{
    config::{DeviceLimits, is_word},
    copy::{fill, placeholders},
};

/// What the device plays. The names are part of the contract with mosaic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sound {
    #[default]
    Notice,
    Up,
    Down,
    Tick,
    None,
}

impl Sound {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Notice => "notice",
            Self::Up => "up",
            Self::Down => "down",
            Self::Tick => "tick",
            Self::None => "none",
        }
    }
}

/// The app's first screen.
const ROOT: &str = "/";

fn root() -> String {
    ROOT.to_owned()
}

/// `[device]` as the template file writes it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    /// A mosaic app id; `home`, the launcher, for the platform's own notifications.
    pub app: String,
    #[serde(default = "root")]
    pub route: String,
    #[serde(default)]
    pub sound: Sound,
    /// `[limits.messaging.device]`, filled in when the template is loaded.
    #[serde(skip)]
    pub limits: DeviceLimits,
}

impl Target {
    /// Checks the placeholders against the template's parameters; a sentence otherwise.
    pub fn check_definition(&self, params: &[Param]) -> Result<(), String> {
        for (field, text) in [("app", &self.app), ("route", &self.route)] {
            for p in placeholders(text) {
                match params.iter().find(|q| q.name == p.name).map(|q| q.kind) {
                    Some(ParamType::Text | ParamType::Integer) => {}
                    Some(kind) => {
                        return Err(format!(
                            "device.{field}: {} is a {} parameter; only text and integer ones fit here",
                            p.name,
                            kind.as_str()
                        ));
                    }
                    None => {
                        return Err(format!("device.{field}: {} is not a parameter", p.name));
                    }
                }
            }
            if fill(text, |_, _| String::new()).contains(['{', '}']) {
                return Err(format!(
                    "device.{field}: {text:?} has a malformed placeholder"
                ));
            }
        }
        Ok(())
    }

    /// The app and route for `values`, or why a device could not open them.
    pub fn resolve(&self, values: &Values) -> Result<(String, String), String> {
        let filled = |text: &str| {
            fill(text, |name, _| match values.get(name) {
                Some(Value::Text(s)) => s.clone(),
                Some(Value::Integer(i)) => i.to_string(),
                _ => String::new(),
            })
            .trim()
            .to_owned()
        };
        let app = filled(&self.app);
        if !is_word(&app) || app.len() > self.limits.app_chars {
            return Err(format!("{app:?} is not a mosaic app id"));
        }
        let mut route = filled(&self.route);
        if route.is_empty() {
            route = root();
        }
        if !route.starts_with('/') || route.chars().any(char::is_control) {
            return Err(format!("the device route {route:?} must start with /"));
        }
        if route.len() > self.limits.route_bytes {
            return Err(format!(
                "the device route is longer than {} bytes",
                self.limits.route_bytes
            ));
        }
        Ok((app, route))
    }
}
