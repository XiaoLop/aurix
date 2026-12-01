use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use super::valid_id;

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
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Control {
    Text {
        id: String,
        spans: Vec<TextSpan>,
    },
    Code {
        id: String,
        label: String,
        code: String,
    },
    Input {
        id: String,
        label: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        multiline: bool,
    },
    Select {
        id: String,
        label: String,
        value: String,
        options: Vec<Choice>,
    },
    Image {
        id: String,
        label: String,
        png: Vec<u8>,
    },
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
        }
    }
}

impl View {
    pub(super) fn valid(&self) -> bool {
        if self.title.trim().is_empty() || self.controls.len() > 64 || self.actions.len() > 12 {
            return false;
        }
        let mut ids = HashSet::new();
        let controls_valid = self.controls.iter().all(|control| {
            valid_id(control.id())
                && ids.insert(control.id())
                && match control {
                    Control::Select { value, options, .. } => {
                        let mut choices = HashSet::new();
                        options.len() <= 100
                            && options.iter().any(|choice| choice.value == *value)
                            && options.iter().all(|choice| {
                                !choice.label.trim().is_empty() && choices.insert(&choice.value)
                            })
                    }
                    Control::Image { png, .. } => !png.is_empty() && png.len() <= 1024 * 1024,
                    _ => true,
                }
        });
        ids.clear();
        controls_valid
            && self.actions.iter().all(|button| {
                valid_id(&button.id) && ids.insert(&button.id) && !button.label.trim().is_empty()
            })
    }
}
