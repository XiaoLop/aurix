use super::*;

fn execution(entry: PathBuf, command_id: &str, attachments: Vec<Attachment>) -> Execution {
    let runtime_root = crate::plugins::resource_root().unwrap();
    Execution {
        launch: Launch {
            interpreter: interpreter(&runtime_root),
            working_dir: runtime_root,
            environment: vec![entry.parent().unwrap().join(".env")],
            managed_environment: None,
            log_path: Some(entry.parent().unwrap().join("plugins.log")),
            entry,
        },
        command_id: command_id.into(),
        query: "  中文要求  ".into(),
        attachments,
    }
}

fn run(
    process: &mut Option<WorkerProcess>,
    execution: Execution,
    notify: impl Fn(TaskEvent),
) -> TaskEvent {
    execute(
        execution,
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
    let config = super::PluginConfig::new(Some(&data), root);
    let entry = root.join("main.py");
    fs::write(
        &entry,
        r#"
import os
from xl_tools_runtime.protocol import PluginError

def run(command_id, attachments, query, progress):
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
        request.launch.environment = config.environment_files();
        request.launch.managed_environment = Some(config.write_path().to_owned());
        request.launch.log_path = Some(log.clone());
        let task = registry
            .workers
            .submit(
                "translation".into(),
                request,
                Context::default(),
                Duration::from_secs(10),
                Duration::from_secs(30),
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

    registry
        .save_translation_key(&config, "synthetic-initial")
        .unwrap();
    let first = result(&registry, "synthetic-initial");
    assert_eq!(result(&registry, "synthetic-initial"), first);
    registry
        .save_translation_key(&config, "synthetic-updated")
        .unwrap();
    assert_ne!(result(&registry, "synthetic-updated"), first);

    registry
        .save_translation_key(&config, "synthetic-rejected")
        .unwrap();
    assert!(
        matches!(invoke(&registry), TaskEvent::Error(message) if message.contains("合成鉴权失败"))
    );
    let log = super::super::diagnostics_tail(&log).unwrap();
    assert!(log.contains("[translation] 合成鉴权失败"));
    assert!(!log.contains("synthetic-rejected"));

    registry.save_translation_key(&config, "").unwrap();
    result(&registry, "");
}

#[test]
#[ignore = "requires the Python runtime described in README"]
fn python_round_trip_dispatches_two_commands_and_cleans_temporary_images() {
    let fixture = TaskFiles::for_test();
    let entry = fixture.path().join("测试 插件.py");
    fs::write(
        &entry,
        r#"
def first(attachments, query):
    return query + "|" + attachments[0]["text"] + "|" + attachments[1]["path"]

def second(attachments, query):
    from pathlib import Path
    image = Path(attachments[0]["path"])
    assert image.read_bytes().startswith(b"\x89PNG")
    return str(image)

def run(command_id, attachments, query, progress):
    print("hello from the plugin log")
    progress("正在处理")
    return {"first": first, "second": second}[command_id](attachments, query)
"#,
    )
    .unwrap();
    let pdf = fixture.path().join("一 中文.PDF");
    let progress_seen = AtomicBool::new(false);
    let mut process = None;
    let first = run(
        &mut process,
        execution(
            entry.clone(),
            "first",
            vec![
                Attachment::Text("第一行\r\n第二行 ".into()),
                Attachment::File(pdf.clone()),
            ],
        ),
        |event| {
            if matches!(event, TaskEvent::Progress(message) if message == "正在处理") {
                progress_seen.store(true, Ordering::Relaxed);
            }
        },
    );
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
def run(command_id, attachments, query, progress):
    import os
    import sys
    import time

    if command_id == "next":
        return query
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

def run(command_id, attachments, query, progress):
    return f"{os.getpid()}:{calculator.run(command_id, attachments, query, progress)}"
"#,
    )
    .unwrap();

    let pool = WorkerPool::default();
    let submit = |id: &str, query: &str, expected: &str| {
        let mut execution = execution(entry.clone(), "calculate", vec![]);
        execution.query = query.into();
        let start = Instant::now();
        let task = pool
            .submit(
                id.into(),
                execution,
                Context::default(),
                Duration::from_secs(10),
                Duration::from_secs(1),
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
    let environment = fixture.path().join(".env");
    fs::write(&environment, "AURIX_TEST_WORKER_SETTING=first\n").unwrap();
    fs::write(
        &entry,
        r#"
import os
import time

def run(command_id, attachments, query, progress):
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
                execution(entry.clone(), command, vec![]),
                Context::default(),
                TIMEOUT,
                IDLE_TIMEOUT,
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
