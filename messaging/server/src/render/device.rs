//! A notification on a person's mosaic devices: plain text from the copy's `push_title` and `push_body`,
//! cut to what a device shows, and the app and route a tap opens.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::line;
use crate::{
    copy::CopyFields,
    templates::{
        Values,
        device::{Sound, Target},
    },
};

/// The `notification` of `messaging.device.notify`: these names are the contract with mosaic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub app: String,
    pub route: String,
    pub title: String,
    pub text: String,
    pub sound: Sound,
}

/// `s` in at most `max` characters, ending in `…` when it was cut.
pub fn shortened(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let kept: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// The notification, or why there is none for these values.
pub fn notification(
    target: &Target,
    copy: &CopyFields,
    values: &Values,
    names: &BTreeMap<Uuid, String>,
) -> Result<Notification, String> {
    let (app, route) = target.resolve(values)?;
    let title = line(&copy.push_title, values, names);
    if title.is_empty() {
        return Err("the notification has no title (push_title)".to_owned());
    }
    Ok(Notification {
        app,
        route,
        title: shortened(&title, target.limits.title_chars),
        text: shortened(
            &line(&copy.push_body, values, names),
            target.limits.text_chars,
        ),
        sound: target.sound,
    })
}
