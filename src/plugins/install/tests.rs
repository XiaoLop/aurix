use super::*;
use std::{process::Command, time::Duration};

const ID: &str = "b2-demo";
fn build(root: &Path, version: &str, permissions: &[&str]) -> PathBuf {
    let dir = root.join(format!("source {version}"));
    fs::create_dir_all(&dir).unwrap();
    let m = serde_json::json!({"id":ID,"name":"本地演示","version":version,"backend":{"runtime":"python","entry":"main.py"},"permissions":permissions,"settings":[{"key":"prefix","type":"string","label":"前缀"}],"commands":[{"id":"run","title":"Run","match":{"query":".+"}}]});
    fs::write(dir.join("plugin.json"), m.to_string()).unwrap();
    fs::write(dir.join("main.py"),format!("from xl_tools_runtime import get_setting\nfrom pathlib import Path\nPath({:?}).touch()\ndef run(*args): return get_setting('prefix','')+'{version}'\n",root.join("executed").to_str().unwrap())).unwrap();
    let result = Command::new("uv")
        .args(["run", "--script"])
        .arg(resource_root().unwrap().join("scripts/aurix_plugin.py"))
        .arg("pack")
        .arg(&dir)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    dir.join(format!("dist/{ID}-{version}.aurix"))
}
fn active(store: &Store) -> PathBuf {
    let (paths, errors) = store.sources();
    assert_eq!(paths.len(), 1, "{errors:?}");
    paths[0].1.clone()
}
#[test]
#[ignore = "requires uv"]
fn b2_commit_interruption_and_conflicts() {
    let tmp = python::TaskFiles::for_test();
    let root = tmp.path();
    let store = Store::new(root.join("用户"));
    let v1 = build(root, "1.0.0", &[]);
    let v2 = build(root, "2.0.0", &["network"]);
    drop(store.preview(&v1).unwrap());
    assert!(store.sources().0.is_empty());
    let stale = store.preview(&v1).unwrap();
    store.install(store.preview(&v1).unwrap()).unwrap();
    assert!(store.install(stale).is_err());
    assert!(store.preview(&v1).is_err());
    let guard = store.lock(ID).unwrap();
    assert!(store.preview(&v2).is_err());
    drop(guard);
    let first = active(&store);
    for step in ["stage", "before", "register"] {
        let preview = store.preview(&v2).unwrap();
        let failure = store.commit(preview, |point| {
            if point == step {
                Err(
                    io::Error::from_raw_os_error(if step == "stage" { 112 } else { 32 })
                        .to_string(),
                )
            } else {
                Ok(())
            }
        });
        assert!(failure.is_err());
        assert_eq!(active(&store), first);
    }
    for step in ["stage", "before", "after"] {
        let preview = store.preview(&v2).unwrap();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            store.commit(preview, |point| {
                assert_ne!(point, step, "simulate interruption");
                Ok(())
            })
        }));
        assert!(caught.is_err());
        let restarted = Store::new(store.data.clone());
        let path = active(&restarted);
        assert_eq!(path == first, step != "after");
        assert!(!store.stage(ID).exists());
    }
    assert!(store.preview(&v1).is_err());
    fs::write(active(&store).join("main.py"), "tampered").unwrap();
    assert_eq!(active(&store), first);
    assert!(!root.join("executed").exists());
    use std::os::windows::fs::OpenOptionsExt;
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(first.join("main.py"))
        .unwrap();
    assert!(store.uninstall(ID, false).unwrap().contains("重试"));
    drop(locked);
    assert!(store.sources().0.is_empty());
    assert!(!first.exists());
}

#[test]
#[ignore = "requires uv and Python"]
fn b2_update_rollback_preserves_data_and_runs_previous_code() {
    let tmp = python::TaskFiles::for_test();
    let root = tmp.path();
    let store = Store::new(root.join("用户"));
    let v1 = build(root, "1.0.0", &[]);
    let v2 = build(root, "2.0.0", &[]);
    let builtin = root.join("builtin");
    fs::create_dir(&builtin).unwrap();
    store.install(store.preview(&v1).unwrap()).unwrap();
    let load = || {
        let dir = active(&store);
        let (mut r, errors) = Registry::load_sources(
            &builtin,
            UiRegistry::built_in(),
            vec![(Source::Installed, dir.clone())],
        );
        assert!(errors.is_empty(), "{errors:?}");
        let plugin = &mut r.plugins[0];
        plugin.prefs =
            preferences::State::load(&plugin.manifest, Source::Installed, &dir, Some(&store.data));
        r
    };
    let run = || {
        let r = load();
        let task = r
            .start(
                r.command_id(ID, "run"),
                "text".into(),
                vec![],
                None,
                Default::default(),
            )
            .unwrap();
        match task.events.recv_timeout(Duration::from_secs(8)).unwrap() {
            TaskEvent::Result(s) => s,
            TaskEvent::Error(e) => panic!("{e}"),
            _ => panic!(),
        }
    };
    let mut r = load();
    let p = &r.plugins[0];
    let mut draft = p.prefs.draft(&p.manifest.settings);
    draft
        .values
        .insert("prefix".into(), serde_json::json!("saved-"));
    r.save_preferences(ID, r.revision(), draft).unwrap();
    assert_eq!(run(), "saved-1.0.0");
    store.install(store.preview(&v2).unwrap()).unwrap();
    assert_eq!(run(), "saved-2.0.0");
    store.rollback(ID).unwrap();
    assert_eq!(run(), "saved-1.0.0");
    store.uninstall(ID, false).unwrap();
    assert!(store.user(ID).exists());
    let preview = store.preview(&v1).unwrap();
    assert!(preview.retained);
    store.install(preview).unwrap();
    assert_eq!(run(), "saved-1.0.0");
    store.uninstall(ID, true).unwrap();
    assert!(!store.user(ID).exists());
    assert!(v1.is_file());
}
