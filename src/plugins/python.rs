#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use aurix_plugin_sdk::{
    PanelTask as Task, RpcEvent, RpcTask, TaskEvent, ToastRequest, ToastSender,
};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
        },
    },
};

use super::{
    Attachment, Plugin, PluginConfig,
    panel::{PanelAction, View},
    preferences::Payload,
};

const VERSION: u32 = 2;
const TIMEOUT: Duration = Duration::from_secs(60);
const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const MAX_LINE: u64 = 8 * 1024 * 1024;
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

enum WorkerEvent {
    Legacy(TaskEvent),
    Stream(Value),
    RpcResult(Value),
}

impl WorkerEvent {
    fn legacy(self) -> TaskEvent {
        match self {
            Self::Legacy(event) => event,
            _ => TaskEvent::Error("Python 返回了意外的 RPC 响应。".into()),
        }
    }

    fn rpc(self) -> RpcEvent {
        match self {
            Self::Legacy(TaskEvent::Progress(message)) => RpcEvent::Progress(message),
            Self::Legacy(TaskEvent::Error(message)) => RpcEvent::Error(message),
            Self::Legacy(TaskEvent::Cancelled) => RpcEvent::Cancelled,
            Self::Legacy(_) => RpcEvent::Error("Python 返回了意外的面板响应。".into()),
            Self::Stream(chunk) => RpcEvent::Stream(chunk),
            Self::RpcResult(data) => RpcEvent::Success(data),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    can_toast: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    configuration: Option<Payload>,
    version: u32,
    request_id: String,
    command_id: String,
    attachments: Vec<Input>,
    input: String,
    params: Value,
    #[serde(flatten)]
    kind: RequestKind,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(super) enum RequestKind {
    Invoke,
    #[serde(skip)]
    Preview,
    Action {
        action: PanelAction,
    },
    Rpc {
        method: String,
    },
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Input {
    Text {
        text: String,
    },
    File {
        path: PathBuf,
    },
    Image {
        path: PathBuf,
    },
    Window {
        title: String,
        #[serde(rename = "appId")]
        app_id: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    request_id: String,
    #[serde(flatten)]
    message: Message,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Message {
    Toast { toast: ToastRequest },
    Progress { message: String },
    View { view: View },
    Result { text: String },
    Error { message: String },
    Stream { chunk: Value },
    RpcResult { data: Value },
}

#[derive(Default)]
pub(super) struct WorkerPool {
    queues: Mutex<HashMap<String, WorkerQueue>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

struct WorkerQueue {
    requests: Arc<Inbox>,
    wake: mpsc::SyncSender<()>,
    retired: Arc<AtomicBool>,
}

impl Drop for WorkerQueue {
    fn drop(&mut self) {
        self.retired.store(true, Ordering::Relaxed);
    }
}

impl WorkerPool {
    pub(super) fn start(
        &self,
        plugin: &Plugin,
        plugin_root: &Path,
        invocation: Invocation,
        ctx: Context,
    ) -> Result<Task, String> {
        self.start_request(plugin, plugin_root, invocation, ctx, WorkerEvent::legacy)
    }

    pub(super) fn rpc(
        &self,
        plugin: &Plugin,
        plugin_root: &Path,
        invocation: Invocation,
        ctx: Context,
    ) -> Result<RpcTask, String> {
        self.start_request(plugin, plugin_root, invocation, ctx, WorkerEvent::rpc)
    }

    fn start_request<E: Send + 'static>(
        &self,
        plugin: &Plugin,
        plugin_root: &Path,
        invocation: Invocation,
        ctx: Context,
        map: fn(WorkerEvent) -> E,
    ) -> Result<aurix_plugin_sdk::Task<E>, String> {
        let working_dir =
            super::resource_root().map_err(|error| format!("找不到应用目录：{error}"))?;
        let interpreter = interpreter(&working_dir);
        if !interpreter.is_absolute() || !interpreter.is_file() {
            let help = if cfg!(feature = "packaged") {
                "请重新安装 AURIX，或检查 AURIX_PYTHON 设置。"
            } else {
                "请按 README 设置项目虚拟环境，或将 AURIX_PYTHON 设为解释器的绝对路径。"
            };
            return Err(format!(
                "找不到 Python 解释器：{}。{help}",
                interpreter.display()
            ));
        }
        let data_dir = crate::platform::data_dir();
        let legacy = PluginConfig::new(
            data_dir.as_deref(),
            plugin_root.parent().unwrap_or(&working_dir),
        );
        let mut payload = plugin.prefs.payload(&plugin.manifest)?;
        if plugin.manifest.id == "translation"
            && !plugin.prefs.migrated()
            && plugin
                .manifest
                .settings
                .iter()
                .any(|f| f.key == "volcanoKey")
        {
            let old = legacy
                .legacy()
                .map_err(|_| "旧翻译配置不可读，请在设置中填写新值。")?;
            for (k, v) in [
                ("volcanoKey", old.volcano),
                ("azureKey", old.azure),
                ("azureRegion", old.region),
            ] {
                if let Some(v) = v {
                    if k != "azureRegion" {
                        payload.sensitive.push(v.clone())
                    }
                    payload.settings.insert(k.into(), Value::String(v));
                }
            }
        }
        let super::Backend::Python {
            timeout,
            idle_timeout,
            ..
        } = plugin.manifest.backend
        else {
            return Err("缺少 Python 后端。".into());
        };
        self.submit(
            plugin.manifest.id.clone(),
            Execution {
                launch: Launch {
                    interpreter,
                    packages: plugin.packages.clone(),
                    working_dir,
                    entry: plugin.entry.clone().ok_or("缺少 Python 插件入口。")?,
                    payload,
                    log_path: data_dir
                        .map(|directory| super::plugin_log(&directory, &plugin.manifest.id)),
                    version: plugin.manifest.version.clone(),
                },
                invocation,
            },
            ctx,
            timeout.map(Duration::from_secs).unwrap_or(TIMEOUT),
            idle_timeout
                .map(Duration::from_secs)
                .unwrap_or(IDLE_TIMEOUT),
            map,
        )
    }

    pub(super) fn retire(&self, ids: Option<&[&str]>) {
        let mut queues = self.queues.lock().unwrap();
        match ids {
            Some(ids) => queues.retain(|id, _| !ids.contains(&id.as_str())),
            None => queues.clear(),
        }
    }

    fn submit<E: Send + 'static>(
        &self,
        plugin_id: String,
        execution: Execution,
        ctx: Context,
        timeout: Duration,
        idle_timeout: Duration,
        map: fn(WorkerEvent) -> E,
    ) -> Result<aurix_plugin_sdk::Task<E>, String> {
        let number = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
        let (task, sender) = aurix_plugin_sdk::Task::channel(number.to_string(), ctx);
        let pending = Pending {
            execution,
            number,
            cancel: sender.cancellation(),
            deadline: Instant::now() + timeout,
            notify: Box::new(move |event| sender.send(map(event))),
        };
        let mut queues = self.queues.lock().unwrap();

        if let Some(queue) = queues.get(&plugin_id) {
            queue.requests.enqueue(pending)?;
            let _ = queue.wake.try_send(());
            return Ok(task);
        }
        let requests = Arc::new(Inbox::default());
        requests.enqueue(pending)?;
        let (wake, rx) = mpsc::sync_channel(1);
        let retired = Arc::new(AtomicBool::new(false));
        let queue = WorkerQueue {
            requests: requests.clone(),
            wake,
            retired: retired.clone(),
        };
        let id = plugin_id.clone();
        let handle = thread::Builder::new()
            .name(format!("python-{id}"))
            .spawn(move || run_worker(&id, requests, rx, idle_timeout, &retired))
            .map_err(|error| format!("无法启动任务：{error}"))?;
        let mut threads = self.threads.lock().unwrap();
        threads.retain(|t| !t.is_finished());
        threads.push(handle);
        queues.insert(plugin_id, queue);
        Ok(task)
    }

    pub(super) fn crashed(&self) -> Vec<String> {
        self.queues
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, q)| q.requests.paused.load(Ordering::Acquire))
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub(super) fn stopped(&self) -> bool {
        self.threads
            .lock()
            .unwrap()
            .iter()
            .all(JoinHandle::is_finished)
    }

    fn shutdown(&self) {
        self.retire(None);
        for thread in self.threads.lock().unwrap().drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Default)]
struct Inbox {
    waiting: Mutex<std::collections::VecDeque<Pending>>,
    paused: AtomicBool,
}

impl Pending {
    fn preview(&self) -> bool {
        matches!(self.execution.invocation.kind, RequestKind::Preview)
    }
    fn cancel(&self) {
        (self.notify)(WorkerEvent::Legacy(TaskEvent::Cancelled))
    }
}

impl Inbox {
    fn enqueue(&self, pending: Pending) -> Result<(), String> {
        let mut items = self.waiting.lock().unwrap();
        if self.paused.load(Ordering::Acquire) {
            return Err("插件连续异常退出，请在插件设置中重试。".into());
        }
        // The launcher has one responsive session per command.
        items.retain(|old| {
            if old.cancel.load(Ordering::Relaxed)
                || (old.preview()
                    && pending.preview()
                    && old.execution.invocation.command_id
                        == pending.execution.invocation.command_id)
            {
                old.cancel();
                false
            } else {
                true
            }
        });
        if items.len() >= 16 {
            return Err("插件繁忙，请稍后重试。".into());
        }
        let index = if pending.preview() {
            items.len()
        } else {
            items
                .iter()
                .position(Pending::preview)
                .unwrap_or(items.len())
        };
        items.insert(index, pending);
        Ok(())
    }
}

// Cache only within this host process. Revalidate on restart, ABI change or file drift.
pub(super) fn prepare_packages(dir: &Path, cache: &Path, sha: &str) -> Result<(), String> {
    use std::sync::LazyLock;
    type Prepared = HashMap<PathBuf, (PathBuf, String, u64)>;
    static READY: LazyLock<Mutex<Prepared>> = LazyLock::new(Default::default);
    let root = super::resource_root().map_err(|e| e.to_string())?;
    let exe = interpreter(&root);
    if !exe.is_absolute() || !exe.is_file() {
        return Err("依赖准备失败，请检查 Python 解释器".into());
    }
    let previous = READY.lock().unwrap().get(cache).cloned();
    if let Some((path, digest, fingerprint)) = previous
        && path == exe
        && digest == sha
        && super::scanner::fingerprint(cache) == Ok(fingerprint)
    {
        return Ok(());
    }
    let runtime = root.join("python");
    let helper = if cfg!(feature = "packaged") {
        runtime.join("installer")
    } else {
        root.join(".venv/Lib/site-packages")
    };
    let sdk = if cfg!(feature = "packaged") {
        runtime.join("packages")
    } else {
        runtime
    };
    let mut cmd = Command::new(&exe);
    cmd.env_clear();
    for key in ["SystemRoot", "WINDIR", "TEMP", "TMP", "SystemDrive"] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let result = cmd.current_dir(&root).creation_flags(CREATE_NO_WINDOW)
        .args(["-I", "-S", "-B", "-X", "utf8", "-c",
            "import sys,runpy;sys.path.extend(sys.argv[1:3]);del sys.argv[1:3];runpy.run_module('xl_tools_runtime.wheels',run_name='__main__')"])
        .arg(sdk).arg(helper).arg(dir).arg(cache).output().map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(format!(
            "离线依赖校验失败，{}",
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    let fingerprint = super::scanner::fingerprint(cache)?;
    READY
        .lock()
        .unwrap()
        .insert(cache.to_owned(), (exe, sha.into(), fingerprint));
    Ok(())
}

fn interpreter(root: &Path) -> PathBuf {
    if let Some(path) = env::var_os("AURIX_PYTHON").or_else(|| env::var_os("XL_TOOLS_PYTHON")) {
        return PathBuf::from(path);
    }
    if cfg!(feature = "packaged") {
        root.join("python/python.exe")
    } else {
        root.join(".venv/Scripts/python.exe")
    }
}

#[derive(PartialEq, Eq)]
struct Launch {
    version: String,
    interpreter: PathBuf,
    packages: Option<PathBuf>,
    working_dir: PathBuf,
    entry: PathBuf,
    payload: Payload,
    log_path: Option<PathBuf>,
}

struct Execution {
    launch: Launch,
    invocation: Invocation,
}

pub(super) struct Invocation {
    pub toast: ToastSender,
    pub command_id: String,
    pub input: String,
    pub params: Value,
    pub attachments: Vec<Attachment>,
    pub kind: RequestKind,
}

struct Pending {
    execution: Execution,
    number: u64,
    cancel: Arc<AtomicBool>,
    deadline: Instant,
    notify: Box<dyn Fn(WorkerEvent) + Send>,
}

fn contains_secret(value: &Value, secrets: &[String]) -> bool {
    if secrets.is_empty() {
        return false;
    }
    let sensitive = |s: &str| secrets.iter().any(|key| !key.is_empty() && s.contains(key));
    match value {
        Value::String(s) => sensitive(s),
        Value::Array(items) => items.iter().any(|v| contains_secret(v, secrets)),
        Value::Object(items) => items.iter().any(|(k, v)| sensitive(k) || contains_secret(v, secrets)),
        _ => false,
    }
}

fn run_worker(
    plugin_id: &str,
    requests: Arc<Inbox>,
    wake: Receiver<()>,
    idle_timeout: Duration,
    retired: &AtomicBool,
) {
    let mut process = None;
    let mut crashes = std::collections::VecDeque::new();
    loop {
        let request = requests.waiting.lock().unwrap().pop_front();
        let Some(request) = request else {
            if retired.load(Ordering::Relaxed) {
                return;
            }
            if process.is_some() {
                match wake.recv_timeout(idle_timeout) {
                    Ok(()) => (),
                    Err(RecvTimeoutError::Timeout) => process = None,
                    Err(_) => return,
                }
            } else if wake.recv().is_err() {
                return;
            }
            continue;
        };
        if requests.paused.load(Ordering::Acquire) || retired.load(Ordering::Relaxed) {
            request.cancel();
            continue;
        }
        let payload = request.execution.launch.payload.clone();
        let notify = |event| {
            let event = match event {
                WorkerEvent::Legacy(TaskEvent::Error(e)) => {
                    WorkerEvent::Legacy(TaskEvent::Error(payload.redact(&e)))
                }
                WorkerEvent::Legacy(TaskEvent::Progress(e)) => {
                    WorkerEvent::Legacy(TaskEvent::Progress(payload.redact(&e)))
                }
                WorkerEvent::Stream(ref v) | WorkerEvent::RpcResult(ref v)
                    if contains_secret(v, &payload.sensitive) =>
                {
                    request.cancel.store(true, Ordering::Relaxed);
                    WorkerEvent::Legacy(TaskEvent::Error("已拦截包含密钥的 RPC 响应".into()))
                }
                other => other,
            };
            (request.notify)(if retired.load(Ordering::Relaxed) {
                WorkerEvent::Legacy(TaskEvent::Cancelled)
            } else {
                event
            })
        };
        let log_path = request.execution.launch.log_path.clone();
        let version = request.execution.launch.version.clone();
        let command = request.execution.invocation.command_id.clone();
        let began = Instant::now();
        let event = match execute(
            request.execution,
            request.number,
            &mut process,
            &|| request.cancel.load(Ordering::Relaxed) || retired.load(Ordering::Relaxed),
            request.deadline,
            &notify,
        ) {
            Ok(event) => {
                if matches!(
                    event,
                    WorkerEvent::RpcResult(_) | WorkerEvent::Legacy(TaskEvent::Result(_))
                ) {
                    crashes.clear();
                }
                event
            }
            Err(error) => {
                if error.contains("进程已停止") || error.contains("无法写入 Python 请求")
                {
                    let now = Instant::now();
                    crashes.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
                    crashes.push_back(now);
                    if crashes.len() >= 3 {
                        requests.paused.store(true, Ordering::Release);
                    }
                }
                WorkerEvent::Legacy(TaskEvent::Error(error))
            }
        };
        if let WorkerEvent::Legacy(TaskEvent::Error(message)) = &event {
            let safe = payload.redact(message);
            let code = if requests.paused.load(Ordering::Relaxed) {
                "paused"
            } else if Instant::now() >= request.deadline {
                "timeout"
            } else {
                "error"
            };
            super::log_to(
                log_path.as_deref(),
                &[format!(
                    "[{plugin_id}] {safe}  v{version} {command} #{} {}ms {code}",
                    request.number,
                    began.elapsed().as_millis()
                )],
            );
            if log_path
                .as_deref()
                .and_then(Path::file_name)
                .is_some_and(|name| name == "runtime.log")
            {
                super::log_diagnostics(&[format!(
                    "[{plugin_id}] {command} #{}, {code}，详情见插件日志。",
                    request.number
                )]);
            }
        }
        if idle_timeout.is_zero() {
            process = None;
        }
        notify(event);
    }
}

fn execute(
    execution: Execution,
    number: u64,
    process: &mut Option<WorkerProcess>,
    cancelled: &impl Fn() -> bool,
    deadline: Instant,
    notify: &impl Fn(WorkerEvent),
) -> Result<WorkerEvent, String> {
    if let Some(event) = stop_requested(cancelled, deadline) {
        return Ok(WorkerEvent::Legacy(event));
    }
    let mut files = None;
    let invocation = execution.invocation;
    let mut inputs = Vec::with_capacity(invocation.attachments.len());
    for (index, attachment) in invocation.attachments.into_iter().enumerate() {
        if let Some(event) = stop_requested(cancelled, deadline) {
            return Ok(WorkerEvent::Legacy(event));
        }
        inputs.push(match attachment {
            Attachment::Text(text) => Input::Text { text },
            Attachment::File(path) => Input::File { path },
            Attachment::Window(window) => Input::Window {
                app_id: window.app_id().map(str::to_owned),
                title: window.title,
            },
            Attachment::Image(image) => {
                if files.is_none() {
                    files = Some(
                        TaskFiles::create(number)
                            .map_err(|error| format!("无法创建任务目录：{error}"))?,
                    );
                }
                let path = files.as_ref().unwrap().0.join(format!("image-{index}.png"));
                image
                    .save_with_format(&path, image::ImageFormat::Png)
                    .map_err(|error| format!("无法写入图片附件：{error}"))?;
                Input::Image { path }
            }
        });
    }

    let request_id = number.to_string();
    let rpc = matches!(invocation.kind, RequestKind::Rpc { .. });
    let reuse = process.as_mut().is_some_and(|worker| {
        worker.launch == execution.launch && matches!(worker.child.try_wait(), Ok(None))
    });
    let request = Request {
        can_toast: invocation.toast.enabled(),
        configuration: (!reuse).then(|| execution.launch.payload.clone()),
        version: VERSION,
        request_id: request_id.clone(),
        command_id: invocation.command_id,
        attachments: inputs,
        input: invocation.input,
        params: invocation.params,
        kind: match invocation.kind {
            RequestKind::Preview => RequestKind::Invoke,
            kind => kind,
        },
    };

    let mut line = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
    line.push(b'\n');
    if line.len() as u64 > MAX_LINE {
        return Err("插件输入过大。请缩小输入后重试。".into());
    }
    if let Some(event) = stop_requested(cancelled, deadline) {
        return Ok(WorkerEvent::Legacy(event));
    }
    if !reuse {
        *process = None;
    }
    if process.is_none() {
        *process = Some(WorkerProcess::launch(execution.launch)?);
    }
    let worker = process.as_ref().unwrap();
    let outcome = worker.input.as_ref().unwrap().send(line).map_or_else(
        |_| Err("无法写入 Python 请求。".into()),
        |()| {
            supervise(
                worker.responses.as_ref().unwrap(),
                &request_id,
                cancelled,
                deadline,
                notify,
                rpc,
                &|mut toast| {
                    if invocation.toast.enabled() {
                        let payload = &worker.launch.payload;
                        toast.title = payload.redact(&toast.title);
                        toast.detail = toast.detail.map(|s| payload.redact(&s));
                        invocation.toast.send(toast);
                    }
                },
            )
        },
    );
    match outcome {
        Ok(Supervised::Complete(event)) => Ok(event),
        Ok(Supervised::Interrupted(event)) => {
            *process = None;
            Ok(WorkerEvent::Legacy(event))
        }
        Err(error) => {
            if let Some(mut worker) = process.take() {
                worker.stop();
                if worker
                    .log
                    .lock()
                    .unwrap()
                    .contains("No module named xl_tools_runtime")
                {
                    return Err(
                        "找不到 Python 运行包。请按 README 将 ./python 安装到项目虚拟环境。".into(),
                    );
                }
            }
            Err(error)
        }
    }
}

struct WorkerProcess {
    launch: Launch,

    child: Child,
    job: Option<ProcessJob>,
    input: Option<Sender<Vec<u8>>>,
    responses: Option<Receiver<Result<Response, String>>>,
    threads: Vec<JoinHandle<()>>,
    log: Arc<Mutex<String>>,
}

impl WorkerProcess {
    fn launch(launch: Launch) -> Result<Self, String> {
        let job = ProcessJob::create().map_err(|error| format!("无法创建 Python 任务：{error}"))?;
        let mut command = Command::new(&launch.interpreter);
        command.env_clear();
        for key in ["SystemRoot", "WINDIR", "TEMP", "TMP", "SystemDrive"] {
            if let Some(v) = env::var_os(key) {
                command.env(key, v);
            }
        }
        if let Some(root) = env::var_os("SystemRoot") {
            command.env("PATH", PathBuf::from(root).join("System32"));
        }
        command.env("PYTHONNOUSERSITE", "1");
        if !cfg!(feature = "packaged") {
            command.env(
                "PYTHONPATH",
                super::resource_root()
                    .map_err(|e| e.to_string())?
                    .join("python"),
            );
        }
        command
            .args([
                "-X",
                "utf8",
                "-B",
                "-u",
                "-P",
                "-S",
                "-m",
                "xl_tools_runtime",
                "--worker",
                "--entry",
            ])
            .arg(&launch.entry);
        if let Some(cache) = &launch.packages {
            command.arg("--runtime").arg(cache);
        }
        let mut child = command
            .current_dir(&launch.working_dir)
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("无法启动 Python：{error}"))?;
        // A virtual environment can spawn the real interpreter from its launcher.
        // Place the launcher in the job before it runs so its descendants inherit the job.
        if let Err(error) = job
            .assign(&child)
            .and_then(|()| resume_initial_thread(&child))
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("无法管理 Python 子进程：{error}"));
        }

        let mut stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let (input, writes) = mpsc::channel::<Vec<u8>>();
        let (sender, responses) = mpsc::sync_channel(32);
        let writer = thread::spawn(move || {
            for line in writes {
                if stdin.write_all(&line).is_err() {
                    break;
                }
            }
        });
        let reader = thread::spawn(move || read_responses(stdout, sender));
        let log = Arc::new(Mutex::new(String::new()));
        let logger = thread::spawn({
            let log = Arc::clone(&log);
            let entry = launch.entry.clone();
            let log_path = launch.log_path.clone();
            let payload = launch.payload.clone();
            move || read_log(stderr, &entry, log_path.as_deref(), &payload, &log)
        });
        Ok(Self {
            launch,

            child,
            job: Some(job),
            input: Some(input),
            responses: Some(responses),
            threads: vec![writer, reader, logger],
            log,
        })
    }

    fn stop(&mut self) {
        self.input.take();
        self.responses.take();
        self.job.take();
        let _ = self.child.wait();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for WorkerProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

fn stop_requested(cancelled: &impl Fn() -> bool, deadline: Instant) -> Option<TaskEvent> {
    if cancelled() {
        Some(TaskEvent::Cancelled)
    } else if Instant::now() >= deadline {
        Some(TaskEvent::Error(
            "命令在 60 秒内未完成，任务已超时。".into(),
        ))
    } else {
        None
    }
}

enum Supervised {
    Complete(WorkerEvent),
    Interrupted(TaskEvent),
}

fn supervise(
    responses: &Receiver<Result<Response, String>>,
    request_id: &str,
    cancelled: &impl Fn() -> bool,
    deadline: Instant,
    notify: &impl Fn(WorkerEvent),
    rpc: bool,
    show_toast: &impl Fn(ToastRequest),
) -> Result<Supervised, String> {
    loop {
        if let Some(event) = stop_requested(cancelled, deadline) {
            return Ok(Supervised::Interrupted(event));
        }
        match responses.recv_timeout(Duration::from_millis(20)) {
            Ok(response) => {
                let response = response?;
                if response.request_id != request_id {
                    return Err("Python 响应的请求 ID 无效。".into());
                }
                match response.message {
                    Message::Toast { toast } => {
                        if !cancelled() && Instant::now() < deadline {
                            show_toast(toast);
                        }
                    }
                    Message::Progress { message } => {
                        notify(WorkerEvent::Legacy(TaskEvent::Progress(message)))
                    }
                    Message::View { view } if !rpc && view.valid() => {
                        notify(WorkerEvent::Legacy(TaskEvent::View(view)))
                    }
                    Message::Result { text } if !rpc => {
                        return Ok(Supervised::Complete(WorkerEvent::Legacy(
                            TaskEvent::Result(text),
                        )));
                    }
                    Message::Stream { chunk } if rpc => notify(WorkerEvent::Stream(chunk)),
                    Message::RpcResult { data } if rpc => {
                        return Ok(Supervised::Complete(WorkerEvent::RpcResult(data)));
                    }
                    Message::Error { message } => {
                        return Ok(Supervised::Complete(WorkerEvent::Legacy(TaskEvent::Error(
                            message,
                        ))));
                    }
                    _ => return Err("Python 返回的插件响应无效。".into()),
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err("Python 未返回结果，进程已停止。".into());
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn read_responses(stdout: impl Read, sender: mpsc::SyncSender<Result<Response, String>>) {
    let mut stdout = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        line.clear();
        let response = match (&mut stdout)
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) => return,
            Ok(n) if n as u64 > MAX_LINE || !line.ends_with(b"\n") => {
                Err("Python 响应超过大小限制或缺少换行。".into())
            }
            Ok(_) => serde_json::from_slice(&line)
                .map_err(|error| format!("无法解析 Python 响应：{error}")),
            Err(error) => Err(format!("无法读取 Python 响应：{error}")),
        };
        let invalid = response.is_err();
        if sender.send(response).is_err() || invalid {
            return;
        }
    }
}

fn read_log(
    stderr: impl Read,
    entry: &Path,
    log_path: Option<&Path>,
    payload: &Payload,
    last_line: &Mutex<String>,
) {
    let mut stderr = BufReader::new(stderr);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut stderr).take(8192).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if !line.ends_with(b"\n") && line.len() == 8192 {
            if stderr.skip_until(b'\n').is_err() {
                return;
            }
            line = b"[oversized log line omitted]".to_vec();
        }
        let text = String::from_utf8_lossy(&line);
        if !text.trim().is_empty() {
            let text = payload.redact(text.trim_end());
            super::log_to(log_path, &[format!("Python ({}): {text}", entry.display())]);
            *last_line.lock().unwrap() = text;
        }
    }
}

pub(crate) struct TaskFiles(PathBuf);

impl TaskFiles {
    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        Self::create(NEXT_REQUEST.fetch_add(1, Ordering::Relaxed)).unwrap()
    }

    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn with_translation_echo() -> Self {
        let fixture = Self::for_test();
        let plugin = fixture.path().join("translation");
        fs::create_dir(&plugin).unwrap();
        fs::write(
            plugin.join("plugin.json"),
            include_str!("../../plugins/translation/plugin.json"),
        )
        .unwrap();
        fs::write(
            plugin.join("main.py"),
            r#"
def services(params, reporter):
    return [{"value": "echo", "label": "Echo"}]

def translate(params, reporter):
    return {"translation": "echo:" + params["source"]}

METHODS = {"configured_services": services, "translate": translate}
"#,
        )
        .unwrap();
        fixture
    }

    fn create(request: u64) -> io::Result<Self> {
        let base = env::temp_dir();
        let prefix = format!("aurix-{}-{request}", std::process::id());
        for suffix in 0..100 {
            let path = base.join(format!("{prefix}-{suffix}"));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(io::ErrorKind::AlreadyExists, "任务目录重名"))
    }
}

impl Drop for TaskFiles {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("{}: {error}", self.0.display());
        }
    }
}

pub(super) fn resume_initial_thread(child: &Child) -> io::Result<()> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // The new process has exactly one thread until it is resumed.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut available = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
    while available != 0 {
        if entry.th32OwnerProcessID == child.id() {
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if thread.is_null() {
                return Err(io::Error::last_os_error());
            }
            let thread = unsafe { OwnedHandle::from_raw_handle(thread) };
            if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                return Err(io::Error::last_os_error());
            }
            return Ok(());
        }
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        available = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
    }
    Err(io::Error::other("没有找到子进程的初始线程"))
}

pub(super) struct ProcessJob(HANDLE);

impl ProcessJob {
    pub(super) fn create() -> io::Result<Self> {
        // Close the job before joining pipe readers so inherited pipe handles close too.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let success = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        };
        if success == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    pub(super) fn assign(&self, child: &Child) -> io::Result<()> {
        if unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for ProcessJob {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}
