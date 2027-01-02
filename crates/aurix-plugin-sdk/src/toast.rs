//! Desktop feedback. The host owns the window, timing and animation.
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ToastKind {
    Success,
    Info,
    Warning,
    Error,
    Color,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ToastRequest {
    pub kind: ToastKind,
    pub title: String,
    pub detail: Option<String>,
}

/// A disabled sender silently rejects requests so optional feedback never fails a command.
#[derive(Default, Clone)]
pub struct ToastSender(Option<Arc<dyn Fn(ToastRequest) -> bool + Send + Sync>>);

impl ToastSender {
    pub fn new(send: impl Fn(ToastRequest) -> bool + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(send)))
    }

    pub fn enabled(&self) -> bool {
        self.0.is_some()
    }

    pub fn send(&self, mut request: ToastRequest) -> bool {
        let Some(send) = &self.0 else { return false };
        fn valid(text: &str, max: usize) -> bool {
            text.chars().count() <= max && !text.chars().any(char::is_control)
        }
        if !valid(&request.title, 80)
            || request.title.trim().is_empty()
            || request.detail.as_deref().is_some_and(|s| !valid(s, 160))
        {
            return false;
        }
        request.title = request.title.trim().to_owned();
        request.detail = request.detail.filter(|s| !s.trim().is_empty());
        if request.kind == ToastKind::Color && request.detail.is_none() {
            return false;
        }
        send(request)
    }

    pub fn show(&self, kind: ToastKind, title: impl Into<String>, detail: Option<String>) -> bool {
        self.send(ToastRequest {
            kind,
            title: title.into(),
            detail,
        })
    }

    pub fn success(&self, title: impl Into<String>) -> bool {
        self.show(ToastKind::Success, title, None)
    }

    pub fn info(&self, title: impl Into<String>) -> bool {
        self.show(ToastKind::Info, title, None)
    }

    pub fn warning(&self, title: impl Into<String>) -> bool {
        self.show(ToastKind::Warning, title, None)
    }

    pub fn error(&self, title: impl Into<String>) -> bool {
        self.show(ToastKind::Error, title, None)
    }

    pub fn color(&self, title: impl Into<String>, value: impl Into<String>) -> bool {
        self.show(ToastKind::Color, title, Some(value.into()))
    }
}
