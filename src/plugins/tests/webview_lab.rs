//! C1 only. No browser dependency, IPC listener or webview manifest in the product.
use super::*;
use aurix_plugin_sdk::RpcEvent;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

const PAGE: &str = "https://json-editor.aurix.invalid/index.html";
const MAX: usize = 65536;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    source: String,
    message: Message,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    session: String,
    id: u32,
    method: String,
    params: Option<Params>,
}
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Params {
    text: String,
    slow: bool,
}

#[derive(Default)]
struct Gate {
    session: String,
    last: u32,
    active: Option<u32>,
}
impl Gate {
    fn accept(&mut self, raw: &str) -> Option<Message> {
        if raw.len() > MAX || self.session.is_empty() {
            return None;
        }
        let Envelope { source, message: m } = serde_json::from_str(raw).ok()?;
        if source != PAGE || m.session != self.session {
            return None;
        }
        match m.method.as_str() {
            "inspect"
                if self.active.is_none()
                    && m.id > self.last
                    && m.params.as_ref()?.text.len() <= 32768 =>
            {
                self.last = m.id;
                self.active = Some(m.id);
            }
            "cancel" if self.active == Some(m.id) && m.params.is_none() => (),
            _ => return None,
        }
        Some(m)
    }
    fn reply(&mut self, token: &str, id: u32, event: RpcEvent) -> Option<Value> {
        if self.session.is_empty() || self.session != token || self.active != Some(id) {
            return None;
        }
        let (kind, data) = match event {
            RpcEvent::Progress(s) => ("progress", json!(s)),
            RpcEvent::Stream(v) => ("stream", v),
            RpcEvent::Success(v) => ("result", v),
            RpcEvent::Cancelled => ("cancelled", Value::Null),
            RpcEvent::Error(_) => ("error", json!("请检查 JSON 语法、大小与嵌套深度")),
        };
        let mut result = json!({"session":token,"id":id,"kind":kind,"data":data});
        if result.to_string().len() > MAX {
            result = json!({"session":token,"id":id,"kind":"error","data":"响应过大"});
        }
        if result["kind"] != "progress" && result["kind"] != "stream" {
            self.active = None;
        }
        Some(result)
    }
}

#[test]
fn c1_gate_rejects_invalid_sources_payloads_and_late_events() {
    let mut gate = Gate {
        session: "new".into(),
        ..Default::default()
    };
    let request = json!({
        "source": PAGE,
        "message": {"session":"new", "method":"inspect", "id":1, "params":{"text":"{}", "slow":false}}
    }).to_string();
    for bad in [
        request.replace(PAGE, "https://json-editor.aurix.invalid.evil/index.html"),
        request.replace("inspect", "readSecret"),
        request.replace("new", "old"),
        request.replace("{}", &"a".repeat(MAX)),
        request.replace("\"slow\"", "\"secret\":true,\"slow\""),
    ] {
        assert!(gate.accept(&bad).is_none());
    }
    assert!(gate.accept(&request).is_some());
    assert!(gate.reply("old", 1, RpcEvent::Cancelled).is_none());
    assert!(gate.reply("new", 2, RpcEvent::Cancelled).is_none());
    assert!(gate.reply("new", 1, RpcEvent::Cancelled).is_some());
    assert!(gate.reply("new", 1, RpcEvent::Success(json!(42))).is_none());
    assert!(gate.accept(&request).is_none());
    assert!(gate.accept(&request.replace(":1", ":2")).is_some());
    let oversized = gate
        .reply("new", 2, RpcEvent::Success(json!("x".repeat(MAX))))
        .unwrap();
    assert_eq!(oversized["kind"], "error");
    assert!(gate.active.is_none());
    gate.session.clear();
    assert!(gate.accept(&request.replace(":1", ":3")).is_none());
}

#[test]
#[ignore = "run via scripts/webview_lab/run.ps1"]
fn c1_detached_editor() {
    let fixture = TaskFiles::for_test();
    let dir = fixture.path().join("json-editor");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("plugin.json"),r#"{"id":"json-editor","name":"JSON","version":"1.0.0","backend":{"runtime":"python","entry":"editor.py"},"commands":[{"id":"edit","title":"Edit","match":{"query":".+"}}]}"#).unwrap();
    fs::write(
        dir.join("editor.py"),
        include_bytes!("../../../scripts/webview_lab/editor.py"),
    )
    .unwrap();
    let registry = Registry::scan_fixture(fixture.path());
    let id = registry.command_id("json-editor", "edit");
    let mut child = Command::new(std::env::var_os("AURIX_C1_EXE").unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(8);
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut gate = Gate::default();
    let mut running: Option<(String, u32, RpcTask)> = None;
    let mut retired = 0;
    loop {
        // Sleep until the adapter speaks when no Python response is outstanding.
        let incoming = if running.is_some() {
            rx.recv_timeout(Duration::from_millis(8))
        } else {
            rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        };
        match incoming {
            Ok(line) if line == "close" || line.starts_with("open ") => {
                gate = Gate::default();
                if let Some((_, _, task)) = running.take() {
                    task.cancel();
                    if std::env::var("AURIX_C1_MODE").as_deref() == Ok("Auto") {
                        assert_eq!(
                            task.events.recv_timeout(Duration::from_secs(5)).unwrap(),
                            RpcEvent::Cancelled
                        );
                        retired += 1;
                    }
                }
                registry.workers.retire(None);
                if let Some(token) = line.strip_prefix("open ") {
                    gate.session = token.into();
                }
            }
            Ok(line) => {
                let Some(m) = gate.accept(&line) else {
                    continue;
                };
                if let Some(p) = m.params {
                    match registry.call(&id, "inspect", json!(p), eframe::egui::Context::default())
                    {
                        Ok(task) => running = Some((m.session, m.id, task)),
                        Err(e) => writeln!(
                            input,
                            "{}",
                            gate.reply(&m.session, m.id, RpcEvent::Error(e)).unwrap()
                        )
                        .unwrap(),
                    }
                } else if let Some((_, _, task)) = &running {
                    task.cancel();
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
        if let Some((token, seq, task)) = &running {
            while let Ok(event) = task.events.try_recv() {
                if let Some(reply) = gate.reply(token, *seq, event) {
                    if writeln!(input, "{reply}").is_err() {
                        break;
                    }
                }
            }
            if gate.active.is_none() {
                running = None;
            }
        }
    }
    if let Some((_, _, task)) = running {
        task.cancel();
    }
    assert!(child.wait().unwrap().success());
    if std::env::var("AURIX_C1_MODE").as_deref() == Ok("Auto") {
        assert_eq!(
            retired,
            std::env::var("AURIX_C1_CYCLES")
                .unwrap()
                .parse::<usize>()
                .unwrap()
        );
    }
}
