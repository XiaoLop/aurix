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
    let (paths, errors) = store.sources(&mut vec![]);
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
    assert!(store.sources(&mut vec![]).0.is_empty());
    let stale = store.preview(&v1).unwrap();
    store.install(store.preview(&v1).unwrap()).unwrap();
    assert!(store.install(stale).is_err());
    assert!(store.preview(&v1).is_err());
    let guard = store.lock(ID).unwrap();
    assert!(store.install(store.preview(&v2).unwrap()).is_err());
    drop(guard);
    let first = active(&store);
    let raw = fs::read(&v2).unwrap();
    let invalid = root.join("invalid.aurix");
    let mut oversized = raw.clone();
    oversized[18..26].fill(255);
    let mut duplicate = raw.clone();
    let end = 30
        + usize::from(u16::from_le_bytes(raw[26..28].try_into().unwrap()))
        + u32::from_le_bytes(raw[18..22].try_into().unwrap()) as usize;
    duplicate.splice(end..end, raw[..end].iter().copied());
    for bytes in [oversized, duplicate, raw[..raw.len() - 1].to_vec()] {
        fs::write(&invalid, bytes).unwrap();
        assert!(store.preview(&invalid).is_err());
        assert_eq!(active(&store), first);
    }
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
    fs::write(first.join("main.py"), "damaged").unwrap();
    let mut broken = Vec::new();
    assert!(store.sources(&mut broken).0.is_empty());
    assert_eq!(broken[0].id.as_deref(), Some(ID));
    use std::os::windows::fs::OpenOptionsExt;
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(first.join("main.py"))
        .unwrap();
    assert!(store.uninstall(ID, false).unwrap().contains("重试"));
    drop(locked);
    assert!(store.sources(&mut vec![]).0.is_empty());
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
                serde_json::json!({}),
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
    assert!(store.rollback(ID, "stale").is_err());
    store.rollback(ID, &store.previous(ID).unwrap().3).unwrap();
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

#[cfg(feature = "packaged")]
#[test]
#[ignore = "run from the staged Windows payload with isolated data and PATH"]
fn b2_packaged_import() {
    for key in ["AURIX_PYTHON", "XL_TOOLS_PYTHON", "PYTHONPATH"] {
        assert!(std::env::var_os(key).is_none());
    }
    let file = PathBuf::from(std::env::var_os("AURIX_B2_PACKAGE").unwrap());
    let data = PathBuf::from(std::env::var_os("AURIX_DATA_DIR").unwrap());
    assert!(!data.exists());
    assert_eq!(crate::platform::data_dir().unwrap(), data);
    let store = Store::new(data.clone());
    let id = "hello-world";
    let root = resource_root().unwrap().join("plugins");
    store.install(store.preview(&file).unwrap()).unwrap();
    let mut settings = crate::storage::Settings::open(data.join("test.db")).unwrap();
    let (mut r, errors) = Registry::restore(&root, Some(&settings));
    assert!(r.available(id), "{errors:?}");
    r.toggle(Some(&mut settings), id, false).unwrap();
    let update = file.with_file_name("hello-world-0.2.0.aurix");
    let preview = store.preview(&update).unwrap();
    assert!(preview.old_permissions.is_empty());
    assert_eq!(preview.permissions(), ["network"]);
    store.install(preview).unwrap();
    let (mut r, _) = Registry::restore(&root, Some(&settings));
    assert!(!r.available(id));
    r.toggle(Some(&mut settings), id, true).unwrap();
    let task = r
        .start(
            r.command_id(id, "run"),
            "hello".into(),
            serde_json::json!({}),
            vec![],
            None,
            Default::default(),
        )
        .unwrap();
    match task.events.recv_timeout(Duration::from_secs(10)).unwrap() {
        TaskEvent::Result(s) => assert_eq!(s, "HELLO"),
        TaskEvent::Error(e) => panic!("{e}"),
        _ => panic!(),
    }
    store.uninstall(id, true).unwrap();
}

#[test]
#[ignore = "requires B3 fixtures and a fresh AURIX_DATA_DIR"]
fn b3_offline_workers() {
    let fixtures = PathBuf::from(std::env::var_os("AURIX_B3_FIXTURES").unwrap());
    let data = PathBuf::from(std::env::var_os("AURIX_DATA_DIR").unwrap());
    assert!(!data.exists());
    if cfg!(feature = "packaged") {
        for key in ["AURIX_PYTHON", "XL_TOOLS_PYTHON", "PYTHONPATH"] {
            assert!(std::env::var_os(key).is_none());
        }
    }
    let store = Store::new(data.clone());
    let install =
        |name: &str| store.install(store.preview(&fixtures.join(format!("{name}.aurix")))?);
    install("one-1.0.0").unwrap();
    install("two-1.0.0").unwrap();
    let root = data.join("empty");
    fs::create_dir(&root).unwrap();
    let run = |expected: &[(&str, &str)]| {
        let (dirs, errors) = store.sources(&mut vec![]);
        assert!(errors.is_empty(), "{errors:?}");
        let (registry, errors) = Registry::load_sources(&root, UiRegistry::built_in(), dirs);
        assert!(errors.is_empty(), "{errors:?}");
        let tasks: Vec<_> = expected
            .iter()
            .map(|(id, result)| {
                let task = registry
                    .start(
                        registry.command_id(id, "run"),
                        "text".into(),
                        serde_json::json!({}),
                        vec![],
                        None,
                        Default::default(),
                    )
                    .unwrap();
                (task, result)
            })
            .collect();
        for (task, expected) in tasks {
            match task.events.recv_timeout(Duration::from_secs(10)).unwrap() {
                TaskEvent::Result(s) => assert_eq!(&s, expected),
                TaskEvent::Error(e) => panic!("{e}"),
                _ => panic!(),
            }
        }
    };
    let both = [("b3-one", "1.0"), ("b3-two", "2.0")];
    run(&both);
    for (version, reason) in [(3, "缺少"), (4, "间接依赖"), (5, "SHA-256")] {
        let error = install(&format!("one-{version}.0.0")).unwrap_err();
        assert!(error.contains(reason), "{error}");
        assert!(!store.runtime("b3-one", &format!("{version}.0.0")).exists());
    }
    let cache = store.runtime("b3-one", "1.0.0");
    let abi = fs::read_dir(&cache)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(abi.join("shared_demo.py"), "raise RuntimeError('corrupt')").unwrap();
    run(&both);
    install("one-2.0.0").unwrap();
    run(&[("b3-one", "3.0"), ("b3-two", "2.0")]);
    store
        .rollback("b3-one", &store.previous("b3-one").unwrap().3)
        .unwrap();
    run(&both);
    store.uninstall("b3-one", true).unwrap();
    assert!(!cache.exists() && !store.runtime("b3-one", "2.0.0").exists());
    run(&[("b3-two", "2.0")]);
    store.uninstall("b3-two", true).unwrap();
}
