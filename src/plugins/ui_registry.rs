use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
    sync::{Arc, Mutex, OnceLock, Weak, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

use aurix_plugin_sdk::{
    PluginUi, RpcEvent, RpcTask, TaskSender, ToastSender, egui::Context, serde_json::Value,
};

mod qrcode;

pub type UiFactory = fn() -> Box<dyn PluginUi>;
pub type RustBackend = fn(&str, Value, &TaskSender<RpcEvent>) -> Result<Value, String>;

#[derive(Default, Clone)]
pub struct UiRegistry {
    tasks: Arc<Mutex<Vec<(String, Weak<AtomicBool>)>>>,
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
        toast: ToastSender,
    ) -> Result<RpcTask, String> {
        self.dispatch(
            plugin,
            method.to_owned(),
            params,
            ctx,
            toast,
            Duration::from_secs(60),
        )
    }

    pub(super) fn retire(&self, ids: Option<&[&str]>) {
        self.tasks.lock().unwrap().retain(|(id, flag)| {
            let Some(flag) = flag.upgrade() else {
                return false;
            };
            if ids.is_none_or(|ids| ids.contains(&id.as_str())) {
                flag.store(true, Ordering::Release);
                return false;
            }
            true
        });
    }

    fn dispatch(
        &self,
        plugin: &str,
        method: String,
        params: Value,
        ctx: Context,
        toast: ToastSender,
        timeout: Duration,
    ) -> Result<RpcTask, String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let handler = *self.backends.get(plugin).ok_or("找不到 Rust 插件后端。")?;
        let id = format!("rust-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let (task, tx) = RpcTask::channel(id.clone(), ctx.clone());
        let (intermediate, progress) = RpcTask::channel(id, ctx);
        let mut tasks = self.tasks.lock().unwrap();
        tasks.retain(|(_, flag)| flag.strong_count() > 0);
        tasks.push((plugin.into(), Arc::downgrade(&tx.cancellation())));
        drop(tasks);
        let deadline = Instant::now() + timeout;
        let cancelled = tx.cancellation();
        let progress = if toast.enabled() {
            let stopped = cancelled.clone();
            let finished = progress.cancellation();
            progress.with_toast(ToastSender::new(move |request| {
                !stopped.load(Ordering::Acquire)
                    && !finished.load(Ordering::Acquire)
                    && Instant::now() < deadline
                    && toast.send(request)
            }))
        } else {
            progress
        };
        // Bound supervisors too, including jobs whose handler ignores cancellation.
        let permit = Permit::reserve()?;
        let running = Arc::new(permit);
        let hold = running.clone();
        executor()?
            .try_send(Box::new(move || {
                let _hold = hold;
                if cancelled.load(Ordering::Acquire)
                    || Instant::now() >= deadline
                    || progress.is_cancelled()
                {
                    return;
                }
                let event = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handler(&method, params, &progress)
                })) {
                    Ok(Ok(data)) => RpcEvent::Success(data),
                    Ok(Err(error)) => RpcEvent::Error(error),
                    Err(_) => RpcEvent::Error("Rust 插件执行失败。".into()),
                };
                progress.send(event);
            }))
            .map_err(|_| "Rust 插件繁忙，请稍后重试。")?;
        std::thread::Builder::new()
            .name("plugin-deadline".into())
            .spawn(move || {
                let _permit = running;
                loop {
                    if tx.is_cancelled() {
                        tx.send(RpcEvent::Cancelled);
                        break;
                    }
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        tx.send(RpcEvent::Error("Rust 插件调用超时。".into()));
                        break;
                    }
                    match intermediate
                        .events
                        .recv_timeout(left.min(Duration::from_millis(20)))
                    {
                        Ok(event) => {
                            if tx.is_cancelled() || Instant::now() >= deadline {
                                continue;
                            }
                            let done =
                                !matches!(event, RpcEvent::Progress(_) | RpcEvent::Stream(_));
                            tx.send(event);
                            if done {
                                break;
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => (),
                        Err(_) => {
                            tx.send(if tx.is_cancelled() {
                                RpcEvent::Cancelled
                            } else {
                                RpcEvent::Error("Rust 插件超时或已停止。".into())
                            });
                            break;
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(task)
    }
}

struct Permit;
static ACTIVE: AtomicU64 = AtomicU64::new(0);
impl Permit {
    fn reserve() -> Result<Self, String> {
        ACTIVE
            .try_update(Ordering::AcqRel, Ordering::Relaxed, |n| {
                (n < 18).then_some(n + 1)
            })
            .map(|_| Self)
            .map_err(|_| "Rust 插件繁忙，请稍后重试。".into())
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Release);
    }
}
type Job = Box<dyn FnOnce() + Send>;
fn executor() -> Result<&'static mpsc::SyncSender<Job>, String> {
    static POOL: OnceLock<Result<mpsc::SyncSender<Job>, String>> = OnceLock::new();
    POOL.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Job>(16);
        let rx = Arc::new(Mutex::new(rx));
        for i in 0..2 {
            let rx = rx.clone();
            std::thread::Builder::new()
                .name(format!("rust-plugin-{i}"))
                .spawn(move || {
                    loop {
                        let job = rx.lock().unwrap().recv();
                        match job {
                            Ok(job) => job(),
                            Err(_) => return,
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
        }
        Ok(tx)
    })
    .as_ref()
    .map_err(Clone::clone)
}

#[test]
fn a2_rust_timeout_and_retire_cancel_handlers() {
    let mut ui = UiRegistry::default();
    ui.register_backend("test", |_, _, tx| {
        while !tx.is_cancelled() {
            std::thread::sleep(Duration::from_millis(5))
        }
        Ok(Value::Null)
    });
    for retire in [false, true] {
        let task = ui
            .dispatch(
                "test",
                String::new(),
                Value::Null,
                Default::default(),
                ToastSender::default(),
                Duration::from_millis(if retire { 1000 } else { 40 }),
            )
            .unwrap();
        if retire {
            ui.retire(Some(&["test"]))
        }
        let result = task.events.recv_timeout(Duration::from_secs(2)).unwrap();
        if retire {
            assert_eq!(result, RpcEvent::Cancelled)
        } else {
            assert!(matches!(result, RpcEvent::Error(_)))
        }
        assert!(
            task.events
                .recv_timeout(Duration::from_millis(100))
                .is_err()
        );
    }
}
