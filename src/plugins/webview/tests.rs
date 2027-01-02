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
    let store = install::Store::new(data.clone());
    let old = data.join("old/web-tools");
    fs::create_dir_all(old.join("ui")).unwrap();
    for name in ["plugin.json", "ui/index.html", "ui/app.js", "ui/style.css"] {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("scripts/webview_lab/legacy/web-tools")
                .join(name),
            old.join(name),
        )
        .unwrap();
    }
    let empty = data.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let settings = crate::storage::Settings::open(data.join("test.db")).unwrap();
    let install = |dir: &Path| {
        let packed = std::process::Command::new("uv")
            .arg("run")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/aurix_plugin.py"))
            .arg("pack")
            .arg(dir)
            .output()
            .unwrap();
        assert!(
            packed.status.success(),
            "{}",
            String::from_utf8_lossy(&packed.stderr)
        );
        let manifest = manifest::read_manifest(dir, &mut None).unwrap();
        let package = dir.join(format!("dist/web-tools-{}.aurix", manifest.version));
        store.install(store.preview(&package).unwrap()).unwrap();
    };
    let verify = |dir: &Path| {
        let (registry, errors) = Registry::restore(&empty, Some(&settings));
        assert!(errors.is_empty(), "{errors:?}");
        let installed = &registry.plugins[0];
        let expected = manifest::read_manifest(dir, &mut None).unwrap();
        assert_eq!(installed.web_assets.len(), expected.resources.len() + 1);
        assert!(installed.manifest == expected);
    };
    install(&old);
    verify(&old);
    install(&folder);
    verify(&folder);
    store
        .rollback("web-tools", &store.previous("web-tools").unwrap().3)
        .unwrap();
    verify(&old);
}

#[test]
#[ignore = "requires real WebView2, Python and a fresh AURIX_DATA_DIR"]
fn multi_window_python() {
    let (_, folder) = tools_fixture();
    let mut doc: Value = serde_json::from_str(TOOLS).unwrap();
    doc["permissions"] = json!(["notification"]);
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
                onProgress: () => {
                    if (aurix.query === 'A') aurix.toast.info('Working', 'A');
                    report('started:' + aurix.query);
                }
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
    until(&r, &ctx, || {
        r.take_toast().is_some_and(|t| {
            t.kind == aurix_plugin_sdk::ToastKind::Info
                && t.title == "Working"
                && t.detail.as_deref() == Some("A")
        })
    });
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
        const answer = setInterval(() => {
            const root = document.querySelector('[data-aurix-overlay]')?.shadowRoot;
            const keep = root?.querySelector('dialog[open] button');
            if (keep?.textContent === '保留当前内容') {
                clearInterval(answer);
                keep.click();
                report('kept:' + aurix.command + ':' + input.value);
                if (tabs.querySelector('[aria-selected=true]')?.id === 'format') report('tab-kept');
            }
        }, 20);
        window.addEventListener('aurix-command', () => {
            if (location.href === href) report('accepted:' + aurix.route + ':' + input.value);
            const tab = tabs.querySelector('[aria-selected=true]');
            if (tab?.dataset.route === aurix.route && !editor.hidden) report('tab:' + tab.id);
            if (tab?.id === 'format') {
                tabs.lastElementChild.click();
                queueMicrotask(() => {
                    if (aurix.route !== '/json/format' || input.value !== 'draft') return;
                    input.value = '{ "n": 1 }';
                    apply.click();
                    if (input.value === '{"n":1}') report('tab-local');
                });
            }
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
    until(&r, &ctx, || has("c2-test:tab:compact"));
    assert!(has("c2-test:accepted:/json/compress:draft"));
    assert!(has("c2-test:tab-kept"));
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
    until(&r, &ctx, || has("c2-test:tab-local"));
    assert!(has("c2-test:accepted:/json/format:draft"));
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

#[test]
#[ignore = "requires real WebView2, Python and a fresh AURIX_DATA_DIR"]
fn ui_close_and_save() {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
    use windows::core::HSTRING;
    let (_, folder) = tools_fixture();
    let title = guid().unwrap();
    let mut doc: Value = serde_json::from_str(TOOLS).unwrap();
    doc["windows"][0]["title"] = json!(title);
    doc["backend"] = json!({"runtime":"python","entry":"worker.py"});
    doc["frontend"]["methods"] = json!(["save"]);
    fs::write(folder.join("plugin.json"), doc.to_string()).unwrap();
    fs::write(
        folder.join("worker.py"),
        r#"
import time
def save(params,reporter):
    time.sleep(0.2)
    if params == 2:
        raise ValueError("save failed")
    return params
METHODS = {'save':save}
"#,
    )
    .unwrap();
    fs::write(
        folder.join("ui/app.js"),
        r#"
        const report = text => chrome.webview.postMessage('c2-test:' + text);
        aurix.onCommand(() => true);
        let n=0;
        aurix.onBeforeClose(async ({reason,signal})=>{
            report(reason + ':' + ++n);
            if (n===1) {
                await new Promise(r=>setTimeout(r,350));
                return false;
            }
            const result=await aurix.call('save',n,{signal});
            report('saved:'+result);
            return true;
        });
        report('running:'+aurix.command);
    "#,
    )
    .unwrap();
    let (r, errors) = Registry::load(folder.parent().unwrap());
    assert!(errors.is_empty(), "{errors:?}");
    let ctx = Context::default();
    let open = |name| r.open_webview(&r.command_id("web-tools", name), "", false, &ctx);
    open("json-format").unwrap();
    open("new-text").unwrap();
    until(&r, &ctx, || {
        has("c2-test:running:json-format") && has("c2-test:running:new-text")
    });
    let hwnd =
        unsafe { FindWindowW(None, &HSTRING::from(format!("AURIX · {title} (web-tools)"))) }
            .unwrap();
    // Exercise the native caption buttons and edge hit testing on this test HWND.
    unsafe {
        use windows_sys::Win32::{
            Foundation::RECT,
            UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
        };
        let h = hwnd.0;
        let mut rect = RECT::default();
        assert_ne!(GetWindowRect(h, &mut rect), 0);
        eprintln!(
            "frame dpi={} width={} height={}",
            GetDpiForWindow(h),
            rect.right - rect.left,
            rect.bottom - rect.top
        );
        let point = |x: i32, y: i32| (((y as u16 as u32) << 16) | (x as u16 as u32)) as isize;
        assert_eq!(
            SendMessageW(h, WM_NCHITTEST, 0, point(rect.left + 1, rect.top + 1)),
            HTTOPLEFT as isize
        );
        assert_eq!(
            SendMessageW(h, WM_NCHITTEST, 0, point(rect.left + 90, rect.top + 24)),
            HTCAPTION as isize
        );
        let max = GetDlgItem(h, 102);
        assert!(!max.is_null());
        let matches_rect = |expected: RECT| {
            let mut actual = RECT::default();
            GetWindowRect(h, &mut actual) != 0
                && actual.left == expected.left && actual.top == expected.top
                && actual.right == expected.right && actual.bottom == expected.bottom
        };
        SendMessageW(max, BM_CLICK, 0, 0);
        until(&r, &ctx, || IsZoomed(h) != 0);
        crate::platform::panel::assert_maximized(h);
        SendMessageW(max, BM_CLICK, 0, 0);
        until(&r, &ctx, || matches_rect(rect));
        assert_ne!(
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                0,
                0,
                400,
                300,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
            ),
            0
        );
        SendMessageW(GetDlgItem(h, 103), BM_CLICK, 0, 0);
    }
    let close = || unsafe {
        PostMessageW(Some(hwnd), WM_CLOSE, Default::default(), Default::default()).unwrap()
    };
    until(&r, &ctx, || has("c2-test:close:1"));
    close();
    close();
    assert!(open("json-compress").is_err());
    let idle = || !r.webviews.0.lock().unwrap()[0].closing.busy();
    until(&r, &ctx, idle);
    assert!(!has("c2-test:close:2"));
    close();
    until(&r, &ctx, || has("c2-test:close:2") && idle());
    assert_eq!(r.webviews.0.lock().unwrap().len(), 2);
    close();
    until(&r, &ctx, || r.webviews.0.lock().unwrap().len() == 1);
    assert!(has("c2-test:saved:3"));
    assert_eq!(r.webviews.0.lock().unwrap()[0].command.command, "new-text");
    r.webviews.retire(None);
    until(&r, &ctx, || r.webviews.0.lock().unwrap().is_empty());
}

#[test]
#[ignore = "requires real WebView2 and a fresh AURIX_DATA_DIR"]
fn ui_replace_at_capacity() {
    let (_, folder) = tools_fixture();
    let root = folder.parent().unwrap();
    let legacy = root.join("original");
    fs::create_dir_all(legacy.join("ui")).unwrap();
    let mut doc: Value = serde_json::from_str(TOOLS).unwrap();
    doc["id"] = json!("original");
    doc.as_object_mut().unwrap().remove("windows");
    doc["frontend"].as_object_mut().unwrap().remove("style");
    doc["commands"] = json!([{"id":"open","title":"旧窗口","keywords":["/old"],"match":{"attachments":{"max":0}}}]);
    fs::write(legacy.join("plugin.json"), doc.to_string()).unwrap();
    fs::copy(folder.join("ui/index.html"), legacy.join("ui/index.html")).unwrap();
    fs::write(legacy.join("ui/style.css"), "body{margin:7px}").unwrap();
    fs::write(
        legacy.join("ui/app.js"),
        r#"
        const report = s => chrome.webview.postMessage('c2-test:'+s);
        let n=0;
        aurix.onBeforeClose(async ({reason})=>{
            report(reason+':'+ ++n);
            if (aurix.query === 'C') {
                report('replace:pending');
                await new Promise(resolve=>setTimeout(resolve,500));
                return true;
            }
            return n===2;
        });
        report('old:'+aurix.query+':'+getComputedStyle(document.body).marginTop);
    "#,
    )
    .unwrap();
    let (mut r, errors) = Registry::load(root);
    assert!(errors.is_empty(), "{errors:?}");
    let ctx = Context::default();
    let open = |query| r.launch_webview(&r.command_id("original", "open"), query, false, &ctx);
    assert!(matches!(open("A").unwrap(), Open::Started));
    for _ in 0..3 {
        r.open_webview(&r.command_id("web-tools", "new-text"), "", false, &ctx)
            .unwrap();
    }
    until(&r, &ctx, || has("c2-test:old:A:7px"));
    let Open::Pending(cancelled) = open("B").unwrap() else {
        panic!()
    };
    assert!(open("duplicate").is_err());
    until(&r, &ctx, || {
        matches!(cancelled.try_recv(), Err(mpsc::TryRecvError::Disconnected))
    });
    assert!(has("c2-test:replace:1"));
    assert!(!has("c2-test:old:B:7px"));
    let Open::Pending(ready) = open("C").unwrap() else {
        panic!()
    };
    until(&r, &ctx, || ready.try_recv().is_ok());
    assert!(has("c2-test:old:C:7px"));
    assert_eq!(r.webviews.0.lock().unwrap().len(), 4);
    let Open::Pending(revoked) = open("D").unwrap() else {
        panic!()
    };
    until(&r, &ctx, || has("c2-test:replace:pending"));
    r.refresh_workers(Some(&["original"]));
    until(&r, &ctx, || r.webviews.0.lock().unwrap().len() == 3);
    assert!(matches!(
        revoked.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    assert!(!has("c2-test:old:D:7px"));
    r.webviews.retire(None);
    until(&r, &ctx, || r.webviews.0.lock().unwrap().is_empty());
}

#[test]
#[ignore = "requires WebView2 and a fresh AURIX_DATA_DIR; optional AURIX_TEST_NODE_MODULES"]
fn ui_modes_and_components() {
    let data = PathBuf::from(std::env::var_os("AURIX_DATA_DIR").unwrap());
    assert!(data.is_absolute() && !data.exists());
    let root = data.join("plugins");
    let modules = std::env::var_os("AURIX_TEST_NODE_MODULES").map(PathBuf::from);
    let modes = ["default", "minimal", "custom", "legacy"];
    for mode in modes {
        let id = format!("probe-{mode}");
        let dir = root.join(&id);
        fs::create_dir_all(dir.join("ui")).unwrap();
        let mut doc = json!({
            "id":id,"version":"1.0.0","name":id,
            "frontend":{"kind":"webview","mode":"detached","entry":"ui/index.html","width":450,"height":340},
            "commands":[{"id":"open","title":"probe","keywords":[format!("/{id}")],"match":{"attachments":{"max":0}}}],
            "resources":["ui/probe.js"]
        });
        if mode != "legacy" {
            doc["frontend"]["style"] = json!(mode);
        }
        let mut html = String::from("<!doctype html><html><head><meta charset=utf-8>");
        if let Some(ref deps) = modules {
            for (file, path) in [
                ("vue.js", "vue/dist/vue.runtime.global.prod.js"),
                ("react.js", "react/umd/react.production.min.js"),
                ("react-dom.js", "react-dom/umd/react-dom.production.min.js"),
            ] {
                fs::copy(deps.join(path), dir.join("ui").join(file)).unwrap();
                doc["resources"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(format!("ui/{file}")));
                html.push_str(&format!("<script defer src='{file}'></script>"));
            }
        }
        html.push_str(
            r#"<script defer src="probe.js"></script></head><body>
            <input value="xyz"><button id="action">Clear</button><output></output>
            <nav><button role="tab">One</button><button role="tab">Two</button></nav>
            <main></main></body></html>"#,
        );
        fs::write(dir.join("plugin.json"), doc.to_string()).unwrap();
        fs::write(dir.join("ui/index.html"), html).unwrap();
        fs::write(
            dir.join("ui/probe.js"),
            include_str!("../../../scripts/webview_lab/ui_probe.js"),
        )
        .unwrap();
    }
    let (r, errors) = Registry::load(&root);
    assert!(errors.is_empty(), "{errors:?}");
    let ctx = Context::default();
    for mode in modes {
        r.open_webview(
            &r.command_id(&format!("probe-{mode}"), "open"),
            mode,
            false,
            &ctx,
        )
        .unwrap();
    }
    until(&r, &ctx, || {
        modes.iter().all(|m| has(&format!("c2-test:ui:{m}")))
    });
    if modules.is_some() {
        for mode in modes {
            assert!(has(&format!("c2-test:frameworks:{mode}")));
        }
    }
    r.webviews.retire(None);
    until(&r, &ctx, || r.webviews.0.lock().unwrap().is_empty());
}

#[test]
#[ignore = "requires real WebView2 and a fresh AURIX_DATA_DIR"]
fn maximize_and_restore_preserve_web_content() {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    use windows::core::HSTRING;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    let (_, folder) = tools_fixture();
    let title = guid().unwrap();
    fs::write(folder.join("plugin.json"), TOOLS.replace("JSON 工具", &title)).unwrap();
    fs::write(folder.join("ui/index.html"),
        r#"<!doctype html><input><script defer src="app.js"></script>"#).unwrap();
    fs::write(folder.join("ui/app.js"), r#"
        const input = document.querySelector("input");
        input.value = "draft";
        const original = [innerWidth, innerHeight].join(",");
        let resized = false;
        addEventListener("resize", () => requestAnimationFrame(() => {
            if (input.value !== "draft") return;
            if ([innerWidth, innerHeight].join(",") !== original) {
                resized = true;
                chrome.webview.postMessage("c2-test:resized");
            } else if (resized) {
                chrome.webview.postMessage("c2-test:restored");
            }
        }));
        chrome.webview.postMessage("c2-test:loaded");
    "#).unwrap();
    let (r, errors) = Registry::load(folder.parent().unwrap());
    assert!(errors.is_empty(), "{errors:?}");
    let ctx = Context::default();
    r.open_webview(&r.command_id("web-tools", "json-format"), "", false, &ctx).unwrap();
    until(&r, &ctx, || has("c2-test:loaded"));
    unsafe {
        let caption = HSTRING::from(format!("AURIX · {title} (web-tools)"));
        let h = FindWindowW(None, &caption).unwrap().0;
        let bounds = || {
            let mut rect = windows_sys::Win32::Foundation::RECT::default();
            assert_ne!(GetWindowRect(h, &mut rect), 0);
            [rect.left, rect.top, rect.right, rect.bottom]
        };
        let original = bounds();
        // Keep the test window above other windows while checking its bottom edge.
        let pin = GetDlgItem(h, 100);
        assert!(!pin.is_null());
        SendMessageW(pin, BM_CLICK, 0, 0);
        let button = GetDlgItem(h, 102);
        assert!(!button.is_null());
        SendMessageW(button, BM_CLICK, 0, 0);
        until(&r, &ctx, || has("c2-test:resized"));
        crate::platform::panel::assert_maximized(h);
        let full = bounds();
        SendMessageW(h, WM_SYSCOMMAND, SC_MINIMIZE as _, 0);
        assert_ne!(IsIconic(h), 0);
        SendMessageW(h, WM_SYSCOMMAND, SC_RESTORE as _, 0);
        assert_eq!(bounds(), full);
        crate::platform::panel::assert_maximized(h);
        SendMessageW(h, WM_NCLBUTTONDBLCLK, HTCAPTION as _, 0);
        until(&r, &ctx, || has("c2-test:restored"));
        assert_eq!(bounds(), original);
        assert_eq!(IsZoomed(h), 0);
        SendMessageW(h, WM_CLOSE, 0, 0);
    }
    until(&r, &ctx, || r.webviews.0.lock().unwrap().is_empty());
}

#[test]
#[ignore = "requires real WebView2 and a fresh AURIX_DATA_DIR"]
fn ui_style_fallback() {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    use windows::core::HSTRING;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let (_, folder) = tools_fixture();
    let title = guid().unwrap();
    let mut doc: Value = serde_json::from_str(TOOLS).unwrap();
    doc["windows"][0]["title"] = json!(title);
    doc["windows"][0]["resizable"] = json!(false);
    fs::write(folder.join("plugin.json"), doc.to_string()).unwrap();
    // Block the lazy overlay in the page, leaving the host policy intact.
    fs::write(
        folder.join("ui/index.html"),
        r#"<!doctype html><meta charset="utf-8">
        <meta http-equiv="Content-Security-Policy" content="style-src 'none'">
        <script defer src="app.js"></script><input value="draft">"#,
    )
    .unwrap();
    fs::write(
        folder.join("ui/app.js"),
        r#"
        window.addEventListener('load', async () => {
            const result = await aurix.ui.confirm({title:'放弃草稿？', danger:true});
            const warning = document.querySelector('[data-aurix-style-error]');
            warning?.querySelector('button').click();
            if (result === false && warning && !warning.isConnected &&
                document.querySelector('input').value === 'draft') {
                chrome.webview.postMessage('c2-test:style-fallback');
            }
        });
    "#,
    )
    .unwrap();
    let (r, errors) = Registry::load(folder.parent().unwrap());
    assert!(errors.is_empty(), "{errors:?}");
    let ctx = Context::default();
    r.open_webview(&r.command_id("web-tools", "json-format"), "", false, &ctx)
        .unwrap();
    until(&r, &ctx, || has("c2-test:style-fallback"));
    unsafe {
        let caption = HSTRING::from(format!("AURIX · {title} (web-tools)"));
        let h = FindWindowW(None, &caption).unwrap().0;
        assert!(GetDlgItem(h, 102).is_null());
        assert!(!GetDlgItem(h, 101).is_null());
        SendMessageW(h, WM_SYSCOMMAND, SC_MAXIMIZE as _, 0);
        assert_eq!(IsZoomed(h), 0);
        SendMessageW(h, WM_CLOSE, 0, 0);
    }
    until(&r, &ctx, || r.webviews.0.lock().unwrap().is_empty());
}

#[test]
#[ignore = "requires real WebView2 and a fresh AURIX_DATA_DIR"]
fn ui_timeout_prompt() {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    use windows::core::HSTRING;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let (_, folder) = tools_fixture();
    let title = guid().unwrap();
    fs::write(
        folder.join("plugin.json"),
        TOOLS.replace("JSON 工具", &title),
    )
    .unwrap();
    fs::write(folder.join("ui/app.js"), r#"
        let attempt = 0;
        const report = s => chrome.webview.postMessage('c2-test:' + s);
        aurix.onCommand(() => true);
        aurix.onBeforeClose(({signal}) => new Promise(resolve => {
            report('waiting:' + ++attempt);
            signal.addEventListener('abort', () => { report('aborted:' + attempt); resolve(true); });
        }));
        window.addEventListener('load', () => report('loaded'));
    "#).unwrap();
    let (r, errors) = Registry::load(folder.parent().unwrap());
    assert!(errors.is_empty(), "{errors:?}");
    let ctx = Context::default();
    r.open_webview(&r.command_id("web-tools", "json-format"), "", false, &ctx)
        .unwrap();
    until(&r, &ctx, || has("c2-test:loaded"));
    let caption = HSTRING::from(format!("AURIX · {title} (web-tools)"));
    let h = unsafe { FindWindowW(None, &caption).unwrap().0 };
    for (attempt, choice) in [(1, IDNO), (2, IDYES)] {
        unsafe {
            PostMessageW(h, WM_CLOSE, 0, 0);
        }
        until(&r, &ctx, || has(&format!("c2-test:waiting:{attempt}")));
        r.webviews.0.lock().unwrap()[0]
            .closing
            .expire_sent_request();
        // Interact only with a modal owned by this instance's unique test window.
        until(&r, &ctx, || unsafe {
            let dialog = GetWindow(h, GW_ENABLEDPOPUP);
            if dialog.is_null() || GetWindow(dialog, GW_OWNER) != h {
                return false;
            }
            let button = GetDlgItem(dialog, choice);
            !button.is_null() && PostMessageW(button, BM_CLICK, 0, 0) != 0
        });
        if choice == IDNO {
            until(&r, &ctx, || {
                has("c2-test:aborted:1") && !r.webviews.0.lock().unwrap()[0].closing.busy()
            });
        }
    }
    until(&r, &ctx, || r.webviews.0.lock().unwrap().is_empty());
}
