//! Ordered command delivery for one WebView. RPC request IDs have a separate namespace.
use super::*;
use std::{collections::VecDeque, time::Instant};

const QUEUE_LIMIT: usize = 8;
const ACK_TIMEOUT: Duration = Duration::from_secs(60);

struct Pending {
    id: u32,
    command: CommandId,
    data: Value,
}

pub(super) struct Delivery {
    pub window: String,
    instance: String,
    sequence: u32,
    queue: VecDeque<Pending>,
    // The initial command is already in the injected SDK. Its acknowledgement
    // means the router has mounted and subscribed, not just DOMContentLoaded.
    waiting: Option<(u32, CommandId)>,
    deadline: Option<Instant>,
}

impl Delivery {
    pub fn new(
        window: &WebWindow,
        command: &CommandId,
        init: &mut Value,
        route: &str,
    ) -> Result<Self, String> {
        let instance = guid()?;
        let this = Self {
            window: window.id.clone(),
            instance,
            sequence: 1,
            queue: VecDeque::new(),
            waiting: (window.instance == InstancePolicy::Single).then(|| (1, command.clone())),
            deadline: (window.instance == InstancePolicy::Single)
                .then(|| Instant::now() + ACK_TIMEOUT),
        };
        this.set_target(init, 1, route);
        Ok(this)
    }

    fn set_target(&self, data: &mut Value, id: u32, route: &str) {
        data["deliveryId"] = json!(id);
        data["windowId"] = json!(self.window);
        data["instanceId"] = json!(self.instance);
        data["route"] = json!(route);
    }

    pub fn enqueue(&mut self, command: &CommandId, route: &str, query: &str) -> Result<(), String> {
        if self.waiting.is_some() && self.deadline.is_none() {
            return Err("插件窗口未响应，请检查窗口后重试".into());
        }
        if self.queue.len() >= QUEUE_LIMIT {
            return Err("插件窗口命令队列已满，请稍后重试".into());
        }
        self.sequence = self.sequence.checked_add(1).ok_or("请重新打开插件窗口")?;
        let mut data = json!({"command":command.command, "query":query});
        self.set_target(&mut data, self.sequence, route);
        // Reserve space for the envelope even for heavily escaped input.
        if data.to_string().len() + 128 > MAX {
            return Err("WebView 命令过大".into());
        }
        self.queue.push_back(Pending {
            id: self.sequence,
            command: command.clone(),
            data,
        });
        Ok(())
    }

    pub fn acknowledge(
        &mut self,
        id: u32,
        method: &str,
        current: &mut CommandId,
    ) -> Option<&'static str> {
        let (expected, _) = self.waiting.as_ref()?;
        if id != *expected || (id == 1) != (method == "$ready") {
            return None;
        }
        let (_, command) = self.waiting.take()?;
        self.deadline = None;
        match method {
            "$accept" => *current = command,
            "$failed" => return Some("插件未能处理新命令，已保留原命令"),
            _ => {}
        }
        None
    }

    pub fn in_flight(&self) -> bool {
        self.waiting.as_ref().is_some_and(|(id, _)| *id != 1)
    }
    pub fn next(&mut self) -> Option<Value> {
        if self.waiting.is_some() {
            return None;
        }
        let Pending { id, command, data } = self.queue.pop_front()?;
        self.waiting = Some((id, command));
        self.deadline = Some(Instant::now() + ACK_TIMEOUT);
        Some(data)
    }

    pub fn check_timeout(&mut self, ctx: &Context) -> Option<&'static str> {
        let remaining = self.deadline?.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            // Preserve the document. Only the original acknowledgement can unblock
            // this instance. Never replay a command whose outcome is unknown.
            self.deadline = None;
            self.queue.clear();
            return Some("插件窗口确认超时，结果未知，已取消尚未发送的命令");
        }
        ctx.request_repaint_after(remaining);
        None
    }
}

#[test]
fn timeout_preserves_instance_and_never_replays_pending_work() {
    let registry = Registry::default();
    let mut current = registry.command_id("tools", "open");
    let window = serde_json::from_value(json!({"id":"editor"})).unwrap();
    let mut delivery = Delivery::new(&window, &current, &mut json!({}), "/").unwrap();
    for _ in 0..QUEUE_LIMIT {
        delivery.enqueue(&current, "/", "queued").unwrap();
    }
    assert!(delivery.enqueue(&current, "/", "full").is_err());
    delivery.deadline = Some(Instant::now());
    let ctx = Context::default();
    assert!(delivery.check_timeout(&ctx).is_some());
    assert!(delivery.check_timeout(&ctx).is_none());
    assert!(delivery.enqueue(&current, "/", "late").is_err());
    delivery.acknowledge(1, "$ready", &mut current);
    assert!(delivery.next().is_none());
    delivery.enqueue(&current, "/", "new").unwrap();
    assert_eq!(delivery.next().unwrap()["query"], "new");
}
