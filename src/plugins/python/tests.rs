use super::*;

#[test]
#[ignore = "requires the Python runtime described in README"]
fn toast_python_invoke_preview_and_rpc_share_a_worker_without_losing_results() {
    let root = TaskFiles::for_test();
    let dir = root.path().join("toast-test");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("plugin.json"),
        r#"{
        "id":"toast-test","name":"Toast","version":"1.0.0","permissions":["notification"],
        "backend":{"runtime":"python","entry":"main.py"},
        "commands":[{"id":"echo","title":"Echo","trigger":"responsive","match":{"query":"(?s).*"}}]
    }"#,
    )
    .unwrap();
    fs::write(
        dir.join("main.py"),
        r#"
def run(command, attachments, text, params, progress):
    progress("working")
    progress.toast.success("done", detail=text)
    return "ok"

def echo(value, ctx):
    ctx.toast.warning("warning")
    ctx.stream("chunk")
    return value

METHODS = {"echo": echo}
"#,
    )
    .unwrap();
    let (registry, errors) = crate::plugins::Registry::load(root.path());
    assert!(errors.is_empty(), "{errors:?}");
    let id = registry.command_id("toast-test", "echo");
    let ctx = Context::default();
    let wait = Duration::from_secs(8);
    for preview in [false, true] {
        let params = serde_json::json!({});
        let task = if preview {
            registry.preview(id.clone(), "text".into(), params, vec![], None, ctx.clone())
        } else {
            registry.start(id.clone(), "text".into(), params, vec![], None, ctx.clone())
        }
        .unwrap();
        assert!(
            matches!(task.events.recv_timeout(wait), Ok(TaskEvent::Progress(s)) if s == "working")
        );
        assert!(matches!(task.events.recv_timeout(wait), Ok(TaskEvent::Result(s)) if s == "ok"));
        let toast = registry.take_toast();
        assert_eq!(toast.is_some(), !preview);
        if let Some(toast) = toast {
            assert_eq!(toast.detail.as_deref(), Some("text"));
        }
    }
    let task = registry.call(&id, "echo", Value::Null, ctx).unwrap();
    assert_eq!(
        task.events.recv_timeout(wait).unwrap(),
        RpcEvent::Stream("chunk".into())
    );
    assert_eq!(
        task.events.recv_timeout(wait).unwrap(),
        RpcEvent::Success(Value::Null)
    );
    assert_eq!(
        registry.take_toast().unwrap().kind,
        aurix_plugin_sdk::ToastKind::Warning
    );
}

#[test]
fn c2_sensitive_rpc_fields_are_blocked() {
    let keys = vec!["mock-secret".to_owned()];
    assert!(contains_secret(&serde_json::json!([{"value":"prefix mock-secret"}]), &keys));
    assert!(contains_secret(&serde_json::json!({"mock-secret":true}), &keys));
    assert!(!contains_secret(&serde_json::json!({"text":"safe"}), &keys));
}

#[test]
#[ignore = "requires the Python runtime described in README"]
fn rpc_streams_structured_values_and_recovers_after_cancellation() {
    let fixture = TaskFiles::for_test();
    let root = fixture.path();
    let directory = root.join("rpc-fixture");
    fs::create_dir(&directory).unwrap();
    fs::write(
        directory.join("plugin.json"),
        r#"{"name":"RPC","version":"1.0.0","id":"rpc-fixture","frontend":{"kind":"declarative"},"backend":{"runtime":"python","entry":"main.py"},
            "commands":[{"id":"echo","title":"Echo","match":{"query":"(?s).*"}}]}"#,
    )
    .unwrap();
    fs::write(
        directory.join("main.py"),
        r#"
import time
from xl_tools_runtime.protocol import PluginError

def echo(value, reporter):
    reporter.progress("working")
    reporter.stream(value["message"])
    reporter.stream({"index": 2})
    return {"echo": value}

def fail(value, reporter):
    raise PluginError("expected failure")

def wait(value, reporter):
    reporter.progress("started")
    time.sleep(30)

METHODS = {"echo": echo, "fail": fail, "wait": wait}
"#,
    )
    .unwrap();
    let (registry, diagnostics) = super::super::Registry::load(root);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let id = registry.command_id("rpc-fixture", "echo");
    let call = |method, value| {
        registry
            .call(&id, method, value, Context::default())
            .unwrap()
    };
    let receive = |task: &RpcTask| task.events.recv_timeout(Duration::from_secs(6)).unwrap();

    let params = serde_json::json!({"message": "中文", "array": [1, null]});
    let echo = call("echo", params.clone());
    assert_eq!(receive(&echo), RpcEvent::Progress("working".into()));
    assert_eq!(receive(&echo), RpcEvent::Stream(serde_json::json!("中文")));
    assert_eq!(
        receive(&echo),
        RpcEvent::Stream(serde_json::json!({"index": 2}))
    );
    assert_eq!(
        receive(&echo),
        RpcEvent::Success(serde_json::json!({"echo": params}))
    );
    assert_eq!(
        receive(&call("fail", Value::Null)),
        RpcEvent::Error("expected failure".into())
    );

    let running = call("wait", Value::Null);
    assert_eq!(receive(&running), RpcEvent::Progress("started".into()));
    let queued = call("wait", Value::Null);
    queued.cancel();
    running.cancel();
    assert_eq!(receive(&running), RpcEvent::Cancelled);
    assert_eq!(receive(&queued), RpcEvent::Cancelled);
    assert_eq!(
        receive(&call("fail", Value::Null)),
        RpcEvent::Error("expected failure".into())
    );
}

fn execution(entry: PathBuf, command_id: &str, attachments: Vec<Attachment>) -> Execution {
    let runtime_root = crate::plugins::resource_root().unwrap();
    Execution {
        launch: Launch {
            version: "1.0.0".into(),
            interpreter: interpreter(&runtime_root),
            packages: None,
            working_dir: runtime_root,
            payload: Default::default(),
            log_path: Some(entry.parent().unwrap().join("plugins.log")),
            entry,
        },
        invocation: Invocation {
            toast: Default::default(),
            command_id: command_id.into(),
            input: "  中文要求  ".into(),
            params: serde_json::json!({}),
            attachments,
            kind: RequestKind::Invoke,
        },
    }
}

fn execute(
    execution: Execution,
    number: u64,
    process: &mut Option<WorkerProcess>,
    cancelled: &impl Fn() -> bool,
    deadline: Instant,
    notify: &impl Fn(TaskEvent),
) -> Result<TaskEvent, String> {
    super::execute(execution, number, process, cancelled, deadline, &|event| {
        notify(event.legacy());
    })
    .map(WorkerEvent::legacy)
}

fn run(
    process: &mut Option<WorkerProcess>,
    execution: Execution,
    notify: impl Fn(TaskEvent),
) -> TaskEvent {
    execute(
        execution,
        NEXT_REQUEST.fetch_add(1, Ordering::Relaxed),
        process,
        &|| false,
        Instant::now() + Duration::from_secs(10),
        &notify,
    )
    .unwrap()
}

#[test]
#[ignore = "requires the Python runtime described in README"]
fn saved_translation_key_reaches_next_worker_and_failure_is_visible_in_diagnostics() {
    let fixture = TaskFiles::for_test();
    let root = fixture.path();
    let data = root.join("data");
    let log = data.join("plugins.log");
    use crate::plugins::config::API_KEY;
    let config = super::PluginConfig::new(Some(&data), root);
    let entry = root.join("main.py");
    fs::write(
        &entry,
        r#"
import os
from xl_tools_runtime.protocol import PluginError

def run(command_id, attachments, input, params, progress):
    key = os.environ.get("AURIX_VOLCENGINE_API_KEY")
    if key == "synthetic-rejected":
        raise PluginError(f"合成鉴权失败 {key}")
    return f"{os.getpid()}:{key}"
"#,
    )
    .unwrap();
    fs::write(root.join(".env"), format!("{API_KEY}=synthetic-bundled\n")).unwrap();
    let mut registry = super::super::Registry::default();
    let invoke = |registry: &super::super::Registry| {
        let mut request = execution(entry.clone(), "translate", vec![]);
        let key = config.api_key().unwrap();
        request
            .launch
            .payload
            .environment
            .insert(API_KEY.into(), key.clone());
        request.launch.payload.sensitive.push(key);
        request.launch.log_path = Some(log.clone());
        let task = registry
            .workers
            .submit(
                "translation".into(),
                request,
                Context::default(),
                Duration::from_secs(10),
                Duration::from_secs(30),
                WorkerEvent::legacy,
            )
            .unwrap();
        task.events.recv_timeout(Duration::from_secs(12)).unwrap()
    };
    let result = |registry: &super::super::Registry, expected| {
        let TaskEvent::Result(output) = invoke(registry) else {
            panic!("translation fixture did not return a result");
        };
        let (pid, key) = output.split_once(':').unwrap();
        assert_eq!(key, expected);
        pid.parse::<u32>().unwrap()
    };

    config.save_api_key("synthetic-initial").unwrap();
    registry.refresh_workers(Some(&["translation"]));
    let first = result(&registry, "synthetic-initial");
    assert_eq!(result(&registry, "synthetic-initial"), first);
    config.save_api_key("synthetic-updated").unwrap();
    registry.refresh_workers(Some(&["translation"]));
    assert_ne!(result(&registry, "synthetic-updated"), first);

    config.save_api_key("synthetic-rejected").unwrap();
    registry.refresh_workers(Some(&["translation"]));
    assert!(
        matches!(invoke(&registry), TaskEvent::Error(message) if message.contains("合成鉴权失败"))
    );
    let log = super::super::diagnostics_tail(&log).unwrap();
    assert!(log.contains("[translation] 合成鉴权失败"));
    assert!(!log.contains("synthetic-rejected"));

    config.save_api_key("").unwrap();
    registry.refresh_workers(Some(&["translation"]));
    result(&registry, "");
}

#[test]
#[ignore = "requires the Python runtime described in README"]
fn python_round_trip_accepts_window_context() {
    let fixture = TaskFiles::for_test();
    let entry = fixture.path().join("window.py");
    fs::write(
        &entry,
        r#"
def run(command_id, attachments, input, params, progress):
    assert attachments == [{"kind": "window", "title": "合成窗口", "appId": "Editor.exe"}]
    return attachments[0]["title"]
"#,
    )
    .unwrap();
    let window =
        crate::platform::WindowContext::new("合成窗口".into(), Some("Editor.exe".into()), None);
    let mut execution = execution(entry, "window", vec![Attachment::Window(window)]);
    execution.launch.working_dir = fixture.path().to_path_buf();
    let result = run(&mut None, execution, |_| {});
    assert!(matches!(result, TaskEvent::Result(text) if text == "合成窗口"));
}

#[test]
#[ignore = "requires the Python runtime described in README"]
fn python_round_trip_dispatches_two_commands_and_cleans_temporary_images() {
    let fixture = TaskFiles::for_test();
    let entry = fixture.path().join("测试 插件.py");
    fs::write(
        &entry,
        r#"
def first(attachments, input, params):
    assert params == {"format": "full", "options": [True, 10]}
    return input + "|" + attachments[0]["text"] + "|" + attachments[1]["path"]

def second(attachments, input, params):
    assert params == {}
    from pathlib import Path
    image = Path(attachments[0]["path"])
    assert image.read_bytes().startswith(b"\x89PNG")
    return str(image)

def run(command_id, attachments, input, params, progress):
    print("hello from the plugin log")
    progress("正在处理")
    return {"first": first, "second": second}[command_id](attachments, input, params)
"#,
    )
    .unwrap();
    let pdf = fixture.path().join("一 中文.PDF");
    let progress_seen = AtomicBool::new(false);
    let mut process = None;
    let mut request = execution(
        entry.clone(),
        "first",
        vec![
            Attachment::Text("第一行\r\n第二行 ".into()),
            Attachment::File(pdf.clone()),
        ],
    );
    request.invocation.params = serde_json::json!({"format":"full", "options":[true, 10]});
    let first = run(&mut process, request, |event| {
        if matches!(event, TaskEvent::Progress(message) if message == "正在处理") {
            progress_seen.store(true, Ordering::Relaxed);
        }
    });
    assert!(
        matches!(first, TaskEvent::Result(text) if text == format!("  中文要求  |第一行\r\n第二行 |{}", pdf.display()))
    );
    assert!(progress_seen.load(Ordering::Relaxed));

    let pid = process.as_ref().unwrap().child.id();
    let second = run(
        &mut process,
        execution(
            entry,
            "second",
            vec![Attachment::Image(Arc::new(image::RgbaImage::new(2, 3)))],
        ),
        |_| {},
    );
    let TaskEvent::Result(path) = second else {
        panic!("second command did not return its temporary PNG path");
    };
    let path = Path::new(&path);
    assert_eq!(path.file_name().unwrap(), "image-0.png");
    assert!(!path.parent().unwrap().exists());
    assert_eq!(process.as_ref().unwrap().child.id(), pid);
}

#[test]
#[ignore = "requires the Python runtime described in README"]
fn python_task_reports_cancel_timeout_invalid_output_and_early_exit() {
    let fixture = TaskFiles::for_test();
    let entry = fixture.path().join("main.py");
    fs::write(
        &entry,
        r#"
def run(command_id, attachments, input, params, progress):
    import os
    import sys
    import time

    if command_id == "next":
        return input
    if command_id == "invalid":
        sys.__stdout__.write("invalid protocol\n")
    elif command_id == "wrong-id":
        sys.__stdout__.write('{"requestId":"wrong","type":"result","text":"wrong request"}\n')
    elif command_id == "exit":
        os._exit(7)
    else:
        progress("ready")
        time.sleep(30)
    return "never accepted"
"#,
    )
    .unwrap();
    let cancel = AtomicBool::new(false);
    let mut process = None;
    let cancelled = execute(
        execution(entry.clone(), "slow", vec![]),
        NEXT_REQUEST.fetch_add(1, Ordering::Relaxed),
        &mut process,
        &|| cancel.load(Ordering::Relaxed),
        Instant::now() + Duration::from_secs(10),
        &|event| {
            if matches!(event, TaskEvent::Progress(_)) {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    )
    .unwrap();
    assert!(matches!(cancelled, TaskEvent::Cancelled));
    assert!(process.is_none());
    assert!(
        matches!(run(&mut process, execution(entry.clone(), "next", vec![]), |_| {}),
        TaskEvent::Result(text) if text == "  中文要求  ")
    );

    let timed_out = execute(
        execution(entry.clone(), "slow", vec![]),
        NEXT_REQUEST.fetch_add(1, Ordering::Relaxed),
        &mut process,
        &|| false,
        Instant::now() + Duration::from_millis(500),
        &|_| {},
    )
    .unwrap();
    assert!(matches!(timed_out, TaskEvent::Error(message) if message.contains("超时")));
    assert!(process.is_none());
    assert!(
        matches!(run(&mut process, execution(entry.clone(), "next", vec![]), |_| {}),
        TaskEvent::Result(text) if text == "  中文要求  ")
    );

    for (command, expected) in [
        ("invalid", "解析"),
        ("wrong-id", "请求 ID"),
        ("exit", "未返回结果"),
    ] {
        let outcome = execute(
            execution(entry.clone(), command, vec![]),
            NEXT_REQUEST.fetch_add(1, Ordering::Relaxed),
            &mut process,
            &|| false,
            Instant::now() + Duration::from_secs(10),
            &|_| {},
        );
        assert!(matches!(outcome, Err(error) if error.contains(expected)));
        assert!(process.is_none());
        assert!(
            matches!(run(&mut process, execution(entry.clone(), "next", vec![]), |_| {}),
            TaskEvent::Result(text) if text == "  中文要求  ")
        );
    }
}

#[test]
#[ignore = "requires the Python runtime described in README"]
fn calculator_reuses_worker_across_debounce_and_reclaims_it_when_idle() {
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };

    let fixture = TaskFiles::for_test();
    let entry = fixture.path().join("main.py");
    fs::write(
        fixture.path().join("calculator.py"),
        include_str!("../../../plugins/calculator/main.py"),
    )
    .unwrap();
    fs::write(
        &entry,
        r#"
import os
import calculator

def run(command_id, attachments, input, params, progress):
    return f"{os.getpid()}:{calculator.run(command_id, attachments, input, params, progress)}"
"#,
    )
    .unwrap();

    let pool = WorkerPool::default();
    let submit = |id: &str, query: &str, expected: &str| {
        let mut execution = execution(entry.clone(), "calculate", vec![]);
        execution.invocation.input = query.into();
        let start = Instant::now();
        let task = pool
            .submit(
                id.into(),
                execution,
                Context::default(),
                Duration::from_secs(10),
                Duration::from_secs(1),
                WorkerEvent::legacy,
            )
            .unwrap();
        let TaskEvent::Result(text) = task.events.recv_timeout(Duration::from_secs(10)).unwrap()
        else {
            panic!("calculator did not return a result");
        };
        let (pid, result) = text.split_once(':').unwrap();
        assert_eq!(result, expected);
        (pid.parse::<u32>().unwrap(), start.elapsed())
    };
    let (pid, cold) = submit("calculator", "1+2", "3");
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    assert!(!handle.is_null());
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut warm = Vec::new();
    for (query, expected) in [("1+22", "23"), ("1+220", "221"), ("1+220*2", "441")] {
        thread::sleep(Duration::from_millis(120));
        let (next_pid, latency) = submit("calculator", query, expected);
        assert_eq!(pid, next_pid);
        warm.push(latency);
    }
    let (other_pid, other_cold) = submit("other-calculator", "2+2", "4");
    assert_ne!(pid, other_pid);
    assert_eq!(
        unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) },
        WAIT_TIMEOUT
    );
    assert_eq!(
        unsafe { WaitForSingleObject(handle.as_raw_handle(), 5_000) },
        WAIT_OBJECT_0
    );
    let (_, after_idle) = submit("calculator", "3+3", "6");
    println!(
        "calculator latency: cold={cold:?}, other cold={other_cold:?}, warm={warm:?}, after idle={after_idle:?}"
    );
}

#[test]
#[ignore = "requires the Python runtime described in README"]
fn refreshing_configuration_retires_only_affected_workers_and_cancels_old_requests() {
    let fixture = TaskFiles::for_test();
    let entry = fixture.path().join("main.py");
    let environment = fixture.path().join("edit.env");
    let stable_environment = fixture.path().join("keep.env");
    fs::write(&stable_environment, "AURIX_TEST_WORKER_SETTING=first").unwrap();
    fs::write(&environment, "AURIX_TEST_WORKER_SETTING=first\n").unwrap();
    fs::write(
        &entry,
        r#"
import os
import time

def run(command_id, attachments, input, params, progress):
    if command_id == 'wait':
        progress('waiting')
        time.sleep(20)
    return f'{os.getpid()}:{os.environ["AURIX_TEST_WORKER_SETTING"]}'
"#,
    )
    .unwrap();
    let mut registry = crate::plugins::Registry::default();
    let submit = |registry: &crate::plugins::Registry, id: &str, command: &str| {
        registry
            .workers
            .submit(
                id.into(),
                {
                    let mut job = execution(entry.clone(), command, vec![]);
                    let val = fs::read_to_string(if id == "edit" {
                        &environment
                    } else {
                        &stable_environment
                    })
                    .unwrap();
                    job.launch.payload.environment.insert(
                        "AURIX_TEST_WORKER_SETTING".into(),
                        val.trim().split_once('=').unwrap().1.into(),
                    );
                    job
                },
                Context::default(),
                TIMEOUT,
                IDLE_TIMEOUT,
                WorkerEvent::legacy,
            )
            .unwrap()
    };
    let result = |task: &Task| {
        let event = task.events.recv_timeout(Duration::from_secs(5)).unwrap();
        let TaskEvent::Result(text) = event else {
            panic!("expected a result")
        };
        text
    };
    let old = result(&submit(&registry, "edit", "get"));
    let stable = result(&submit(&registry, "keep", "get"));
    let running = submit(&registry, "edit", "wait");
    assert!(matches!(
        running.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        TaskEvent::Progress(_)
    ));

    fs::write(&environment, "AURIX_TEST_WORKER_SETTING=second\n").unwrap();
    registry.refresh_workers(Some(&["edit"]));
    let new = result(&submit(&registry, "edit", "get"));
    assert!(old.ends_with(":first") && new.ends_with(":second"));
    assert!(matches!(
        running.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        TaskEvent::Cancelled
    ));
    assert_eq!(stable, result(&submit(&registry, "keep", "get")));
}

#[test]
#[ignore = "requires the Python runtime described in README"]
fn panel_demo_round_trips_views_and_actions_with_fresh_request_ids() {
    use crate::plugins::panel::Control;

    let fixture = TaskFiles::for_test();
    let root = fixture.path().join("plugins");
    let directory = root.join("demo");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&directory).unwrap();
    fs::write(
        directory.join("plugin.json"),
        include_str!("../../../examples/panel-demo/plugin.json"),
    )
    .unwrap();
    fs::write(
        directory.join("main.py"),
        include_str!("../../../examples/panel-demo/main.py"),
    )
    .unwrap();
    let (registry, diagnostics) = crate::plugins::Registry::load(&root);
    assert!(diagnostics.is_empty());
    let query = "panel demo".to_owned();
    let command = registry.matching(&query, &[], None).remove(0).id;
    let ctx = Context::default();
    let initial = registry
        .start(
            command.clone(),
            query.clone(),
            serde_json::json!({}),
            vec![],
            None,
            ctx.clone(),
        )
        .unwrap();
    let receive = |task: &Task| task.events.recv_timeout(Duration::from_secs(8)).unwrap();
    let TaskEvent::View(view) = receive(&initial) else {
        panic!("expected an initial view")
    };
    assert_eq!(view.controls.len(), 5);
    assert_eq!(view.actions.len(), 2);
    assert!(matches!(receive(&initial), TaskEvent::Result(result) if result.is_empty()));

    let act = |action: &str| {
        registry
            .act(
                command.clone(),
                query.clone(),
                serde_json::json!({}),
                vec![],
                None,
                PanelAction {
                    panel_id: initial.request_id().to_owned(),
                    action_id: action.into(),
                    fields: [
                        ("note".into(), "合成输入".into()),
                        ("mode".into(), "blue".into()),
                    ]
                    .into(),
                },
                ctx.clone(),
            )
            .unwrap()
    };
    let submitted = act("submit");
    assert_ne!(initial.request_id(), submitted.request_id());
    assert!(matches!(receive(&submitted), TaskEvent::Progress(text) if text.contains("表单")));
    let TaskEvent::View(view) = receive(&submitted) else {
        panic!("expected an updated view")
    };
    assert!(
        matches!(&view.controls[0], Control::Text { spans, .. } if spans[1].text.contains(initial.request_id()))
    );
    assert!(matches!(&view.controls[1], Control::Input { value, .. } if value == "合成输入"));
    assert!(matches!(&view.controls[2], Control::Select { value, .. } if value == "blue"));
    assert!(matches!(receive(&submitted), TaskEvent::Result(result) if result.is_empty()));
    assert!(matches!(receive(&act("bad-action")), TaskEvent::Error(text) if text.contains("无效")));
    let reset = act("reset");
    assert!(
        matches!(receive(&reset), TaskEvent::View(view) if matches!(&view.controls[1], Control::Input { value, .. } if value == "示例内容"))
    );
    assert!(matches!(receive(&reset), TaskEvent::Result(result) if result.is_empty()));
}

#[test]
fn a2_inbox_prioritizes_explicit_work_and_replaces_previews() {
    let inbox = Inbox::default();
    let item = |number, preview| {
        let mut execution = execution(PathBuf::from("sample/main.py"), "run", vec![]);
        if preview {
            execution.invocation.kind = RequestKind::Preview
        }
        Pending {
            execution,
            number,
            cancel: Arc::default(),
            deadline: Instant::now() + TIMEOUT,
            notify: Box::new(|_| {}),
        }
    };
    inbox.enqueue(item(0, true)).unwrap();
    inbox.enqueue(item(1, true)).unwrap();
    for i in 2..17 {
        inbox.enqueue(item(i, false)).unwrap()
    }
    assert!(inbox.enqueue(item(17, false)).is_err());
    let queued = inbox.waiting.lock().unwrap();
    assert_eq!(queued.len(), 16);
    assert_eq!(queued.front().unwrap().number, 2);
    assert_eq!(queued.back().unwrap().number, 1);
}
