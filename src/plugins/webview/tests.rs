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
        3,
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

const TOOLS: &str = include_str!("../../../examples/web-tools/plugin.json");

#[test]
fn window_manifest_checks_references_and_paths() {
    let sample: Value = serde_json::from_str(TOOLS).unwrap();
    let parse = |v: &Value| manifest::parse(&serde_json::to_vec(v).unwrap(), &mut None);
    assert!(parse(&sample).is_ok());
    for (path, invalid) in [
        ("/frontend/style", json!("legacy")),
        ("/frontend/style", json!("dark")),
        ("/frontend/style", json!(false)),
        ("/frontend/style", Value::Null),
        ("/windows", json!([])),
        ("/windows/1/id", json!("json")),
        ("/windows/0/width", json!(42)),
        ("/windows/1/instance", json!("reuse")),
        ("/commands/0/window", json!("unknown")),
        ("/frontend", json!({"kind":"declarative"})),
        ("/commands/0/route", json!("//host")),
        ("/commands/0/route", json!("/a/../b")),
        ("/commands/0/route", json!("/a?input")),
        ("/commands/0/route", json!("/a#input")),
        ("/commands/0/route", json!("/a/")),
    ] {
        let mut doc = sample.clone();
        *doc.pointer_mut(path).unwrap() = invalid;
        assert!(parse(&doc).is_err(), "{path}");
    }
    let mut doc = sample.clone();
    doc["commands"][0].as_object_mut().unwrap().remove("route");
    assert!(parse(&doc).is_err());
    doc.as_object_mut().unwrap().remove("windows");
    assert!(parse(&doc).is_err());
}

#[test]
fn delivery_waits_for_subscription_and_commits_only_matching_acceptance() {
    let manifest = manifest::parse(TOOLS.as_bytes(), &mut None).unwrap();
    let registry = Registry::default();
    let mut current = registry.command_id("web-tools", "json-format");
    let compress = registry.command_id("web-tools", "json-compress");
    let mut init = json!({});
    let mut d = Delivery::new(
        &manifest.windows.unwrap()[0],
        &current,
        &mut init,
        "/json/format",
    )
    .unwrap();
    assert_eq!(init["deliveryId"], 1);
    for query in ["first", "second"] {
        d.enqueue(&compress, "/json/compress", query).unwrap();
    }
    assert!(d.next().is_none());
    d.acknowledge(1, "$ready", &mut current);
    assert_eq!(d.next().unwrap()["query"], "first");
    d.acknowledge(3, "$accept", &mut current);
    assert!(d.next().is_none());
    d.acknowledge(2, "$reject", &mut current);
    assert_eq!(current.command, "json-format");
    assert_eq!(d.next().unwrap()["query"], "second");
    d.acknowledge(2, "$accept", &mut current);
    assert_eq!(current.command, "json-format");
    d.acknowledge(3, "$accept", &mut current);
    assert_eq!(current, compress);
    assert!(d.next().is_none());
}

fn tools_fixture() -> (PathBuf, PathBuf) {
    let data = PathBuf::from(std::env::var_os("AURIX_DATA_DIR").unwrap());
    assert!(data.is_absolute() && !data.exists());
    let root = data.join("plugins");
    let folder = root.join("web-tools");
    fs::create_dir_all(folder.join("ui")).unwrap();
    for name in ["plugin.json", "ui/index.html", "ui/app.js", "ui/style.css"] {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("examples/web-tools")
                .join(name),
            folder.join(name),
        )
        .unwrap();
    }
    (data, folder)
}

#[test]
#[ignore = "requires uv and a fresh AURIX_DATA_DIR"]
fn multi_window_import() {
    let (data, folder) = tools_fixture();
    let packed = std::process::Command::new("uv")
        .arg("run")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/aurix_plugin.py"))
        .arg("pack")
        .arg(&folder)
        .output()
        .unwrap();
    assert!(
        packed.status.success(),
        "{}",
        String::from_utf8_lossy(&packed.stderr)
    );
    let store = install::Store::new(data.clone());
    let preview = store
        .preview(&folder.join("dist/web-tools-1.0.0.aurix"))
        .unwrap();
    store.install(preview).unwrap();
    let empty = data.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let settings = crate::storage::Settings::open(data.join("test.db")).unwrap();
    let (registry, errors) = Registry::restore(&empty, Some(&settings));
    assert!(errors.is_empty(), "{errors:?}");
    let installed = &registry.plugins[0];
    assert_eq!(installed.web_assets.len(), 3);
    assert!(installed.manifest == manifest::parse(TOOLS.as_bytes(), &mut None).unwrap());
}

#[test]
#[ignore = "requires real WebView2, Python and a fresh AURIX_DATA_DIR"]
fn multi_window_python() {
    let (_, folder) = tools_fixture();
    let mut doc: Value = serde_json::from_str(TOOLS).unwrap();
    doc["backend"] = json!({"runtime":"python", "entry":"worker.py"});
    doc["frontend"]["methods"] = json!(["echo"]);
    fs::write(folder.join("plugin.json"), doc.to_string()).unwrap();
    fs::write(
        folder.join("worker.py"),
        r#"
import time
def echo(params, reporter):
    reporter.progress('started')
    time.sleep(0.4)
    return params
METHODS = {'echo': echo}
"#,
    )
    .unwrap();
    fs::write(
        folder.join("ui/app.js"),
        r#"
        const report = s => chrome.webview.postMessage('c2-test:' + s);
        const run = async () => {
            const value = await aurix.call('echo', aurix.query, {
                onProgress: () => report('started:' + aurix.query)
            });
            report('result:' + aurix.command + ':' + value);
        };
        aurix.onCommand(async next => {
            if (next.query === 'fail') throw Error('rejected by test');
            return true;
        });
        window.addEventListener('aurix-command', run);
        run();
    "#,
    )
    .unwrap();
    let (r, errors) = Registry::load(folder.parent().unwrap());
    assert!(errors.is_empty(), "{errors:?}");
    let ctx = Context::default();
    let open = |name, query| {
        r.open_webview(&r.command_id("web-tools", name), query, false, &ctx)
            .unwrap()
    };
    open("json-format", "A");
    open("base64", "B");
    until(&r, &ctx, || has("c2-test:started:A"));
    open("json-compress", "fail");
    open("json-compress", "C");
    open("json-compress", "D");
    until(&r, &ctx, || has("c2-test:result:json-compress:D"));
    assert!(has("c2-test:result:json-format:A"));
    assert!(has("c2-test:result:json-compress:C"));
    assert!(!has("c2-test:started:fail"));
    until(&r, &ctx, || has("c2-test:result:base64:B"));
    open("base64", "cancel");
    until(&r, &ctx, || has("c2-test:started:cancel"));
    r.webviews.0.lock().unwrap()[1].close();
    open("json-format", "E");
    until(&r, &ctx, || has("c2-test:result:json-format:E"));
    assert!(!has("c2-test:result:base64:cancel"));
    r.webviews.retire(None);
    until(&r, &ctx, || r.webviews.0.lock().unwrap().is_empty());
}

#[test]
#[ignore = "requires real WebView2 and a fresh AURIX_DATA_DIR"]
fn multi_window_router() {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, SW_MINIMIZE, ShowWindow};
    use windows::core::HSTRING;
    let (data, folder) = tools_fixture();
    let root = folder.parent().unwrap();
    let title = guid().unwrap();
    let manifest = TOOLS.replace("JSON 工具", &title);
    fs::write(folder.join("plugin.json"), &manifest).unwrap();
    // Observe the real example and answer its first replacement prompt.
    let script = folder.join("ui/app.js");
    let mut js = fs::read_to_string(&script).unwrap();
    js.push_str(
        r#"
        const report = s => chrome.webview.postMessage('c2-test:' + s);
        const href = location.href;
        report('init:' + aurix.command + ':' + input.value);
        new MutationObserver(() => {
            if (!choice.hidden) {
                document.querySelector('#keep').click();
                report('kept:' + aurix.command + ':' + input.value);
            }
        }).observe(choice, {attributes:true, attributeFilter:['hidden']});
        window.addEventListener('aurix-command', () => {
            if (location.href === href) report('accepted:' + aurix.route + ':' + input.value);
        });
        "#,
    );
    fs::write(script, js).unwrap();
    let (mut r, errors) = Registry::load(root);
    assert!(errors.is_empty(), "{errors:?}");
    let ctx = Context::default();
    let open = |name, query| r.open_webview(&r.command_id("web-tools", name), query, false, &ctx);
    open("json-format", "/format draft").unwrap();
    open("json-compress", "replacement").unwrap();
    open("json-compress", "").unwrap();
    assert_eq!(r.webviews.0.lock().unwrap().len(), 1);
    until(&r, &ctx, || has("c2-test:accepted:/json/compress:draft"));
    assert!(has("c2-test:kept:json-format:draft"));
    open("base64", "value").unwrap();
    open("new-text", "one").unwrap();
    open("new-text", "two").unwrap();
    until(&r, &ctx, || {
        has("c2-test:init:new-text:one")
            && has("c2-test:init:new-text:two")
            && has("c2-test:init:base64:value")
    });
    assert!(open("new-text", "three").is_err());
    let caption = HSTRING::from(format!("AURIX · {title} (web-tools)"));
    let hwnd = unsafe { FindWindowW(None, &caption) }.unwrap();
    unsafe {
        let _ = ShowWindow(hwnd, SW_MINIMIZE);
    }
    assert!(unsafe { IsIconic(hwnd) }.as_bool());
    open("json-format", "/format").unwrap();
    until(&r, &ctx, || has("c2-test:accepted:/json/format:draft"));
    assert!(!unsafe { IsIconic(hwnd) }.as_bool());
    assert_eq!(r.webviews.0.lock().unwrap().len(), 4);
    r.webviews.0.lock().unwrap()[2].close();
    until(&r, &ctx, || r.webviews.0.lock().unwrap().len() == 3);
    open("new-text", "three").unwrap();
    until(&r, &ctx, || has("c2-test:init:new-text:three"));
    fs::write(
        folder.join("plugin.json"),
        manifest.replace("/json/format", "/other"),
    )
    .unwrap();
    assert!(r.reload().diagnostics.is_empty());
    until(&r, &ctx, || r.webviews.0.lock().unwrap().is_empty());
    assert_eq!(fs::read_dir(data.join("webview")).unwrap().count(), 0);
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

#[test]
fn styles_and_legacy_manifests() {
    for mode in ["default", "minimal", "custom"] {
        let mut v: Value = serde_json::from_str(TOOLS).unwrap();
        v["frontend"]["style"] = json!(mode);
        let m = manifest::parse(&serde_json::to_vec(&v).unwrap(), &mut None).unwrap();
        let Frontend::Webview { style, .. } = m.frontend else {
            panic!()
        };
        assert_eq!(json!(style), mode);
    }
    for name in ["web-clock", "web-json", "web-tools"] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scripts/webview_lab/legacy")
            .join(name);
        let m = manifest::read_manifest(&root, &mut None).unwrap();
        assert!(matches!(
            m.frontend,
            Frontend::Webview {
                style: WebStyle::Legacy,
                ..
            }
        ));
        assert!(manifest::web_path("ui/index.html"));
    }
}
