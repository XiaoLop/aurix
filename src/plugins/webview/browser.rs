//! One STA per detached window. All COM references stay on this thread.
use super::*;
use std::{cell::Cell, rc::Rc, sync::OnceLock, time::Instant};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::Com::*,
        UI::{Shell::SHCreateMemStream, WindowsAndMessaging::*},
    },
    core::{HRESULT, HSTRING, Interface, PCWSTR, PWSTR, w},
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

type Fallible<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Create = unsafe extern "system" fn(
    PCWSTR,
    PCWSTR,
    *mut std::ffi::c_void,
    *mut std::ffi::c_void,
) -> HRESULT;

fn loader() -> Fallible<Create> {
    // Load by absolute path only on first use. Keep the loader resident for COM callbacks.
    static CREATE: OnceLock<std::result::Result<Create, String>> = OnceLock::new();
    Ok(CREATE
        .get_or_init(|| {
            let root = resource_root().map_err(|e| e.to_string())?;
            let dir = if cfg!(feature = "packaged") {
                root
            } else {
                root.join("assets")
            };
            let file = HSTRING::from(dir.join("webview2/WebView2Loader.dll").as_os_str());
            unsafe {
                let module = LoadLibraryExW(
                    file.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                );
                if module.is_null() {
                    return Err("无法加载 WebView2Loader.dll".into());
                }
                let proc = GetProcAddress(
                    module,
                    c"CreateCoreWebView2EnvironmentWithOptions".as_ptr().cast(),
                )
                .ok_or("WebView2Loader 版本错误")?;
                Ok(std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    Create,
                >(proc))
            }
        })
        .clone()?)
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Frame(HWND);
impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
// Each WebView has its own STA. WM_SIZE can run inside a native modal
// resize loop, before control returns to pump(). Never hold a borrow across COM.
thread_local! {
    static RESIZE_TARGET: Cell<Option<ICoreWebView2Controller>> = const { Cell::new(None) };
    static LAST_BOUNDS: Cell<Option<windows::Win32::Foundation::RECT>> = const { Cell::new(None) };
}

fn apply_bounds(ctl: &ICoreWebView2Controller, h: *mut std::ffi::c_void) -> windows::core::Result<()> {
    let rect = shell::bounds(h);
    if LAST_BOUNDS.get() != Some(rect) {
        unsafe { ctl.SetBounds(rect)? };
        LAST_BOUNDS.set(Some(rect));
    }
    Ok(())
}

pub(super) fn resize_content(h: *mut std::ffi::c_void) {
    if let Some(ctl) = RESIZE_TARGET.take() {
        // The message pump retries transient failures outside the window procedure.
        let _ = apply_bounds(&ctl, h);
        RESIZE_TARGET.set(Some(ctl));
    }
}

fn set_background(ctl: &ICoreWebView2Controller, dark: bool) -> windows::core::Result<()> {
    let bg = if dark { aurix_plugin_sdk::theme::ISLAND_BG } else { LIGHT_BG };
    unsafe {
        ctl.cast::<ICoreWebView2Controller2>()?.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
            A: 255, R: bg.r(), G: bg.g(), B: bg.b(),
        })
    }
}

struct Controller(ICoreWebView2Controller);
impl Drop for Controller {
    fn drop(&mut self) {
        RESIZE_TARGET.set(None);
        LAST_BOUNDS.set(None);
        unsafe {
            let _ = self.0.Close();
        }
    }
}
pub(super) struct Profile(PathBuf);
impl Drop for Profile {
    fn drop(&mut self) {
        let mut last = None;
        for _ in 0..100 {
            match fs::remove_dir_all(&self.0) {
                Ok(()) => return,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return,
                Err(e) => {
                    last = Some(e);
                    thread::sleep(Duration::from_millis(100));
                }
            }
        }
        // A partial recursive removal may already have deleted the marker.
        let marker = self.0.join(".aurix-session");
        if let Some(root) = self.0.parent()
            && let Ok(relative) = marker.strip_prefix(root)
            && check_path(root, relative).is_ok()
        {
            let _ = fs::write(marker, b"C2");
        }
        log_diagnostics(&[format!("WebView 临时资料清理失败 {last:?}")]);
    }
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    LRESULT(unsafe { shell::procedure(hwnd.0, msg, w.0, l.0) })
}
fn frame(win: &Window) -> Fallible<Frame> {
    let class = w!("AurixWebPanel");
    unsafe {
        static REGISTER: OnceLock<u16> = OnceLock::new();
        if *REGISTER.get_or_init(|| {
            RegisterClassW(&WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(procedure),
                lpszClassName: class,
                ..Default::default()
            })
        }) == 0
        {
            return Err("无法注册窗口".into());
        }
        let style = if win.resizable {
            WS_OVERLAPPEDWINDOW
        } else {
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX
        };
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForSystem().max(96);
        Ok(Frame(CreateWindowExW(
            Default::default(),
            class,
            &HSTRING::from(&win.title),
            style | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            (win.width * dpi / 96) as i32,
            (win.height * dpi / 96) as i32,
            None,
            None,
            None,
            None,
        )?))
    }
}
fn pump(win: &Window, deadline: Instant, frame: Option<HWND>) -> Fallible<bool> {
    unsafe {
        let mut msg = MSG::default();
        if win.stop.load(Ordering::Acquire) {
            return Ok(false);
        }
        if Instant::now() > deadline {
            return Err("WebView 初始化超时".into());
        }
        match GetMessageW(&mut msg, None, 0, 0).0 {
            -1 => return Err(windows::core::Error::from_thread().into()),
            0 => return Ok(false),
            _ => {
                if msg.message == WM_KEYDOWN
                    && frame.is_some_and(|h| shell::key(h.0, msg.hwnd.0, msg.wParam.0))
                {
                    return Ok(true);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        Ok(true)
    }
}
fn wait<T>(win: &Window, rx: mpsc::Receiver<windows::core::Result<T>>) -> Fallible<T> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        match rx.try_recv() {
            Ok(result) => return Ok(result?),
            Err(mpsc::TryRecvError::Disconnected) => return Err("WebView 初始化失败".into()),
            Err(mpsc::TryRecvError::Empty) => {
                if !pump(win, until, None)? {
                    return Err("已关闭".into());
                }
            }
        }
    }
}
fn recover_profiles(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for item in entries.flatten() {
        let name = item.file_name();
        let Some(id) = name.to_str() else { continue };
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let marker = Path::new(id).join(".aurix-session");
        if check_path(root, &marker).is_ok()
            && fs::read(root.join(marker)).is_ok_and(|v| v == b"C2")
        {
            let _ = fs::remove_dir_all(item.path());
        }
    }
}

pub(super) fn recover() -> io::Result<()> {
    let data = crate::platform::data_dir().ok_or(io::ErrorKind::NotFound)?;
    // One app instance per data root. Only reclaim directories marked by this host.
    static RECOVER: OnceLock<()> = OnceLock::new();
    check_path(&data, Path::new("webview")).map_err(io::Error::other)?;
    RECOVER.get_or_init(|| recover_profiles(&data.join("webview")));
    Ok(())
}
pub(super) fn profile(win: &Window) -> Fallible<Profile> {
    let data = crate::platform::data_dir().ok_or("缺少数据目录")?;
    let relative = Path::new("webview").join(win.init["session"].as_str().unwrap());
    check_path(&data, &relative)?;
    fs::create_dir_all(data.join("webview"))?;
    fs::create_dir(data.join(&relative))?;
    let profile = Profile(data.join(relative));
    fs::write(profile.0.join(".aurix-session"), b"C2")?;
    Ok(profile)
}
pub(super) fn run(win: &Window) -> Fallible<()> {
    let create = loader()?;
    let data = crate::platform::data_dir().ok_or("缺少数据目录")?;
    let profile = data
        .join("webview")
        .join(win.init["session"].as_str().unwrap());
    // Safety: the STA, HWND and controller outlive all callbacks; drop in reverse order.
    unsafe {
        use windows_sys::Win32::UI::HiDpi::*;
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apartment = Apartment;
        let frame = frame(win)?;
        let hwnd = frame.0;
        shell::install(hwnd.0, win);
        if SetTimer(Some(hwnd), 1, 50, None) == 0 {
            return Err("无法初始化窗口计时器".into());
        }
        let (tx, rx) = mpsc::channel();
        let callback =
            CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |status, env| {
                let _ =
                    tx.send(status.and_then(|_| env.ok_or_else(windows::core::Error::from_thread)));
                Ok(())
            }));
        let folder = HSTRING::from(profile.as_os_str());
        #[cfg(test)]
        let missing = HSTRING::from(profile.join("missing-runtime").as_os_str());
        let runtime = PCWSTR::null();
        #[cfg(test)]
        let runtime = if win.init["query"] == "c2-missing-runtime" {
            PCWSTR(missing.as_ptr())
        } else {
            runtime
        };
        create(
            runtime,
            PCWSTR(folder.as_ptr()),
            std::ptr::null_mut(),
            callback.as_raw(),
        )
        .ok()?;
        let env = wait(win, rx)?;
        let (tx, rx) = mpsc::channel();
        env.CreateCoreWebView2Controller(
            hwnd,
            &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |status, c| {
                let _ =
                    tx.send(status.and_then(|_| c.ok_or_else(windows::core::Error::from_thread)));
                Ok(())
            })),
        )?;
        let controller = Controller(wait(win, rx)?);
        let ctl = &controller.0;
        set_background(ctl, win.init["dark"] == true)?;
        ctl.cast::<ICoreWebView2Controller4>()?
            .SetAllowExternalDrop(false)?;
        let mut focus_token = 0;
        ctl.add_MoveFocusRequested(
            &MoveFocusRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(a) = args {
                    let mut reason = COREWEBVIEW2_MOVE_FOCUS_REASON_NEXT;
                    a.Reason(&mut reason)?;
                    if shell::focus_button(
                        hwnd.0,
                        reason == COREWEBVIEW2_MOVE_FOCUS_REASON_PREVIOUS,
                    ) {
                        a.SetHandled(true)?;
                    }
                }
                Ok(())
            })),
            &mut focus_token,
        )?;
        let web = ctl.CoreWebView2()?;
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
        };
        let mut pid = 0;
        web.BrowserProcessId(&mut pid)?;
        let raw = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        let browser = (!raw.is_null()).then(|| OwnedHandle::from_raw_handle(raw));
        let monitor = env.cast::<ICoreWebView2Environment5>()?;
        let exited = Rc::new(Cell::new(false));
        let signal = exited.clone();
        let mut exit_token = 0;
        monitor.add_BrowserProcessExited(
            &BrowserProcessExitedEventHandler::create(Box::new(move |_, _| {
                signal.set(true);
                Ok(())
            })),
            &mut exit_token,
        )?;
        let ready = configure(win, &web, env)?;
        apply_bounds(ctl, hwnd.0)?;
        RESIZE_TARGET.set(Some(ctl.clone()));
        ctl.SetIsVisible(false)?;
        let mut visible = false;
        let _ = ShowWindow(hwnd, SW_SHOW);
        let deadline = Instant::now() + Duration::from_secs(15);
        while pump(
            win,
            if ready.0.get() {
                Instant::now() + Duration::from_secs(60)
            } else {
                deadline
            },
            Some(hwnd),
        )? {
            if !visible && (ready.2.get() || (ready.0.get() && Instant::now() >= deadline)) {
                ctl.SetIsVisible(true)?;
                ctl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?;
                visible = true;
            }
            if let Some(back) = shell::take_focus() {
                ctl.MoveFocus(if back {
                    COREWEBVIEW2_MOVE_FOCUS_REASON_PREVIOUS
                } else {
                    COREWEBVIEW2_MOVE_FOCUS_REASON_NEXT
                })?;
            }
            if shell::take_close() {
                if !ready.0.get() {
                    break;
                }
                let req = Request {
                    session: win.init["session"].as_str().unwrap().to_owned(),
                    id: 1,
                    method: "$close".into(),
                    params: None,
                };
                if win.incoming.try_send(req).is_err() {
                    shell::request_close();
                }
            }
            if !IsIconic(hwnd).as_bool() {
                apply_bounds(ctl, hwnd.0)?;
            }
            if ready.0.get() {
                for _ in 0..32 {
                    let Ok(message) = win.outgoing.try_recv() else {
                        break;
                    };
                    if message["kind"] == "theme" {
                        set_background(ctl, message["data"] == true)?;
                        shell::theme(hwnd.0, message["data"] == true);
                    }
                    if message["kind"] == "activate" {
                        if IsIconic(hwnd).as_bool() {
                            let _ = ShowWindow(hwnd, SW_RESTORE);
                        }
                        if SetForegroundWindow(hwnd).as_bool() {
                            let _ = ctl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                        } else {
                            let _ = FlashWindow(hwnd, true);
                        }
                        continue;
                    }
                    if message["kind"] == "beforeClose" {
                        let _ = ctl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                    }
                    web.PostWebMessageAsJson(&HSTRING::from(message.to_string()))?;
                    if message["kind"] == "abortClose" {
                        if MessageBoxW(
                            Some(hwnd),
                            w!("插件未能及时确认。强制关闭可能丢失未保存的内容。是否强制关闭？"),
                            w!("AURIX · 关闭超时"),
                            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                        ) == IDYES
                        {
                            PostQuitMessage(0);
                        } else {
                            win.incoming.try_send(Request {
                                session: win.init["session"].as_str().unwrap().to_owned(),
                                id: message["id"].as_u64().unwrap() as u32,
                                method: "$resumeClose".into(),
                                params: None,
                            })?;
                        }
                    }
                }
            }
        }
        super::process::emit("closing");
        let _ = web.remove_WebResourceRequested(ready.1);
        drop(web);
        let _ = ctl.remove_MoveFocusRequested(focus_token);
        drop(controller);
        drop(frame);
        {
            let until = Instant::now() + Duration::from_secs(9);
            while Instant::now() < until {
                if let Some(handle) = &browser {
                    if WaitForSingleObject(handle.as_raw_handle(), 25) == 0 {
                        break;
                    }
                } else if exited.get() {
                    break;
                } else {
                    thread::sleep(Duration::from_millis(25));
                }
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let _ = monitor.remove_BrowserProcessExited(exit_token);
        }
    }
    Ok(())
}

fn read(
    get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>,
) -> windows::core::Result<String> {
    let mut raw = PWSTR::null();
    get(&mut raw)?;
    Ok(take_pwstr(raw))
}
const POLICY: &str = concat!(
    "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n",
    "Permissions-Policy: clipboard-read=(), clipboard-write=(), camera=(), microphone=(), geolocation=()\r\n",
    "Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; ",
    "base-uri 'none'; form-action 'none'; frame-ancestors 'none'; sandbox allow-scripts allow-same-origin"
);
fn configure(
    win: &Window,
    web: &ICoreWebView2,
    env: ICoreWebView2Environment,
) -> Fallible<(Rc<Cell<bool>>, i64, Rc<Cell<bool>>)> {
    let entry = format!("{}ui/index.html", win.origin);
    let ready = Rc::new(Cell::new(false));
    let mut token = 0;
    let styled = Rc::new(Cell::new(false));
    let mut resource_token = 0;
    unsafe {
        let settings = web.Settings()?.cast::<ICoreWebView2Settings4>()?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreBrowserAcceleratorKeysEnabled(false)?;
        settings.SetIsBuiltInErrorPageEnabled(false)?;
        settings.SetIsGeneralAutofillEnabled(false)?;
        settings.SetIsPasswordAutosaveEnabled(false)?;
        let allowed = entry.clone();
        let first = Cell::new(true);
        web.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(a) = args {
                    a.SetCancel(!first.replace(false) || read(|p| a.Uri(p))? != allowed)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(|_, a| {
                if let Some(a) = a {
                    a.SetCancel(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, a| {
                if let Some(a) = a {
                    a.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, a| {
                if let Some(a) = a {
                    a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, a| {
                if let Some(a) = a {
                    a.SetCancel(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.cast::<ICoreWebView2_18>()?
            .add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, a| {
                    if let Some(a) = a {
                        a.SetCancel(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        web.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(|_, _| {
                shell::request_close();
                Ok(())
            })),
            &mut token,
        )?;
        web.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(|_, _| {
                PostQuitMessage(0);
                Ok(())
            })),
            &mut token,
        )?;
        web.cast::<ICoreWebView2_22>()?
            .AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
        let assets = win.assets.clone();
        let style = win.init["style"].as_str().unwrap_or("legacy").to_owned();
        let origin = win.origin.clone();
        web.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(event) = args else { return Ok(()) };
                let denied = env.CreateWebResourceResponse(
                    None,
                    403,
                    w!("Blocked"),
                    w!("Cache-Control: no-store"),
                )?;
                event.SetResponse(&denied)?;
                let request = event.Request()?;
                let uri = read(|p| request.Uri(p))?;
                if read(|p| request.Method(p))? != "GET" {
                    return Ok(());
                }
                let Some(path) = uri.strip_prefix(&origin) else {
                    return Ok(());
                };
                let Some(data) =
                    builtin_style(&style, path).or_else(|| assets.get(path).map(Vec::as_slice))
                else {
                    return Ok(());
                };
                let mime = match path.rsplit('.').next().unwrap_or("") {
                    "html" => "text/html; charset=utf-8",
                    "js" => "text/javascript; charset=utf-8",
                    "css" => "text/css; charset=utf-8",
                    "png" => "image/png",
                    "jpeg" | "jpg" => "image/jpeg",
                    "webp" => "image/webp",
                    "ico" => "image/x-icon",
                    _ => return Ok(()),
                };
                let headers = format!("Content-Type: {mime}\r\n{POLICY}");
                if let Some(stream) = SHCreateMemStream(Some(data)) {
                    let response = env.CreateWebResourceResponse(
                        &stream,
                        200,
                        w!("OK"),
                        &HSTRING::from(headers),
                    )?;
                    event.SetResponse(&response)?;
                }
                Ok(())
            })),
            &mut resource_token,
        )?;
        let sdk = include_str!("sdk.js")
            .replace("// __AURIX_COMPONENTS__", include_str!("ui.js"))
            .replace("__AURIX_INIT__", &win.init.to_string());
        let (tx, rx) = mpsc::channel();
        web.AddScriptToExecuteOnDocumentCreated(
            &HSTRING::from(format!(
                "if(window===top && location.href === {}) {{ {} }}",
                json!(entry),
                sdk
            )),
            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
                move |status, _| {
                    let _ = tx.send(status);
                    Ok(())
                },
            )),
        )?;
        wait(win, rx)?;
        let page = entry.clone();
        let incoming = win.incoming.clone();
        let ctx = win.ctx.clone();
        let stop = win.stop.clone();
        let loaded = ready.clone();

        let painted = styled.clone();
        web.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
                let (Some(web), Some(a)) = (sender, args) else {
                    return Ok(());
                };
                if stop.load(Ordering::Acquire)
                    || read(|p| a.Source(p))? != page
                    || read(|p| web.Source(p))? != page
                {
                    return Ok(());
                }
                let raw = read(|p| a.WebMessageAsJson(p))?;
                #[cfg(test)]
                if raw.starts_with("\"c2-test:") {
                    super::process::emit(&raw);
                    return Ok(());
                }
                if raw == "\"styled\"" {
                    painted.set(true);
                    return Ok(());
                }
                if raw == "\"ready\"" {
                    loaded.set(true);
                    return Ok(());
                }
                if raw.len() > MAX {
                    stop.store(true, Ordering::Release);
                    return Ok(());
                }
                if let Ok(req) = serde_json::from_str::<Request>(&raw) {
                    if incoming.try_send(req).is_err() {
                        stop.store(true, Ordering::Release);
                    }
                    ctx.request_repaint();
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.Navigate(&HSTRING::from(entry))?;
    }
    Ok((ready, resource_token, styled))
}

fn builtin_style(style: &str, path: &str) -> Option<&'static [u8]> {
    match (style, path) {
        ("default" | "minimal", "_aurix/v1/base.css") => Some(include_bytes!("base.css")),
        ("default", "_aurix/v1/controls.css") => Some(include_bytes!("controls.css")),
        (_, "_aurix/v1/overlay.css") => Some(include_bytes!("overlay.css")),
        _ => None,
    }
}

#[test]
fn builtin_paths_are_exact_and_mode_scoped() {
    for style in ["legacy", "custom", "minimal", "default"] {
        assert!(builtin_style(style, "_aurix/v1/overlay.css").is_some());
        assert_eq!(
            builtin_style(style, "_aurix/v1/base.css").is_some(),
            matches!(style, "minimal" | "default")
        );
        assert_eq!(
            builtin_style(style, "_aurix/v1/controls.css").is_some(),
            style == "default"
        );
        for raw in [
            "_aurix/v1/controls.css?x",
            "ui/base.css",
            "_aurix/v1/sdk.js",
            "_aurix/v1/../index.html",
        ] {
            assert!(builtin_style(style, raw).is_none());
        }
    }
}
