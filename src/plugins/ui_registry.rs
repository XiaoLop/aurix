use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

use aurix_plugin_sdk::{PluginUi, RpcEvent, RpcTask, TaskSender, egui::Context, serde_json::Value};

mod qrcode;

pub type UiFactory = fn() -> Box<dyn PluginUi>;
pub type RustBackend = fn(&str, Value, &TaskSender<RpcEvent>) -> Result<Value, String>;

#[derive(Default, Clone)]
pub struct UiRegistry {
    factories: HashMap<String, UiFactory>,
    backends: HashMap<String, RustBackend>,
}

impl UiRegistry {
    pub fn built_in() -> Self {
        let mut registry = Self::default();
        registry.register("aurix.translation", aurix_plugin_translation::create);
        registry.register("aurix.qrcode", qrcode::create);
        registry
    }

    pub fn register(&mut self, id: &str, factory: UiFactory) {
        self.factories.insert(id.into(), factory);
    }

    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "entry point for linked Rust backends")
    )]
    pub fn register_backend(&mut self, id: &str, backend: RustBackend) {
        self.backends.insert(id.into(), backend);
    }

    pub(super) fn factory(&self, id: &str) -> Option<UiFactory> {
        self.factories.get(id).copied()
    }

    pub(super) fn has_backend(&self, id: &str) -> bool {
        self.backends.contains_key(id)
    }

    pub(super) fn call(
        &self,
        plugin: &str,
        method: &str,
        params: Value,
        ctx: Context,
    ) -> Result<RpcTask, String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let handler = *self.backends.get(plugin).ok_or("找不到 Rust 插件后端。")?;
        let method = method.to_owned();
        let (task, tx) = RpcTask::channel(
            format!("rust-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
            ctx,
        );
        std::thread::Builder::new()
            .name(format!("plugin-{plugin}"))
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handler(&method, params, &tx)
                }));
                let event = if tx.is_cancelled() {
                    RpcEvent::Cancelled
                } else {
                    match outcome {
                        Ok(Ok(data)) => RpcEvent::Success(data),
                        Ok(Err(error)) => RpcEvent::Error(error),
                        Err(_) => RpcEvent::Error("Rust 插件执行失败。".into()),
                    }
                };
                tx.send(event);
            })
            .map_err(|error| format!("无法启动插件任务：{error}"))?;
        Ok(task)
    }
}
