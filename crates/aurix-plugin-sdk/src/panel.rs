use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::valid_id;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelAction {
    pub panel_id: String,
    pub action_id: String,
    pub fields: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct View {
    pub title: String,
    #[serde(default)]
    pub width: Option<u16>,
    #[serde(default)]
    pub height: Option<u16>,
    pub controls: Vec<Control>,
    #[serde(default)]
    pub actions: Vec<ActionButton>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Control {
    Text {
        id: String,
        #[serde(flatten)]
        style: Style,
        spans: Vec<TextSpan>,
    },
    Code {
        id: String,
        #[serde(flatten)]
        style: Style,
        label: String,
        code: String,
    },
    Input {
        id: String,
        #[serde(flatten)]
        style: Style,
        label: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        multiline: bool,
        #[serde(rename = "onChange")]
        on_change: Option<ChangeAction>,
    },
    Select {
        id: String,
        #[serde(flatten)]
        style: Style,
        label: String,
        value: String,
        options: Vec<Choice>,
        #[serde(rename = "onChange")]
        on_change: Option<ChangeAction>,
    },
    Image {
        id: String,
        #[serde(flatten)]
        style: Style,
        label: String,
        png: Vec<u8>,
    },
    Row(Container),
    Column(Container),
    Card(Container),
    ScrollArea(Container),
}

#[derive(Debug, Deserialize)]
pub struct Container {
    pub id: String,
    #[serde(flatten)]
    pub style: Style,
    #[serde(default)]
    pub children: Vec<Control>,
    pub gap: Option<u8>,
    pub padding: Option<u8>,
    pub weight: Option<f32>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Style {
    pub tone: Option<Tone>,
    pub size: Option<Size>,
    pub monospace: Option<bool>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Default,
    Accent,
    Muted,
    Success,
    Warning,
    Danger,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Small,
    Normal,
    Large,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeAction {
    pub action_id: String,
    #[serde(default = "default_debounce")]
    pub debounce_ms: u16,
}

fn default_debounce() -> u16 {
    250
}

#[derive(Debug, Deserialize)]
pub struct TextSpan {
    pub text: String,
    #[serde(default)]
    pub strong: bool,
    #[serde(default)]
    pub italic: bool,
}

#[derive(Debug, Deserialize)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Deserialize)]
pub struct ActionButton {
    pub id: String,
    pub label: String,
}

impl Control {
    pub fn id(&self) -> &str {
        match self {
            Self::Text { id, .. }
            | Self::Code { id, .. }
            | Self::Input { id, .. }
            | Self::Select { id, .. }
            | Self::Image { id, .. } => id,
            Self::Row(c) | Self::Column(c) | Self::Card(c) | Self::ScrollArea(c) => &c.id,
        }
    }

    pub fn container(&self) -> Option<&Container> {
        match self {
            Self::Row(c) | Self::Column(c) | Self::Card(c) | Self::ScrollArea(c) => Some(c),
            _ => None,
        }
    }

    pub fn style(&self) -> &Style {
        match self {
            Self::Text { style, .. }
            | Self::Code { style, .. }
            | Self::Input { style, .. }
            | Self::Select { style, .. }
            | Self::Image { style, .. } => style,
            Self::Row(c) | Self::Column(c) | Self::Card(c) | Self::ScrollArea(c) => &c.style,
        }
    }

    pub fn change_action(&self) -> Option<&ChangeAction> {
        match self {
            Self::Input { on_change, .. } | Self::Select { on_change, .. } => on_change.as_ref(),
            _ => None,
        }
    }

    fn valid<'a>(&'a self, depth: usize, ids: &mut HashSet<&'a str>) -> bool {
        if depth > 12 || ids.len() >= 64 || !valid_id(self.id()) || !ids.insert(self.id()) {
            return false;
        }
        if !self
            .change_action()
            .is_none_or(|change| valid_id(&change.action_id) && change.debounce_ms <= 5000)
        {
            return false;
        }
        if let Some(container) = self.container() {
            return container.gap.is_none_or(|gap| gap <= 32)
                && container.padding.is_none_or(|padding| padding <= 32)
                && container
                    .weight
                    .is_none_or(|weight| weight.is_finite() && weight > 0.0 && weight <= 100.0)
                && container
                    .children
                    .iter()
                    .all(|child| child.valid(depth + 1, ids));
        }
        match self {
            Self::Select { value, options, .. } => {
                let mut choices = HashSet::new();
                options.len() <= 100
                    && options.iter().any(|choice| choice.value == *value)
                    && options.iter().all(|choice| {
                        !choice.label.trim().is_empty() && choices.insert(&choice.value)
                    })
            }
            Self::Image { png, .. } => !png.is_empty() && png.len() <= 1024 * 1024,
            _ => true,
        }
    }
}

impl View {
    pub fn valid(&self) -> bool {
        if self.title.trim().is_empty() || self.controls.len() > 64 || self.actions.len() > 12 {
            return false;
        }
        let mut ids = HashSet::new();
        let controls_valid = self
            .controls
            .iter()
            .all(|control| control.valid(0, &mut ids));
        ids.clear();
        controls_valid
            && self.actions.iter().all(|button| {
                valid_id(&button.id) && ids.insert(&button.id) && !button.label.trim().is_empty()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nested_views_reuse_the_legacy_format_and_validate_change_actions() {
        let view = |child| {
            serde_json::from_value::<View>(json!({
                "title": "Example",
                "controls": [
                    {"type":"input", "id":"legacy", "label":"Legacy"},
                    {"type":"card", "id":"form", "children":[
                        {"type":"scrollArea", "id":"area", "children":[child]}
                    ]}
                ]
            }))
            .unwrap()
        };
        let input = |id, action| {
            json!({
                "type":"input", "id":id, "label":"New", "tone":"accent",
                "onChange": {"actionId":action}
            })
        };
        let valid = view(input("nested", "filter"));
        assert!(valid.valid());
        let card = valid.controls[1].container().unwrap();
        let scroll = card.children[0].container().unwrap();
        assert_eq!(scroll.children[0].change_action().unwrap().debounce_ms, 250);
        assert!(!view(input("legacy", "filter")).valid());
        assert!(!view(input("new", "invalid/action")).valid());
    }
}
