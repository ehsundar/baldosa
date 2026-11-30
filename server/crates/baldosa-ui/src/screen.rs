//! Screen envelope (`docs/12-server-driven-ui.md` §4.1) and the first core components (§4.2).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A BUI screen document: layout and data for one route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Screen {
    /// Protocol version the document was built for, e.g. `"1.0"`.
    pub bui: String,
    /// Stable screen identifier (analytics, tests, client overrides).
    pub id: String,
    /// Canonical route; used for deep links, history and re-fetching.
    pub route: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub presentation: Presentation,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body: Vec<Component>,
    /// Sticky components, e.g. a primary button.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub footer: Vec<Component>,
}

/// How the client presents a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Presentation {
    Push,
    Sheet,
    FullScreen,
    Replace,
    Root,
}

/// A BUI component, discriminated by `type`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Component {
    /// Plain text with a semantic style and tone.
    Text {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        text: String,
        #[serde(default)]
        style: TextStyle,
        #[serde(default)]
        tone: TextTone,
    },
    /// Children stacked vertically.
    #[serde(rename = "vstack")]
    VStack {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default)]
        spacing: Spacing,
        children: Vec<Component>,
    },
    /// A thin separator.
    Divider {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextStyle {
    Title,
    Headline,
    #[default]
    Body,
    Callout,
    Caption,
    Mono,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextTone {
    #[default]
    Default,
    Secondary,
    Positive,
    Warning,
    Danger,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Spacing {
    None,
    Xs,
    S,
    #[default]
    M,
    L,
    Xl,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn screen_round_trips_with_type_tags() {
        let screen = Screen {
            bui: crate::BUI_VERSION.to_owned(),
            id: "hello".to_owned(),
            route: "/hello".to_owned(),
            title: Some("Hello".to_owned()),
            presentation: Presentation::Sheet,
            body: vec![Component::VStack {
                id: None,
                spacing: Spacing::S,
                children: vec![
                    Component::Text {
                        id: None,
                        text: "Hi".to_owned(),
                        style: TextStyle::Title,
                        tone: TextTone::Default,
                    },
                    Component::Divider { id: None },
                ],
            }],
            footer: vec![],
        };
        let value = serde_json::to_value(&screen).unwrap();
        assert_eq!(
            value,
            json!({
                "bui": "1.0", "id": "hello", "route": "/hello", "title": "Hello", "presentation": "sheet",
                "body": [{ "type": "vstack", "spacing": "s", "children": [
                    { "type": "text", "text": "Hi", "style": "title", "tone": "default" },
                    { "type": "divider" }
                ]}]
            })
        );
        let back: Screen = serde_json::from_value(value).unwrap();
        assert_eq!(back, screen);
    }

    #[test]
    fn defaults_apply_when_props_are_missing() {
        let c: Component = serde_json::from_value(json!({ "type": "text", "text": "x" })).unwrap();
        assert_eq!(
            c,
            Component::Text {
                id: None,
                text: "x".to_owned(),
                style: TextStyle::Body,
                tone: TextTone::Default
            }
        );
    }
}
