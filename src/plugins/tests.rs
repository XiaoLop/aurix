use std::{fs, path::Path};

use super::*;
use crate::plugins::python::TaskFiles;

#[test]
fn native_frontends_validate_registration_and_can_call_a_registered_rust_backend() {
    use aurix_plugin_sdk::{RpcEvent, egui::Context};
    use serde_json::json;

    let root = TaskFiles::for_test();
    let commands = json!([{"id":"echo", "title":"Echo", "match":{"query":{"mode":"any"}}}]);
    fixture(
        root.path(),
        "legacy",
        manifest("legacy", "main.py", commands.clone()),
    );
    fixture(
        root.path(),
        "native",
        json!({
            "schemaVersion":2, "id":"native", "commands":commands,
            "frontend":{"kind":"native_rust", "uiId":"test.native"},
            "backend":{"runtime":"rust"}
        }),
    );
    fixture(
        root.path(),
        "unknown",
        json!({
            "schemaVersion":2, "id":"unknown", "commands":commands,
            "frontend":{"kind":"native_rust", "uiId":"test.missing"}
        }),
    );
    fixture(
        root.path(),
        "absent",
        json!({
            "schemaVersion":2, "id":"absent", "commands":commands,
            "frontend":{"kind":"native_rust"}
        }),
    );
    let mut ui = UiRegistry::default();
    ui.register("test.native", aurix_plugin_translation::create);
    ui.register_backend("native", |method, params, _| Ok(json!([method, params])));
    let (registry, diagnostics) = Registry::load_with_ui(root.path(), ui);
    assert_eq!(diagnostics.len(), 2);
    assert!(diagnostics.iter().any(|line| line.contains("test.missing")));
    assert!(diagnostics.iter().any(|line| line.contains("uiId")));
    assert!(registry.allows_panel(&registry.command_id("legacy", "echo")));
    let id = registry.command_id("native", "echo");
    assert!(matches!(
        registry.frontend(&id),
        Some((_, FrontendMode::EmbeddedOrDetached))
    ));
    let task = registry
        .call(&id, "echo", json!({"value": 2}), Context::default())
        .unwrap();
    assert_eq!(
        task.events
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap(),
        RpcEvent::Success(json!(["echo", {"value": 2}]))
    );
}

#[test]
fn reload_applies_valid_manifest_changes_and_keeps_unrelated_commands() {
    let root = TaskFiles::for_test();
    let commands = |title| {
        serde_json::json!([{
            "id": "run", "title": title, "match": {"query": {"mode": "any"}}
        }])
    };
    fixture(
        root.path(),
        "edit",
        manifest("edit", "main.py", commands("Before")),
    );
    fixture(
        root.path(),
        "keep",
        manifest("keep", "main.py", commands("Stable")),
    );
    fixture(
        root.path(),
        "remove",
        manifest("remove", "main.py", commands("Remove")),
    );
    let (mut registry, diagnostics) = Registry::load(root.path());
    assert!(diagnostics.is_empty());
    let keep = registry
        .matching("", &[], None)
        .into_iter()
        .find(|command| command.title == "Stable")
        .unwrap()
        .id;

    fs::write(
        root.path().join("edit/plugin.json"),
        manifest("edit", "main.py", commands("After")).to_string(),
    )
    .unwrap();
    fixture(
        root.path(),
        "add",
        manifest("add", "main.py", commands("Added")),
    );
    fs::remove_file(root.path().join("remove/plugin.json")).unwrap();
    fs::remove_file(root.path().join("remove/main.py")).unwrap();
    fs::remove_dir(root.path().join("remove")).unwrap();
    fixture(
        root.path(),
        "broken",
        manifest("broken", "main.py", commands("Invalid")),
    );
    fs::write(root.path().join("broken/plugin.json"), "{").unwrap();

    let report = registry.reload();
    assert!(report.applied);
    assert_eq!(report.changed, ["add", "edit", "remove"]);
    assert_eq!(report.diagnostics.len(), 1);
    assert!(report.diagnostics[0].contains("broken"));
    assert_eq!(registry.worker_revision(&keep), 0);
    let commands = registry.matching("", &[], None);
    assert_eq!(
        commands
            .iter()
            .map(|command| command.title)
            .collect::<Vec<_>>(),
        ["Added", "After", "Stable"]
    );
    assert_eq!(registry.worker_revision(&commands[1].id), 1);
    assert!(registry.reload().changed.is_empty());
    assert_eq!(registry.revision(), 1);
    registry.root = root.path().join("missing");
    let failed = registry.reload();
    assert!(!failed.applied);
    assert_eq!(registry.matching("", &[], None).len(), 3);
}
fn manifest(id: &str, entry: &str, commands: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "schemaVersion": 1,
        "id": id,
        "runtime": "python",
        "entry": entry,
        "commands": commands
    })
}

fn fixture(root: &Path, name: &str, manifest: serde_json::Value) {
    let dir = root.join(name);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    fs::write(dir.join("main.py"), "# fixture").unwrap();
}

#[test]
fn registry_isolates_bad_plugins_and_matches_entire_attachment_group() {
    let root = TaskFiles::for_test();
    let commands = serde_json::json!([
        {
            "id": "extract",
            "title": "提取",
            "match": {
                "attachments": { "kinds": ["file"], "extensions": [".pdf"], "min": 1, "max": 1 },
                "query": { "mode": "any" }
            }
        },
        {
            "id": "summary",
            "title": "汇总",
            "match": {
                "attachments": { "kinds": ["file"], "extensions": [".pdf"], "min": 1, "max": 1 },
                "query": { "mode": "prefix", "values": ["总结", "Sum"] }
            }
        }
    ]);
    fixture(
        root.path(),
        "a-bad-entry",
        manifest("pdf", "../outside.py", commands.clone()),
    );
    fixture(
        root.path(),
        "b-valid",
        manifest("pdf", "main.py", commands.clone()),
    );
    fixture(
        root.path(),
        "c-duplicate-plugin",
        manifest("pdf", "main.py", commands.clone()),
    );
    fixture(
        root.path(),
        "d-duplicate-command",
        manifest(
            "broken",
            "main.py",
            serde_json::json!([commands[0], commands[0]]),
        ),
    );
    fs::write(root.path().join("outside.py"), "# outside the plugin").unwrap();
    fs::create_dir(root.path().join("e-bad-json")).unwrap();
    fs::write(root.path().join("e-bad-json/plugin.json"), "{").unwrap();

    let (registry, errors) = Registry::load(root.path());
    assert_eq!(errors.len(), 4, "{errors:?}");
    assert_eq!(registry.plugins.len(), 1);
    let pdf = Attachment::File(PathBuf::from(r"D:\资料 备份\报告.PdF"));
    let text = Attachment::Text(" 保留原文 ".into());
    let other = Attachment::File(PathBuf::from(r"D:\资料 备份\图片.png"));
    assert!(registry.matching("", &[], None).is_empty());
    assert!(registry.matching("", &[&other], None).is_empty());
    assert!(registry.matching("总结", &[&pdf, &text], None).is_empty());
    assert_eq!(
        registry.matching("   ", &[&pdf], None)[0].id.command,
        "extract"
    );
    for query in [" 总结一下  ", "  SUMmarize  ", "hz", "zj 正文", "zongjie"] {
        let ids: Vec<_> = registry
            .matching(query, &[&pdf], None)
            .into_iter()
            .map(|candidate| candidate.id.command)
            .collect();
        let expected = if query == "hz" {
            ["summary", "extract"]
        } else {
            ["extract", "summary"]
        };
        assert_eq!(ids, expected);
    }
}

#[test]
fn exact_and_empty_queries_can_match_text_attachments() {
    let rules = |mode| {
        serde_json::from_value::<Rules>(serde_json::json!({
            "attachments": { "kinds": ["text"], "min": 1, "max": 2 },
            "query": mode
        }))
        .unwrap()
    };
    let exact = rules(serde_json::json!({ "mode": "exact", "values": [" Format "] }));
    let exact_or_empty = rules(serde_json::json!({ "mode": "exact", "values": [" Format "], "allowEmpty": true }));
    let empty = rules(serde_json::json!({ "mode": "empty" }));
    let input = Attachment::Text("你好".into());
    assert!(exact.matches("", "format", &[&input], None));
    assert!(!exact.matches("", "", &[&input], None));
    assert!(exact_or_empty.matches("", "", &[&input], None));
    assert!(exact_or_empty.matches("", "format", &[&input], None));
    assert!(!exact_or_empty.matches("", "other", &[&input], None));
    assert!(!exact.matches("", "format json", &[&input], None));
    assert!(exact.matches("格式化", "gsh", &[&input], None));
    assert!(!exact.matches("格式化", "gsh", &[], None));
    assert!(empty.matches("", "", &[&input, &input], None));
    assert!(!empty.matches("", "", &[&input, &input, &input], None));
    assert!(!empty.matches("", "format", &[&input], None));
}

#[test]
fn window_context_filters_matches_and_preserves_normal_attachment_counts() {
    let fixture_root = TaskFiles::for_test();
    let commands = serde_json::json!([
        {"id":"generic","title":"普通命令","match":{"attachments":{"max":0},"query":{"mode":"empty"}}},
        {"id":"app-only","title":"仅应用","match":{"attachments":{"appIds":["editor.EXE"],"max":0},"query":{"mode":"empty"}}},
        {"id":"window","title":"窗口命令","match":{"attachments":{"kinds":["window"],"appIds":["Synthesis.Editor_123!App"],"min":1,"max":1},"query":{"mode":"empty"}}},
        {"id":"window-file","title":"窗口与文件","match":{"attachments":{"kinds":["window","file"],"extensions":[".txt"],"appIds":["c:/tools/editor.exe"],"min":2,"max":2},"query":{"mode":"empty"}}}
    ]);
    fixture(
        fixture_root.path(),
        "context",
        manifest("sample-context", "main.py", commands),
    );
    let (registry, errors) = Registry::load(fixture_root.path());
    assert!(errors.is_empty(), "{errors:?}");
    let editor = WindowContext::new(
        "合成编辑窗口".into(),
        Some(PathBuf::from(r"C:\Tools\Editor.exe")),
        Some("synthesis.editor_123!App".into()),
    );
    let other = WindowContext::new(
        "其他合成窗口".into(),
        Some(PathBuf::from(r"C:\Tools\Other.exe")),
        None,
    );
    let text = Attachment::File(PathBuf::from(r"C:\Synthetic\Fixture.TXT"));
    let pdf = Attachment::File(PathBuf::from(r"C:\Synthetic\Fixture.PDF"));
    let ids = |attachments: &[&Attachment], window: Option<&WindowContext>| {
        registry
            .matching("", attachments, window)
            .into_iter()
            .map(|result| result.id.command)
            .collect::<Vec<_>>()
    };

    assert_eq!(ids(&[], None), ["generic"]);
    assert_eq!(ids(&[], Some(&other)), ["generic"]);
    assert_eq!(ids(&[], Some(&editor)), ["generic", "app-only", "window"]);
    assert_eq!(ids(&[&text], Some(&editor)), ["window-file"]);
    assert!(ids(&[&pdf], Some(&editor)).is_empty());
    assert!(ids(&[&text], Some(&other)).is_empty());
}

fn batch_fixture(root: &Path) -> Registry {
    fixture(
        root,
        "batch",
        manifest(
            "batch",
            "main.py",
            serde_json::json!([{
                "id": "all",
                "title": "批量处理",
                "match": {
                    "attachments": { "kinds": ["file"], "min": 2, "max": 3 },
                    "query": { "mode": "any" }
                }
            }]),
        ),
    );
    let (registry, errors) = Registry::load(root);
    assert!(errors.is_empty());
    registry
}

#[test]
fn batch_matching_and_execution_validate_the_same_count_limits() {
    let root = TaskFiles::for_test();
    let registry = batch_fixture(root.path());
    let files: Vec<_> = (0..4)
        .map(|index| Attachment::File(format!("file-{index}.png").into()))
        .collect();
    let matches = |count| registry.matching("", &files[..count].iter().collect::<Vec<_>>(), None);
    assert!(matches(1).is_empty());
    assert_eq!(matches(3).len(), 1);
    assert!(matches(4).is_empty());
    let error = registry.start(
        matches(2)[0].id.clone(),
        String::new(),
        files,
        None,
        eframe::egui::Context::default(),
    );
    assert!(matches!(error, Err(message) if message.contains("不符合命令条件")));
}

#[test]
#[ignore = "requires the Python runtime described in README"]
fn batch_plugin_receives_every_file_in_drop_order() {
    use std::time::{Duration, Instant};

    let root = TaskFiles::for_test();
    let registry = batch_fixture(root.path());
    fs::write(
        root.path().join("batch/main.py"),
        r#"from pathlib import Path

def run(command_id, attachments, query, progress):
    assert command_id == "all"
    assert all(item["kind"] == "file" for item in attachments)
    return "|".join(Path(item["path"]).read_text(encoding="utf-8") for item in attachments)
"#,
    )
    .unwrap();
    let attachments: Vec<_> = ["first", "second", "third"]
        .into_iter()
        .map(|text| {
            let path = root.path().join(format!("{text}.txt"));
            fs::write(&path, text).unwrap();
            Attachment::File(path)
        })
        .collect();
    let id = registry.matching("", &attachments.iter().collect::<Vec<_>>(), None)[0]
        .id
        .clone();
    let task = registry
        .start(
            id,
            String::new(),
            attachments,
            None,
            eframe::egui::Context::default(),
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match task
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap()
        {
            TaskEvent::Result(text) => {
                assert_eq!(text, "first|second|third");
                break;
            }
            TaskEvent::Error(error) => panic!("{error}"),
            TaskEvent::Cancelled => panic!("batch plugin stopped without returning a result"),
            TaskEvent::Progress(_) => {}
            TaskEvent::View(_) => panic!("batch fixture unexpectedly returned a view"),
        }
    }
}
