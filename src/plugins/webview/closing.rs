//! Closing is negotiated while the controller, pipe and RPC worker are still live.
use super::*;
use std::time::Instant;

pub(crate) enum Open {
    Other,
    Started,
    Pending(mpsc::Receiver<()>),
}

pub(super) struct Replacement {
    pub id: CommandId,
    pub query: String,
    pub revision: u64,
    pub started: mpsc::Sender<()>,
}

#[derive(Default)]
pub(super) struct Closing {
    subscribed: bool,
    deciding_timeout: bool,
    sequence: u32,
    pending: Option<Pending>,
    // Only an approved replacement may survive the old thread's termination.
    pub approved: Option<Replacement>,
    started: Option<mpsc::Sender<()>>,
}

struct Pending {
    deadline: Instant,
    sent: bool,
    replacement: Option<Replacement>,
}

impl Closing {
    #[cfg(test)]
    pub(super) fn expire_sent_request(&mut self) {
        let pending = self.pending.as_mut().unwrap();
        assert!(pending.sent);
        pending.deadline = Instant::now();
    }

    pub fn new(started: Option<mpsc::Sender<()>>) -> Self {
        Self {
            started,
            ..Default::default()
        }
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.approved.is_some() || self.deciding_timeout
    }
    fn matches(&self, id: u32) -> bool {
        id == self.sequence
            && self
                .pending
                .as_ref()
                .is_some_and(|p| p.sent && Instant::now() < p.deadline)
    }
}

impl Panel {
    pub(super) fn request_close(&mut self, replacement: Option<Replacement>, ctx: &Context) {
        if self.closing.busy() || self.stop.load(Ordering::Acquire) {
            return;
        }
        self.closing.sequence = self
            .closing
            .sequence
            .checked_add(1)
            .expect("close id exhausted");
        self.closing.pending = Some(Pending {
            deadline: Instant::now() + Duration::from_secs(60),
            sent: false,
            replacement,
        });
        ctx.request_repaint();
    }

    fn approve_close(&mut self) {
        let replacement = self.closing.pending.take().and_then(|p| p.replacement);
        self.close();
        self.closing.approved = replacement;
    }

    pub(super) fn close_event(
        &mut self,
        req: &Request,
        ctx: &Context,
        notices: &mut Vec<String>,
    ) -> bool {
        match req.method.as_str() {
            "$mounted" => {
                if let Some(tx) = self.closing.started.take() {
                    let _ = tx.send(());
                }
            }
            "$watchClose" => self.closing.subscribed = true,
            "$unwatchClose" => self.closing.subscribed = false,
            "$close" => self.request_close(None, ctx),
            "$resumeClose" if req.id == self.closing.sequence => {
                self.closing.deciding_timeout = false;
            }
            "$allowClose" | "$keepOpen" | "$closeError" => {
                if self.closing.matches(req.id) {
                    if req.method == "$allowClose" && self.task.is_none() {
                        self.approve_close();
                    } else {
                        self.closing.pending = None;
                        if req.method != "$keepOpen" {
                            notices.push("关闭未完成，已保留插件窗口".into());
                        }
                    }
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn poll_close(&mut self, ctx: &Context) {
        let Some(pending) = self.closing.pending.as_ref() else {
            return;
        };
        let remaining = pending.deadline.saturating_duration_since(Instant::now());
        let id = self.closing.sequence;
        if remaining.is_zero() {
            self.closing.pending = None;
            self.closing.deciding_timeout = true;
            self.send(id, "abortClose", Value::Null);
            return;
        }
        ctx.request_repaint_after(remaining);
        if pending.sent {
            return;
        }
        if !self.closing.subscribed {
            self.approve_close();
            return;
        }
        if self.task.is_some() || self.delivery.as_ref().is_some_and(Delivery::in_flight) {
            return;
        }
        let reason = if pending.replacement.is_some() {
            "replace"
        } else {
            "close"
        };
        self.closing.pending.as_mut().unwrap().sent = true;
        self.send(id, "beforeClose", json!({"reason":reason}));
    }
}

#[test]
fn only_current_sent_close_can_commit() {
    let mut c = Closing {
        sequence: 3,
        pending: Some(Pending {
            deadline: Instant::now() + Duration::from_secs(10),
            sent: false,
            replacement: None,
        }),
        ..Default::default()
    };
    assert!(!c.matches(3));
    c.pending.as_mut().unwrap().sent = true;
    assert!(!c.matches(2));
    assert!(c.matches(3));
    c.pending.as_mut().unwrap().deadline = Instant::now();
    assert!(!c.matches(3));
    c.pending = None;
    assert!(!c.matches(3));
}
