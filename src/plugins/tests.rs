use std::{fs, path::Path};

use super::*;
use crate::plugins::python::TaskFiles;

impl Registry {
    pub(crate) fn scan_fixture(root: &Path) -> Self {
        let ui = UiRegistry::built_in();
        let (plugins, errors, _) = Self::scan(root, &ui, &[]).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        Self {
            plugins,
            ui,
            root: root.to_owned(),
            ..Self::default()
        }
    }
}

#[test]
fn a1_plugin_identity_does_not_restrict_command_ids() {
    let root = TaskFiles::for_test();
    let commands = serde_json::json!([{"id":"Run","title":"Run","match":{"query":"(?s).*"}}]);
    for (index, id) in [
        "Mixed",
        "-start",
        "_start",
        "con",
        "nul",
        "aux",
        "prn",
        "lpt9",
        "com1",
        &"a".repeat(65),
    ]
    .iter()
    .enumerate()
    {
        fixture(
            root.path(),
            &format!("bad{index}"),
            manifest(id, "main.py", commands.clone()),
        );
    }
    for id in ["0-test_ok", "computer", "com10", &"a".repeat(64)] {
        fixture(root.path(), id, manifest(id, "main.py", commands.clone()));
    }
    let (plugins, errors, _) = Registry::scan(root.path(), &UiRegistry::built_in(), &[]).unwrap();
    assert_eq!(plugins.len(), 4);
    assert_eq!(errors.len(), 10);
    assert!(errors.iter().all(|e| e.contains("id:")));
}

#[test]
fn a1_invalid_quick_tools_report_the_source_field() {
    let root = TaskFiles::for_test();
    for case in [
        "missing",
        "not-self",
        "embedded",
        "attachment",
        "declarative",
    ] {
        let mut sample: serde_json::Value =
            serde_json::from_str(include_str!("../../plugins/translation/plugin.json")).unwrap();
        sample["id"] = case.into();
        let field = match case {
            "missing" => {
                sample["commands"][1]["quickTool"] = "missing".into();
                1
            }
            "not-self" => {
                sample["commands"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("quickTool");
                1
            }
            "embedded" => {
                sample["frontend"]["mode"] = "embedded".into();
                0
            }
            "attachment" => {
                sample["commands"][0]["match"]["attachments"] = serde_json::json!({"min":1});
                0
            }
            _ => {
                sample["frontend"] = serde_json::json!({"kind":"declarative"});
                0
            }
        };
        fixture(root.path(), case, sample);
        let error = Plugin::load(&root.path().join(case), &UiRegistry::built_in())
            .err()
            .expect("invalid quickTool accepted");
        assert!(
            error.contains(&format!("commands[{field}].quickTool")),
            "{case}: {error}"
        );
    }
}

#[test]
#[ignore = "requires uv and CLI development dependencies"]
fn b1_generated_package_loads_like_its_source_directory() {
    use std::process::Command;
    let temp = TaskFiles::for_test();
    let root = temp.path().join("中文 开发目录");
    fs::create_dir(&root).unwrap();
    let script = resource_root().unwrap().join("scripts/aurix_plugin.py");
    let cli = |args: &[&str]| {
        let result = Command::new("uv")
            .args(["run", "--script"])
            .arg(&script)
            .args(args)
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    };
    let ui = UiRegistry::built_in();
    for (id, template) in [("greet", "command"), ("fruits", "form")] {
        cli(&["create", id, "--template", template]);
        let dir = root.join(id);
        let source = Plugin::load(&dir, &ui).unwrap();
        cli(&["pack", id]);
        let package = dir.join(format!("dist/{id}-0.1.0.aurix"));
        cli(&["validate", package.to_str().unwrap()]);
        let parsed = install::package::Package::open(&package).unwrap();
        assert_eq!(parsed.manifest.id, id);
        assert_eq!(parsed.files.len(), 3);
        let mut corrupt = fs::read(&package).unwrap();
        corrupt[75] ^= 1;
        assert!(install::package::Package::parse(&corrupt).is_err());
        let unpacked = root.join(format!("{id}-unpacked"));
        // Only extract the verified test archive just generated in this private directory.
        assert!(Command::new(std::env::var_os("AURIX_PYTHON").unwrap_or_else(|| "python".into()))
            .args(["-I", "-m", "zipfile", "-e"])
            .arg(package)
            .arg(&unpacked)
            .status()
            .unwrap().success());
        let restored = Plugin::load(&unpacked, &ui).unwrap();
        assert!(source.manifest == restored.manifest);
        assert_eq!(fs::read(source.entry.unwrap()).unwrap(), fs::read(restored.entry.unwrap()).unwrap());
    }
}

#[test]
fn b1_resources_are_required_and_dist_does_not_reload_workers() {
    let root = TaskFiles::for_test();
    let mut data = manifest("sample", "main.py", serde_json::json!([{"id":"run","title":"Run"}]));
    data["resources"] = serde_json::json!(["assets/hello.txt"]);
    fixture(root.path(), "sample", data);
    let dir = root.path().join("sample");
    let ui = UiRegistry::built_in();
    assert!(Plugin::load(&dir, &ui).err().unwrap().contains("resources"));
    fs::create_dir(dir.join("assets")).unwrap();
    fs::write(dir.join("assets/hello.txt"), "hello").unwrap();
    let before = Plugin::load(&dir, &ui).unwrap();
    fs::create_dir(dir.join("dist")).unwrap();
    fs::write(dir.join("dist/sample.aurix"), "build").unwrap();
    assert!(before == Plugin::load(&dir, &ui).unwrap());
    fs::write(dir.join("assets/hello.txt"), "world").unwrap();
    assert!(before != Plugin::load(&dir, &ui).unwrap());
}

#[test]
fn a2_helper_edit_changes_content_fingerprint() {
    let root = TaskFiles::for_test();
    fixture(
        root.path(),
        "edit",
        manifest(
            "edit",
            "main.py",
            serde_json::json!([{"id":"run","title":"Run","match":{"query":"(?s).*"}}]),
        ),
    );
    let directory = root.path().join("edit");
    fs::write(directory.join("main.py"), "import helper\n").unwrap();
    let helper = directory.join("helper.py");
    fs::write(&helper, "value = 1").unwrap();
    let ui = UiRegistry::built_in();
    let before = Plugin::load(&directory, &ui).unwrap();
    fs::write(helper, "value = 2").unwrap();
    assert!(before != Plugin::load(&directory, &ui).unwrap());
}

#[test]
fn a1_scan_rejects_v1_and_v2_beside_malformed_manifest() {
    let root = TaskFiles::for_test();
    for (name, sample) in [
        ("calculator", include_str!("fixtures/v1.json")),
        ("translation", include_str!("fixtures/v2.json")),
        ("broken", "{"),
    ] {
        let dir = root.path().join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("plugin.json"), sample).unwrap();
        fs::write(dir.join("main.py"), "# fixture").unwrap();
    }
    let (plugins, errors, _) = Registry::scan(root.path(), &UiRegistry::built_in(), &[]).unwrap();
    assert_eq!(errors.len(), 3);
    assert!(plugins.is_empty());
    assert_eq!(
        errors
            .iter()
            .filter(|e| e.contains("schemaVersion"))
            .count(),
        2
    );
}

#[test]
fn native_frontends_validate_registration_and_can_call_a_registered_rust_backend() {
    use aurix_plugin_sdk::{RpcEvent, egui::Context};
    use serde_json::json;

    let root = TaskFiles::for_test();
    let commands = json!([{"id":"echo", "title":"Echo", "match":{"query":"(?s).*"}}]);
    fixture(
        root.path(),
        "legacy",
        manifest("legacy", "main.py", commands.clone()),
    );
    fixture(
        root.path(),
        "native",
        json!({
            "name":"Native","version":"1.0.0", "id":"native", "commands":commands,
            "permissions":["notification"],
            "frontend":{"kind":"native_rust", "uiId":"test.native"},
            "backend":{"runtime":"rust"}
        }),
    );
    fixture(
        root.path(),
        "unknown",
        json!({
            "name":"Native","version":"1.0.0", "id":"unknown", "commands":commands,
            "frontend":{"kind":"native_rust", "uiId":"test.missing"}
        }),
    );
    fixture(
        root.path(),
        "absent",
        json!({
            "name":"Native","version":"1.0.0", "id":"absent", "commands":commands,
            "frontend":{"kind":"native_rust"}
        }),
    );
    let mut ui = UiRegistry::default();
    ui.register("test.native", aurix_plugin_translation::create);
    ui.register_backend("native", |method, params, tx| {
        tx.toast().success("已完成");
        Ok(json!([method, params]))
    });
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
    assert_eq!(registry.take_toast().unwrap().title, "已完成");
}

#[test]
fn reload_applies_valid_manifest_changes_and_keeps_unrelated_commands() {
    let root = TaskFiles::for_test();
    let commands = |title| {
        serde_json::json!([{
            "id": "run", "title": title, "match": {"query": "(?s).*"}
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
        .matching("value", &[], None)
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
    let commands = registry.matching("value", &[], None);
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
    assert_eq!(registry.matching("value", &[], None).len(), 3);
}
fn manifest(id: &str, entry: &str, commands: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "name": "Sample", "version": "1.0.0", "id": id, "permissions":["files.read","window"],
        "frontend": {"kind": "declarative"},
        "backend": {"runtime": "python", "entry": entry},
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
fn toast_requires_current_grant_and_coalesces_until_the_next_frame() {
    let root = TaskFiles::for_test();
    let commands = serde_json::json!([{"id":"run","title":"Run","match":{"query":".*"}}]);
    for name in ["allowed", "denied"] {
        let mut plugin = manifest(name, "main.py", commands.clone());
        if name == "allowed" {
            plugin["permissions"] = serde_json::json!(["notification"]);
        }
        fixture(root.path(), name, plugin);
    }
    let mut registry = Registry::scan_fixture(root.path());
    let (tx, rx) = std::sync::mpsc::channel();
    registry.set_launcher_waker(move || tx.send(()).unwrap());
    let denied = registry.command_id("denied", "run");
    assert!(!registry.toast_sender(&denied).success("未授权"));
    let id = registry.command_id("allowed", "run");
    let toast = registry.toast_sender(&id);
    assert!(!toast.info("   "));
    assert!(!toast.error("多行\n消息"));
    assert!(!toast.info("长".repeat(81)));
    assert!(!toast.color("无效颜色", "#中中"));
    assert!(toast.color("颜色", "#123456"));
    assert!(toast.warning("已替换"));
    assert_eq!(rx.try_iter().count(), 1);
    let request = registry.take_toast().unwrap();
    assert_eq!(request.kind, aurix_plugin_sdk::ToastKind::Warning);
    assert_eq!(request.title, "已替换");
    assert!(registry.take_toast().is_none());
    assert!(toast.info("旧会话"));
    registry.refresh_workers(Some(&["allowed"]));
    assert!(registry.take_toast().is_none());
    registry.set_enabled("allowed", false);
    assert!(!registry.toast_sender(&id).enabled());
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
                "query": "(?s).*"
            }
        },
        {
            "id": "summary",
            "title": "汇总","keywords":["总结"],
            "match": {
                "attachments": { "kinds": ["file"], "extensions": [".pdf"], "min": 1, "max": 1 },
                "query": "(?i)^ *(总结|sum|zj )"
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
        let expected = if query == "hz" || query == "zongjie" {
            ["summary", "extract"]
        } else {
            ["extract", "summary"]
        };
        assert_eq!(ids, expected);
    }
}

#[test]
fn exact_and_empty_queries_can_match_text_attachments() {
    let root = TaskFiles::for_test();
    fixture(
        root.path(),
        "format",
        manifest(
            "format",
            "main.py",
            serde_json::json!([{"id":"fmt","title":"格式化","keywords":[" Format "],"match":{"attachments":{"kinds":["text"],"min":1,"max":2}}}]),
        ),
    );
    let registry = Registry::scan_fixture(root.path());
    let input = Attachment::Text("你好".into());
    for q in ["", "format", "gsh"] {
        assert_eq!(registry.matching(q, &[&input], None).len(), 1);
        assert!(registry.matching(q, &[], None).is_empty());
    }
    assert!(
        registry
            .matching("", &[&input, &input, &input], None)
            .is_empty()
    );
    assert!(registry.matching("format json", &[&input], None).is_empty());
}

#[test]
fn window_context_filters_matches_and_preserves_normal_attachment_counts() {
    let fixture_root = TaskFiles::for_test();
    let commands = serde_json::json!([
        {"id":"generic","title":"普通命令","match":{"attachments":{"max":0},"query":"^$"}},
        {"id":"app-only","title":"仅应用","match":{"attachments":{"appIds":["editor.EXE"],"max":0},"query":"^$"}},
        {"id":"window","title":"窗口命令","match":{"attachments":{"kinds":["window"],"appIds":["Synthesis.Editor_123!App"],"min":1,"max":1},"query":"^$"}},
        {"id":"window-file","title":"窗口与文件","match":{"attachments":{"kinds":["window","file"],"extensions":[".txt"],"appIds":["c:/tools/editor.exe"],"min":2,"max":2},"query":"^$"}}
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
    assert_eq!(ids(&[], Some(&editor)), ["app-only", "generic", "window"]);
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
                    "query": "(?s).*"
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
        serde_json::json!({}),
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

def run(command_id, attachments, query, params, progress):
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
            serde_json::json!({}),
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

#[path = "../../examples/native-echo/lib.rs"]
mod native_echo;

#[test]
fn a1_shared_schema_cases_and_registered_examples() {
    let mut ui = UiRegistry::built_in();
    ui.register("example.echo", native_echo::create);
    for (folder, count) in [("plugins", 3), ("examples", 8)] {
        let (plugins, errors, _) = Registry::scan(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join(folder),
            &ui,
            &[],
        )
        .unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(plugins.len(), count);
    }
    let (registry, errors) = Registry::load(&resource_root().unwrap().join("plugins"));
    assert!(errors.is_empty(), "{errors:?}");
    let ids: HashSet<_> = BUNDLED.iter().map(|item| &item.id).collect();
    assert_eq!(ids.len(), BUNDLED.len());
    assert_eq!(ids, registry.plugins.iter().map(|p| &p.manifest.id).collect());
    for item in BUNDLED.iter() {
        if let Some(command) = &item.default_tool {
            let id = registry.command_id(&item.id, command);
            assert_eq!(registry.tool_key(&id), Some(format!("{}/{command}", item.id)));
            assert!(registry.command_icon(&id).is_some());
        }
    }
    let root = TaskFiles::for_test();
    let sample: serde_json::Value =
        serde_json::from_str(include_str!("../../examples/uppercase/plugin.json")).unwrap();
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("fixtures/invalid.json")).unwrap();
    for (i, case) in cases.iter().enumerate() {
        let mut data = sample.clone();
        let mut cursor = &mut data;
        for part in case["path"].as_str().unwrap().split('.') {
            cursor = if let Ok(n) = part.parse::<usize>() {
                &mut cursor[n]
            } else {
                &mut cursor[part]
            };
        }
        *cursor = case["value"].clone();
        let dir = i.to_string();
        fixture(root.path(), &dir, data);
        let err = Plugin::load(&root.path().join(dir), &ui)
            .err()
            .unwrap_or_else(|| panic!("accepted {case}"));
        let field = case["path"].as_str().unwrap().rsplit('.').next().unwrap();
        assert!(
            err.contains(field) || field == "frontend" && err.contains("trigger"),
            "{case} {err}"
        );
    }
}

#[test]
fn external_content_matches_are_capped_and_require_selection_for_preview() {
    use serde_json::json;
    let builtins = TaskFiles::for_test();
    let external = TaskFiles::for_test();
    let plugin = |id: &str| {
        json!({
            "id": id, "name": "Formatter", "version": "1.0.0",
            "backend": {"runtime":"python","entry":"main.py"},
            "commands": [
                {"id":"object", "title":"Format JSON", "trigger":"responsive", "match":{"features":["json"]}},
                {"id":"pattern", "title":"Pattern", "trigger":"responsive", "match":{"query":".*"}},
                {"id":"any", "title":"Any text", "trigger":"responsive", "match":{"features":["text"]}}
            ]
        })
    };
    fixture(external.path(), "external", plugin("external"));
    fixture(builtins.path(), "extra", plugin("extra"));
    let (registry, errors) = Registry::load_sources(
        builtins.path(),
        UiRegistry::built_in(),
        vec![(Source::Installed, external.path().join("external"))],
    );
    assert!(errors.is_empty(), "{errors:?}");
    let query = r#"{"a":1}"#;
    let matches = registry.matching(query, &[], None);
    assert_eq!(matches.len(), 6);
    for hit in matches {
        assert!(!hit.builtin && !hit.matched_name && !hit.auto_preview);
        let expected = match hit.id.command() {
            "object" => Tier::Regular,
            "pattern" => Tier::Weak,
            "any" => Tier::Fallback,
            _ => unreachable!(),
        };
        assert_eq!(hit.tier, expected);
        let selected = registry.matching_for(query, Feature::Json, &[], None, Some(&hit.id));
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].id, hit.id);
        assert!(selected[0].auto_preview);
    }
    let exact = registry.matching("Format JSON", &[], None);
    assert_eq!(exact[0].tier, Tier::PinnedExact);
    assert!(exact[0].matched_name && !exact[0].auto_preview);
}

#[test]
fn bundled_id_cannot_be_claimed_by_an_unrelated_plugin() {
    let builtins = TaskFiles::for_test();
    let external = TaskFiles::for_test();
    let fake = manifest(
        "calculator",
        "main.py",
        serde_json::json!([{"id":"run","title":"Run"}]),
    );
    fixture(builtins.path(), "fake", fake.clone());
    fixture(external.path(), "calculator", fake);
    let (registry, errors) = Registry::load_sources(
        builtins.path(),
        UiRegistry::built_in(),
        vec![(Source::Installed, external.path().join("calculator"))],
    );
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors.iter().all(|message| message.contains("id:")));
    assert!(registry.plugins.is_empty());
}

#[test]
fn bare_numbers_do_not_match_digits_inside_a_command_name() {
    let root = TaskFiles::for_test();
    fixture(root.path(), "sample", manifest("sample", "main.py", serde_json::json!([
        {"id":"tool64","title":"Tool64","keywords":["t64"]}
    ])));
    let registry = Registry::scan_fixture(root.path());
    for number in ["6", "64"] {
        assert!(registry.matching(number, &[], None).is_empty());
    }
    let hits = registry.matching("t64", &[], None);
    assert_eq!(hits[0].id.command(), "tool64");
    assert_eq!(hits[0].tier, Tier::PinnedExact);
}

#[test]
fn a1_discovery_and_reload_preserve_trusted_identity() {
    use serde_json::json;
    let builtins = TaskFiles::for_test();
    let external = TaskFiles::for_test();
    let sample = |id, pattern: &str| {
        manifest(
            id,
            "main.py",
            json!([{"id":"run","title":"Run","keywords":[" common "],"match":{"query":pattern}}]),
        )
    };
    fixture(builtins.path(), "core", sample("core", "^x$"));
    fixture(external.path(), "shadow", sample("core", "^y$"));
    fixture(external.path(), "user", sample("user", "^common$"));
    fixture(external.path(), "dev", sample("dev", "["));
    let extra = vec![
        (Source::Development, external.path().join("shadow")),
        (Source::Development, external.path().join("dev")),
        (Source::Installed, external.path().join("user")),
    ];
    let (mut r, errors) = Registry::load_sources(builtins.path(), UiRegistry::built_in(), extra);
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert_eq!(r.discoveries.len(), 4);
    assert_eq!(r.discoveries[1].source, Source::Installed);
    assert_eq!(r.discoveries[2].directory, external.path().join("shadow"));
    assert!(
        r.discoveries[3]
            .error
            .as_deref()
            .unwrap()
            .contains("commands[0].match.query")
    );
    let hits = r.matching("common", &[], None);
    assert_eq!(hits.len(), 2);
    assert!(
        hits.iter()
            .all(|c| c.tier == Tier::PinnedExact && c.conflict)
    );
    r.set_enabled("user", false);
    assert!(!r.matching("common", &[], None)[0].conflict);
    assert!(r.reload().changed.is_empty());
    assert!(!r.matching("common", &[], None)[0].conflict);
    r.set_enabled("user", true);
    assert!(r.matching("common", &[], None)[0].conflict);
    assert_eq!(r.matching("x", &[], None).len(), 1);
    assert!(r.matching("y", &[], None).is_empty());
    fs::write(
        external.path().join("dev/plugin.json"),
        sample("dev", "^ y $").to_string(),
    )
    .unwrap();
    assert_eq!(r.reload().changed, ["dev"]);
    assert_eq!(r.matching(" y ", &[], None).len(), 1);
    assert!(r.matching("y", &[], None).is_empty());
}

#[test]
fn a2_development_watcher_persists_debounces_and_detaches() {
    let temp = TaskFiles::for_test();
    let root = temp.path().join("plugins");
    fs::create_dir(&root).unwrap();
    fixture(
        temp.path(),
        "dev",
        manifest(
            "dev",
            "main.py",
            serde_json::json!([{"id":"run","title":"Run"}]),
        ),
    );
    let dev = temp.path().join("dev");
    let mut settings = crate::storage::Settings::open(temp.path().join("settings.db")).unwrap();
    let (mut r, _) = Registry::restore(&root, Some(&settings));
    let (wake, ready) = std::sync::mpsc::channel();
    let scanner = Scanner::new(&r, move || {
        let _ = wake.send(());
    })
    .unwrap();
    r.development(Some(&mut settings), dev.clone(), true)
        .unwrap();
    scanner.request(&r);
    let wait = |r: &mut Registry| {
        for _ in 0..200 {
            if let Some(report) = scanner.poll(r) {
                return report;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        panic!("scanner timeout")
    };
    ready.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(wait(&mut r).changed, ["dev"]);
    assert!(Registry::restore(&root, Some(&settings)).0.available("dev"));
    fs::write(dev.join("helper.py"), "value=2").unwrap();
    fs::write(dev.join("helper.py"), "value=3").unwrap();
    ready.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(wait(&mut r).changed, ["dev"]);
    r.development(Some(&mut settings), dev.canonicalize().unwrap(), false)
        .unwrap();
    assert!(!r.available("dev"));
    assert!(!Registry::restore(&root, Some(&settings)).0.available("dev"));
    assert!(dev.exists());
}

#[test]
#[ignore = "requires Python"]
fn a2_helper_reload_crash_retry_disable_and_shutdown() {
    use std::{
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        time::Duration,
    };
    use windows_sys::Win32::{
        Foundation::WAIT_OBJECT_0,
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    let temp = TaskFiles::for_test();
    let root = temp.path().join("plugins");
    fs::create_dir(&root).unwrap();
    for name in ["edit", "keep"] {
        fixture(
            &root,
            name,
            manifest(
                name,
                "main.py",
                serde_json::json!([{"id":"run","title":"Run","match":{"query":".+"}}]),
            ),
        );
        fs::write(root.join(name).join("helper.py"), "value=1").unwrap();
        fs::write(
            root.join(name).join("main.py"),
            r#"
import helper,os,time
def run(command_id,attachments,query,params,progress):
    if query=="crash":os._exit(7)
    if query=="slow":
        progress("ready")
        time.sleep(20)
    return f"{os.getpid()}:{helper.value}"
"#,
        )
        .unwrap();
    }
    let (mut r, errors) = Registry::load(&root);
    assert!(errors.is_empty(), "{errors:?}");
    let start = |r: &Registry, name: &str, q: &str| {
        r.start(
            r.command_id(name, "run"),
            q.into(),
            serde_json::json!({}),
            vec![],
            None,
            Default::default(),
        )
        .unwrap()
    };
    let recv = |t: &Task| t.events.recv_timeout(Duration::from_secs(8)).unwrap();
    let result = |r: &Registry, name: &str| match recv(&start(r, name, "test")) {
        TaskEvent::Result(text) => text,
        TaskEvent::Error(e) => panic!("{e}"),
        _ => panic!("unexpected response"),
    };
    let first = result(&r, "edit");
    let stable = result(&r, "keep");
    assert!(first.ends_with(":1"));
    let handle = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE,
            0,
            stable.split_once(':').unwrap().0.parse().unwrap(),
        )
    };
    assert!(!handle.is_null());
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    fs::write(root.join("edit/helper.py"), "value=2").unwrap();
    assert_eq!(r.reload().changed, ["edit"]);
    assert!(result(&r, "edit").ends_with(":2"));
    assert_eq!(result(&r, "keep"), stable);
    let task = start(&r, "edit", "slow");
    assert!(matches!(recv(&task), TaskEvent::Progress(_)));
    r.set_enabled("edit", false);
    assert!(matches!(recv(&task), TaskEvent::Cancelled));
    r.set_enabled("edit", true);
    for _ in 0..3 {
        assert!(matches!(
            recv(&start(&r, "edit", "crash")),
            TaskEvent::Error(_)
        ))
    }
    r.collect_crashes();
    assert!(!r.available("edit"));
    r.refresh_workers(Some(&["edit"]));
    assert!(result(&r, "edit").ends_with(":2"));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !r.shutdown_ready() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        unsafe { WaitForSingleObject(handle.as_raw_handle(), 2000) },
        WAIT_OBJECT_0
    );
}

#[test]
fn a2_log_rotation_is_bounded_and_per_plugin() {
    let root = TaskFiles::for_test();
    let path = plugin_log(root.path(), "edit");
    let stable = plugin_log(root.path(), "keep");
    log_to(Some(&stable), &["stable".into()]);
    for n in 0..4 {
        log_to(Some(&path), &[format!("{n}{}", "a".repeat(1200000))]);
    }
    for (ext, marker) in [("log", "3"), ("log.1", "2"), ("log.2", "1")] {
        let file = path.with_extension(ext);
        assert!(file.metadata().unwrap().len() <= 2 * 1024 * 1024);
        assert!(fs::read_to_string(file).unwrap().starts_with(marker));
    }
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 3);
    assert_eq!(diagnostics_tail(&stable).unwrap(), "stable");
}

#[test]
#[ignore = "measures background scans"]
fn a2_background_scan_100_plugins() {
    use std::time::{Duration, Instant};
    let temp = TaskFiles::for_test();
    let root = temp.path();
    for i in 0..100 {
        let id = format!("plugin-{i}");
        fixture(
            root,
            &id,
            manifest(
                &id,
                "main.py",
                serde_json::json!([{"id":"run","title":"Run","match":{"query":"^run$"}}]),
            ),
        );
    }
    let mut r = Registry::scan_fixture(root);
    let scanner = Scanner::new(&r, || {}).unwrap();
    let mut times = vec![];
    let mut apply = vec![];
    for i in 0..20 {
        fs::write(root.join("plugin-0/helper.py"), format!("value={i}")).unwrap();
        let start = Instant::now();
        scanner.request(&r);
        loop {
            let before = Instant::now();
            if let Some(report) = scanner.poll(&mut r) {
                apply.push(before.elapsed());
                times.push(start.elapsed());
                assert_eq!(report.changed, ["plugin-0"]);
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    times.sort();
    apply.sort();
    println!(
        "100 plugins scan P50 {:?} P95 {:?}, apply P50 {:?} P95 {:?}",
        times[9], times[18], apply[9], apply[18]
    );
}

mod webview_lab;
