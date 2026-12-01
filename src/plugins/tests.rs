use std::{fs, path::Path};

use super::*;
use crate::plugins::python::TaskFiles;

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
    let empty = rules(serde_json::json!({ "mode": "empty" }));
    let input = Attachment::Text("你好".into());
    assert!(exact.matches("", "format", &[&input], None));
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
