use super::*;

fn execution(entry: PathBuf, command_id: &str, attachments: Vec<Attachment>) -> Execution {
    let working_dir = crate::plugins::resource_root().unwrap();
    Execution {
        interpreter: interpreter(&working_dir),
        working_dir,
        entry,
        command_id: command_id.into(),
        query: "  中文要求  ".into(),
        attachments,
    }
}

fn run(execution: Execution, notify: impl Fn(TaskEvent)) -> TaskEvent {
    execute(
        execution,
        &AtomicBool::new(false),
        Instant::now() + Duration::from_secs(10),
        &notify,
    )
    .unwrap()
}

#[test]
#[ignore = "requires the Python runtime described in README"]
fn python_round_trip_accepts_window_context() {
    let fixture = TaskFiles::for_test();
    let entry = fixture.path().join("window.py");
    fs::write(
        &entry,
        r#"
def run(command_id, attachments, query, progress):
    assert attachments == [{"kind": "window", "title": "合成窗口", "appId": "Editor.exe"}]
    return attachments[0]["title"]
"#,
    )
    .unwrap();
    let window =
        crate::platform::WindowContext::new("合成窗口".into(), Some("Editor.exe".into()), None);
    let mut execution = execution(entry, "window", vec![Attachment::Window(window)]);
    execution.working_dir = fixture.path().to_path_buf();
    let result = run(execution, |_| {});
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
    let first = run(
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

    let second = run(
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
    let cancelled = execute(
        execution(entry.clone(), "slow", vec![]),
        &cancel,
        Instant::now() + Duration::from_secs(10),
        &|event| {
            if matches!(event, TaskEvent::Progress(_)) {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    )
    .unwrap();
    assert!(matches!(cancelled, TaskEvent::Cancelled));

    let timed_out = execute(
        execution(entry.clone(), "slow", vec![]),
        &AtomicBool::new(false),
        Instant::now() + Duration::from_millis(500),
        &|_| {},
    )
    .unwrap();
    assert!(matches!(timed_out, TaskEvent::Error(message) if message.contains("超时")));

    for (command, expected) in [
        ("invalid", "解析"),
        ("wrong-id", "请求 ID"),
        ("exit", "未返回结果"),
    ] {
        let outcome = execute(
            execution(entry.clone(), command, vec![]),
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(10),
            &|_| {},
        );
        assert!(matches!(outcome, Err(error) if error.contains(expected)));
    }
}
