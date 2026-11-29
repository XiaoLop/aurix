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

#[test]
#[ignore = "requires the Python runtime described in README"]
fn bundled_commands_extract_pdf_and_read_png_dimensions() {
    let fixture = TaskFiles::for_test();
    let root = crate::plugins::resource_root().unwrap().join("plugins");
    let file = fixture.path().join("文本 报告.PDF");
    write_pdf(&file, "BT /F1 16 Tf 24 32 Td (Hello XL Tools) Tj ET\n");
    let scanned = fixture.path().join("扫描.pdf");
    write_pdf(&scanned, "1 0 0 rg 10 10 20 20 re f\n");
    let damaged = fixture.path().join("损坏.pdf");
    fs::write(&damaged, "this is not a PDF").unwrap();

    let extract = |path| {
        run(
            execution(
                root.join("pdf-tools/main.py"),
                "extract-text",
                vec![Attachment::File(path)],
            ),
            |_| {},
        )
    };
    assert!(matches!(extract(file), TaskEvent::Result(text) if text == "Hello XL Tools"));
    assert!(
        matches!(extract(scanned), TaskEvent::Error(message) if message.contains("没有可提取"))
    );
    assert!(matches!(extract(damaged), TaskEvent::Error(message) if message.contains("损坏")));

    let dimensions = run(
        execution(
            root.join("image-tools/main.py"),
            "dimensions",
            vec![Attachment::Image(Arc::new(image::RgbaImage::new(13, 21)))],
        ),
        |_| {},
    );
    assert!(matches!(dimensions, TaskEvent::Result(text) if text == "13 × 21 像素"));
}

fn write_pdf(path: &Path, content: &str) {
    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (index, object) in [
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".into(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        format!("<< /Length {} >>\nstream\n{content}endstream", content.len()),
    ].into_iter().enumerate() {
        offsets.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let xref = pdf.len();
    pdf.push_str("xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    ));
    fs::write(path, pdf).unwrap();
}
