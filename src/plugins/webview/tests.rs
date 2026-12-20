use super::*;
use std::time::Instant;
static MESSAGES: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub(super) fn record(raw: &str) {
    let message: String = serde_json::from_str(raw).unwrap();
    eprintln!("{message}");
    MESSAGES.lock().unwrap().push(message);
}
#[test]
fn c2_disable_only_webview() {
    if std::env::var_os("AURIX_C2_GATE_TEST").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "plugins::webview::tests::c2_disable_only_webview",
            ])
            .env("AURIX_C2_GATE_TEST", "1")
            .env("AURIX_DISABLE_WEBVIEW", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let (plugins, errors, _) = Registry::scan(&root, &UiRegistry::built_in(), &[]).unwrap();
    assert_eq!(
        errors
            .iter()
            .filter(|s| s.contains("WebView 已关闭"))
            .count(),
        2,
        "{errors:?}"
    );
    assert!(plugins.iter().any(|p| p.manifest.id == "uppercase"));
    assert!(
        !plugins
            .iter()
            .any(|p| matches!(p.manifest.frontend, Frontend::Webview { .. }))
    );
}
#[test]
fn c2_asset_policy() {
    for name in [
        "ui/index.html",
        "ui/app.js",
        "ui/css/page.css",
        "ui/logo.png",
    ] {
        assert!(manifest::web_path(name));
    }
    for name in [
        "ui/../main.js",
        "ui/.env",
        "ui/a.js?x",
        "ui/b.html",
        "ui/x.py",
        "ui/a.svg",
        "ui//a.js",
        "UI/x.js",
    ] {
        assert!(!manifest::web_path(name));
    }
    assert!(
        serde_json::from_str::<Request>(r#"{"session":"x","id":1,"method":"x","secret":true}"#)
            .is_err()
    );
}
fn until(r: &Registry, ctx: &Context, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        r.poll_webviews(ctx);
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timeout {:?}",
            MESSAGES.lock().unwrap()
        );
        thread::sleep(Duration::from_millis(10));
    }
}
fn has(s: &str) -> bool {
    MESSAGES.lock().unwrap().iter().any(|m| m == s)
}
#[test]
#[ignore = "requires real WebView2, C2 fixtures and fresh AURIX_DATA_DIR"]
fn c2_installed_windows() {
    let data = PathBuf::from(std::env::var_os("AURIX_DATA_DIR").unwrap());
    assert!(data.is_absolute() && !data.exists());
    let fixtures = PathBuf::from(std::env::var_os("AURIX_C2_FIXTURES").unwrap());
    let store = install::Store::new(data.clone());
    let install = |name: &str| {
        store
            .install(
                store
                    .preview(&fixtures.join(format!("{name}.aurix")))
                    .unwrap(),
            )
            .unwrap()
    };
    install("web-clock-1.0.0");
    install("web-json-1.0.0");
    let root = data.join("empty");
    fs::create_dir(&root).unwrap();
    let mut settings = crate::storage::Settings::open(data.join("test.db")).unwrap();
    let (mut r, errors) = Registry::restore(&root, Some(&settings));
    assert!(errors.is_empty(), "{errors:?}");
    let ctx = Context::default();
    let clock = r.command_id("web-clock", "open");
    let json = r.command_id("web-json", "open");
    assert!(!data.join("webview").exists());
    let launch =
        |r: &Registry, id: &CommandId| assert!(r.open_webview(id, "中文", false, &ctx).unwrap());
    let empty = |r: &Registry| r.webviews.0.lock().unwrap().is_empty();
    let stale = data.join("webview").join("0".repeat(32));
    fs::create_dir_all(&stale).unwrap();
    fs::write(stale.join(".aurix-session"), b"C2").unwrap();
    assert!(
        r.open_webview(&clock, "c2-missing-runtime", false, &ctx)
            .unwrap()
    );
    until(&r, &ctx, || empty(&r));
    assert!(!has("c2-test:clock"));
    launch(&r, &clock);
    launch(&r, &json);
    until(&r, &ctx, || has("c2-test:clock") && has("c2-test:json"));
    assert_eq!(fs::read_dir(data.join("webview")).unwrap().count(), 2);
    assert!(!stale.exists());
    let visuals = if ctx.style().visuals.dark_mode {
        eframe::egui::Visuals::light()
    } else {
        eframe::egui::Visuals::dark()
    };
    ctx.set_visuals(visuals);
    until(&r, &ctx, || has("c2-test:theme"));
    r.toggle(Some(&mut settings), "web-clock", false).unwrap();
    assert!(r.open_webview(&clock, "", false, &ctx).is_err());
    r.withdraw_installed("web-json");
    let preview = store
        .preview(&fixtures.join("web-json-2.0.0.aurix"))
        .unwrap();
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        store.commit(preview, |point| {
            assert_ne!(point, "before", "simulated update interruption");
            Ok(())
        })
    }));
    assert!(interrupted.is_err());
    until(&r, &ctx, || empty(&r));
    assert!(r.reload().diagnostics.is_empty());
    MESSAGES.lock().unwrap().clear();
    launch(&r, &json);
    until(&r, &ctx, || has("c2-test:json"));
    r.withdraw_installed("web-json");
    install("web-json-2.0.0");
    until(&r, &ctx, || empty(&r));
    assert!(r.reload().diagnostics.is_empty());
    launch(&r, &json);
    until(&r, &ctx, || has("c2-test:update"));
    r.withdraw_installed("web-json");
    store
        .rollback("web-json", &store.previous("web-json").unwrap().3)
        .unwrap();
    until(&r, &ctx, || empty(&r));
    assert!(r.reload().diagnostics.is_empty());
    let cycles = std::env::var("AURIX_C2_CYCLES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3);
    let mut baseline = None;
    for i in 0..cycles {
        MESSAGES.lock().unwrap().clear();
        launch(&r, &json);
        until(&r, &ctx, || has("c2-test:json"));
        r.refresh_workers(Some(&["web-json"]));
        until(&r, &ctx, || empty(&r));
        assert_eq!(fs::read_dir(data.join("webview")).unwrap().count(), 0);
        let mut handles = 0;
        unsafe {
            use windows_sys::Win32::System::Threading::*;
            GetProcessHandleCount(GetCurrentProcess(), &mut handles);
        }
        eprintln!("cycle {i} handles={handles}");
        assert!(handles > 0 && handles <= *baseline.get_or_insert(handles) + 6);
    }
    r.withdraw_installed("web-json");
    store.uninstall("web-json", true).unwrap();
    r.toggle(Some(&mut settings), "web-clock", true).unwrap();
    MESSAGES.lock().unwrap().clear();
    launch(&r, &clock);
    until(&r, &ctx, || has("c2-test:clock"));
    let deadline = Instant::now() + Duration::from_secs(22);
    while !r.shutdown_ready() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fs::read_dir(data.join("webview")).unwrap().count(), 0);
}

#[test]
fn web_theme_keeps_legacy_colors_and_css_units() {
    let theme = web_theme();
    for key in ["bg", "surface", "text", "muted", "border", "accent"] {
        assert!(theme["dark"][key].is_string(), "missing {key}");
    }
    assert_eq!(theme["dark"]["accent"], "#6ee7b7");
    assert_eq!(theme["metrics"]["control-height"], "34px");
    assert_eq!(theme["metrics"]["duration"], "120ms");
}
