//! Screen envelope (`docs/12-server-driven-ui.md` §4.1) and capability filtering (§9).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{capabilities::Capabilities, components::Component, values::Key};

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
    /// For sheets: allowed heights. iOS detents; web uses a side panel ≥ 900 px, a bottom sheet below.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detents: Vec<Detent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<Refresh>,
    /// Toolbar items (usually `icon_button`s).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub toolbar: Vec<Component>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body: Vec<Component>,
    /// Sticky components below the body, e.g. a primary button.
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
    /// Replace the current screen in place (same navigation depth).
    Replace,
    /// Clear the stack and show this screen at its root.
    Root,
}

/// Sheet heights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Detent {
    Medium,
    Large,
}

/// When the client refetches the screen (§8).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Refresh {
    /// Refetch (stale-while-revalidate) every time the screen appears.
    #[serde(default, skip_serializing_if = "crate::actions::is_false")]
    pub on_appear: bool,
    /// Invalidation keys this screen depends on; an `ActionResult.invalidate` or `refresh` action
    /// naming any of them refetches the screen if visible.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Key>,
}

impl Screen {
    /// Adapts the screen to what the client declared (§9 rule 2): islands it does not implement are
    /// replaced by their (adapted) fallback. Every 1.0 component and action is known to every
    /// supported client, so nothing else changes in 1.0; components added in 1.x hook in here.
    pub fn for_client(mut self, caps: &Capabilities) -> Self {
        for c in self
            .toolbar
            .iter_mut()
            .chain(self.body.iter_mut())
            .chain(self.footer.iter_mut())
        {
            adapt(c, caps);
        }
        self
    }

    /// Every component in toolbar, body and footer, depth first (including island fallbacks).
    pub fn walk(&self) -> Vec<&Component> {
        let mut out = Vec::new();
        let mut stack: Vec<&Component> = self
            .toolbar
            .iter()
            .chain(self.body.iter())
            .chain(self.footer.iter())
            .rev()
            .collect();
        while let Some(c) = stack.pop() {
            out.push(c);
            stack.extend(c.children().into_iter().rev());
        }
        out
    }
}

/// Replaces undeclared islands by their fallback, recursively.
pub fn adapt(c: &mut Component, caps: &Capabilities) {
    loop {
        let replacement = match c {
            Component::Native(n) if !caps.has_island(n.island.kind()) => (*n.fallback).clone(),
            _ => break,
        };
        *c = replacement;
    }
    for child in c.children_mut() {
        adapt(child, caps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        components::{Banner, Stack, Text, Tone},
        islands::{GridLocatorProps, Island, IslandKind, Native},
    };
    use serde_json::json;

    fn locator() -> Component {
        Component::Native(Native {
            id: Some("map".into()),
            island: Island::GridLocator(GridLocatorProps { x: 0, y: 0 }),
            fallback: Box::new(Component::Banner(Banner {
                id: None,
                tone: Tone::Info,
                title: None,
                text: "Tile 0, 0".into(),
                button: None,
            })),
        })
    }

    fn screen() -> Screen {
        Screen {
            bui: crate::BUI_VERSION.into(),
            id: "t".into(),
            route: "/t".into(),
            title: None,
            presentation: Presentation::Push,
            detents: vec![],
            refresh: None,
            toolbar: vec![],
            body: vec![Component::VStack(Stack {
                children: vec![locator()],
                ..Stack::default()
            })],
            footer: vec![],
        }
    }

    #[test]
    fn undeclared_islands_become_their_fallback() {
        let s = screen().for_client(&Capabilities::baseline());
        let v = serde_json::to_value(&s.body[0]).unwrap();
        assert_eq!(
            v["children"][0],
            json!({ "type": "banner", "tone": "info", "text": "Tile 0, 0" })
        );
        assert!(s.walk().iter().all(|c| c.is_core()));
    }

    #[test]
    fn declared_islands_are_kept() {
        let mut caps = Capabilities::baseline();
        caps.islands.insert(IslandKind::GridLocator);
        assert_eq!(screen().for_client(&caps), screen());
    }

    #[test]
    fn walk_visits_every_component_in_order() {
        let mut s = screen();
        s.footer.push(Component::Text(Text {
            text: "f".into(),
            ..Text::default()
        }));
        let names: Vec<_> = s.walk().iter().map(|c| c.type_name()).collect();
        assert_eq!(names, ["vstack", "native", "banner", "text"]);
    }
}
