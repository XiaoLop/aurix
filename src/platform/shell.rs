use std::{
    ffi::OsString,
    io,
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr, slice,
    sync::Mutex,
};

use eframe::egui::ColorImage;
use windows::{
    Win32::{
        Foundation::SIZE,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IDispatch,
                IPersistFile, IServiceProvider, STGM_READ,
            },
            Variant::VARIANT,
        },
        UI::Shell::{
            CLSID_InternetShortcut, IShellBrowser, IShellDispatch2, IShellFolderViewDual,
            IShellItemImageFactory, IShellLinkW, IShellWindows, IUniformResourceLocatorW,
            SHCreateItemFromParsingName, SID_STopLevelBrowser, SIIGBF_ICONONLY, SVGIO_BACKGROUND,
            SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellLink, ShellWindows,
        },
    },
    core::{BSTR, Interface, PCWSTR},
};
use windows_sys::Win32::{
    Globalization::{CSTR_EQUAL, CompareStringOrdinal},
    Graphics::Gdi::{
        BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GdiFlush, GetDIBits, GetObjectW, HBITMAP, SelectObject,
    },
    UI::{
        Shell::{
            SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHDefExtractIconW, SHELLEXECUTEINFOW,
            SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW, ShellExecuteExW,
        },
        WindowsAndMessaging::{
            AllowSetForegroundWindow, DI_NORMAL, DestroyIcon, DrawIconEx, GetShellWindow,
            GetWindowThreadProcessId, HICON, SW_SHOWNORMAL,
        },
    },
};

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn wide_str(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuiltinApp {
    ThisPc,
    Cmd,
}

impl BuiltinApp {
    pub const fn label(self) -> &'static str {
        match self {
            Self::ThisPc => "我的电脑",
            Self::Cmd => "CMD 终端",
        }
    }
}

fn cmd_path() -> PathBuf {
    std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
        .join("cmd.exe")
}

pub fn same_path(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    let left = wide_path(left);
    let right = wide_path(right);
    // Windows ordinal case folding matches casing in Win32 paths.
    unsafe { CompareStringOrdinal(left.as_ptr(), -1, right.as_ptr(), -1, 1) == CSTR_EQUAL }
}

pub fn open_path(path: &Path) -> io::Result<()> {
    std::fs::metadata(path)?;
    execute_shell_wide(&wide_path(path), None, None)
}

fn execute_shell_wide(
    path: &[u16],
    parameters: Option<&str>,
    directory: Option<&Path>,
) -> io::Result<()> {
    let directory = directory.map(wide_path);
    let parameters = parameters.map(wide_str);
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpFile: path.as_ptr(),
        lpParameters: parameters
            .as_ref()
            .map_or(ptr::null(), |value| value.as_ptr()),
        lpDirectory: directory
            .as_ref()
            .map_or(ptr::null(), |value| value.as_ptr()),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // Pass the original .lnk to the Shell so it applies the link's launch settings.
    if unsafe { ShellExecuteExW(&mut request) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn execute_from_explorer(
    target: &BSTR,
    parameters: Option<&str>,
    directory: Option<&Path>,
) -> windows::core::Result<()> {
    fn at(stage: &str) -> impl FnOnce(windows::core::Error) -> windows::core::Error + '_ {
        move |error| {
            windows::core::Error::new(error.code(), format!("{stage}：{}", error.message()))
        }
    }
    let empty = VARIANT::default();
    let parameters =
        parameters.map_or_else(VARIANT::default, |args| VARIANT::from(BSTR::from(args)));
    let directory = directory.map_or_else(VARIANT::default, |path| {
        VARIANT::from(BSTR::from_wide(
            &path.as_os_str().encode_wide().collect::<Vec<_>>(),
        ))
    });
    // The GUI thread is initialized for OLE. Use the desktop view's Shell object
    // so ShellExecute runs in the desktop Explorer process.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)
            .map_err(at("连接 ShellWindows"))?;
        let desktop = windows
            .FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut 0, SWFO_NEEDDISPATCH)
            .map_err(at("查找桌面 Explorer"))?;
        let browser: IShellBrowser = desktop
            .cast::<IServiceProvider>()
            .map_err(at("查询桌面服务接口"))?
            .QueryService(&SID_STopLevelBrowser)
            .map_err(at("获取桌面浏览器服务"))?;
        let background: IDispatch = browser
            .QueryActiveShellView()
            .map_err(at("获取桌面视图"))?
            .GetItemObject(SVGIO_BACKGROUND)
            .map_err(at("获取桌面视图对象"))?;
        let folder: IShellFolderViewDual = background.cast().map_err(at("查询桌面视图接口"))?;
        let shell: IShellDispatch2 = folder
            .Application()
            .map_err(at("获取 Explorer Shell 对象"))?
            .cast()
            .map_err(at("查询 Explorer 启动接口"))?;
        // The click can give us foreground permission. Pass it to the Explorer
        // process that owns the desktop and is about to launch the application.
        let mut explorer_pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), &mut explorer_pid);
        if explorer_pid != 0 {
            AllowSetForegroundWindow(explorer_pid);
        }
        shell
            .ShellExecute(
                target,
                &parameters,
                &directory,
                &empty,
                &VARIANT::from(SW_SHOWNORMAL),
            )
            .map_err(at("提交 Explorer ShellExecute 请求"))
    }
}

#[derive(Debug)]
pub enum LaunchOutcome {
    ExplorerAccepted,
    ShellAccepted,
}

#[derive(Debug)]
pub struct LaunchError {
    pub stage: &'static str,
    pub source: io::Error,
    pub explorer_error: Option<windows::core::Error>,
}

fn launch_target(
    display_target: &str,
    explorer_target: &BSTR,
    shell_target: &[u16],
    parameters: Option<&str>,
    directory: Option<&Path>,
) -> Result<LaunchOutcome, LaunchError> {
    let explorer_error = match execute_from_explorer(explorer_target, parameters, directory) {
        Ok(()) => return Ok(LaunchOutcome::ExplorerAccepted),
        Err(error) => error,
    };
    eprintln!("[启动] {display_target}：Explorer 委托失败，回退 Windows Shell：{explorer_error}");
    execute_shell_wide(shell_target, parameters, directory).map_err(|source| LaunchError {
        stage: "Windows Shell（ShellExecuteExW）",
        source,
        explorer_error: Some(explorer_error),
    })?;
    Ok(LaunchOutcome::ShellAccepted)
}

pub fn launch_app(path: &Path) -> Result<LaunchOutcome, LaunchError> {
    std::fs::metadata(path).map_err(|source| LaunchError {
        stage: "检查启动路径",
        source,
        explorer_error: None,
    })?;
    let extension = path.extension();
    let directory =
        if path.is_absolute() && extension.is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) {
            path.parent()
        } else {
            None
        };
    let explorer_target = BSTR::from_wide(&path.as_os_str().encode_wide().collect::<Vec<_>>());
    let shell_target = wide_path(path);
    launch_target(
        &path.display().to_string(),
        &explorer_target,
        &shell_target,
        None,
        directory,
    )
}

pub(super) fn launch_shell_entry(target: &str) -> Result<LaunchOutcome, LaunchError> {
    launch_target(target, &BSTR::from(target), &wide_str(target), None, None)
}

pub(super) fn launch_system_tool(
    path: &Path,
    parameters: Option<&str>,
) -> Result<LaunchOutcome, LaunchError> {
    let wide = wide_path(path);
    launch_target(
        &path.display().to_string(),
        &BSTR::from_wide(&wide[..wide.len() - 1]),
        &wide,
        parameters,
        path.parent(),
    )
}

pub fn launch_builtin(builtin: BuiltinApp) -> Result<LaunchOutcome, LaunchError> {
    match builtin {
        BuiltinApp::ThisPc => {
            const THIS_PC_TARGET: &str = "shell:MyComputerFolder";
            let explorer_target = BSTR::from(THIS_PC_TARGET);
            let shell_target = wide_str(THIS_PC_TARGET);
            launch_target(THIS_PC_TARGET, &explorer_target, &shell_target, None, None)
        }
        BuiltinApp::Cmd => {
            let cmd = cmd_path();
            std::fs::metadata(&cmd).map_err(|source| LaunchError {
                stage: "检查启动路径",
                source,
                explorer_error: None,
            })?;
            let directory = std::env::var_os("USERPROFILE").map(PathBuf::from);
            let explorer_target =
                BSTR::from_wide(&cmd.as_os_str().encode_wide().collect::<Vec<_>>());
            let shell_target = wide_path(&cmd);
            launch_target(
                &cmd.display().to_string(),
                &explorer_target,
                &shell_target,
                None,
                directory.as_deref(),
            )
        }
    }
}

static ICON_LOCK: Mutex<()> = Mutex::new(());

pub(super) struct ComGuard(bool);

impl ComGuard {
    pub(super) fn enter() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self(hr.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub fn builtin_icon(builtin: BuiltinApp) -> Option<ColorImage> {
    let _lock = ICON_LOCK.lock().ok()?;
    let _com = ComGuard::enter();
    const SOURCE_PIXELS: u32 = 256;
    match builtin {
        BuiltinApp::ThisPc => shell_icon(&wide_str("shell:MyComputerFolder"), SOURCE_PIXELS)
            .or_else(|| {
                shell_icon(
                    &wide_str("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"),
                    SOURCE_PIXELS,
                )
            })
            .or_else(|| extract_icon(&wide_str("shell32.dll"), 15, SOURCE_PIXELS)),
        BuiltinApp::Cmd => {
            let cmd = cmd_path();
            extract_app_icon(&cmd, SOURCE_PIXELS)
                .or_else(|| extract_icon(&wide_str("cmd.exe"), 0, SOURCE_PIXELS))
        }
    }
}

pub(super) fn shell_entry_icon(target: &str, pixels: u32) -> Option<ColorImage> {
    let _lock = ICON_LOCK.lock().ok()?;
    let _com = ComGuard::enter();
    shell_icon(&wide_str(target), pixels)
}

pub fn app_icon(path: &Path) -> Option<ColorImage> {
    app_icon_at_size(path, 256)
}

pub fn app_icon_at_size(path: &Path, pixels: u32) -> Option<ColorImage> {
    let _lock = ICON_LOCK.lock().ok()?;
    let _com = ComGuard::enter();
    extract_app_icon(path, pixels)
}

fn extract_app_icon(path: &Path, pixels: u32) -> Option<ColorImage> {
    let wide = wide_path(path);
    let extension = path.extension()?;
    let resource = if extension.eq_ignore_ascii_case("lnk") {
        shortcut_icon_location(&wide)
    } else if extension.eq_ignore_ascii_case("exe") {
        Some((wide.clone(), 0))
    } else {
        None
    };
    resource
        .and_then(|(file, index)| extract_icon(&file, index, pixels))
        .or_else(|| shell_icon(&wide, pixels))
        .or_else(|| legacy_icon(&wide))
}

fn load_shortcut(path: &[u16]) -> Option<IShellLinkW> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Load(PCWSTR(path.as_ptr()), STGM_READ)
            .ok()?;
        Some(link)
    }
}

fn shortcut_target(link: &IShellLinkW) -> Option<PathBuf> {
    let mut file = vec![0; 32_768];
    unsafe { link.GetPath(&mut file, ptr::null_mut(), 0).ok()? };
    let end = file.iter().position(|&part| part == 0)?;
    (end != 0).then(|| PathBuf::from(OsString::from_wide(&file[..end])))
}

pub(super) fn indexed_shortcut_target(path: &Path) -> Option<PathBuf> {
    let link = load_shortcut(&wide_path(path))?;
    // Shell links to virtual items can be launched even without a filesystem target.
    Some(shortcut_target(&link).unwrap_or_else(|| path.to_path_buf()))
}

pub(super) fn internet_shortcut_url(path: &Path) -> Option<String> {
    let path = wide_path(path);
    unsafe {
        let link: IUniformResourceLocatorW =
            CoCreateInstance(&CLSID_InternetShortcut, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Load(PCWSTR(path.as_ptr()), STGM_READ)
            .ok()?;
        let url = link.GetURL().ok()?;
        if url.is_null() {
            return None;
        }
        let result = url.to_string().ok();
        CoTaskMemFree(Some(url.0.cast()));
        result
    }
}

pub fn pin_path(target: &super::SearchTarget) -> io::Result<PathBuf> {
    use super::SearchTarget::*;
    match target {
        Shortcut(p) | AppProtocol { shortcut: p, .. } | Tool(p, None) => Ok(p.clone()),
        Tool(p, Some(args)) => {
            let dir = super::data_dir()
                .ok_or_else(|| io::Error::other("数据目录不可用"))?
                .join("dock-links");
            std::fs::create_dir_all(&dir)?;
            let path = dir.join(format!(
                "{}-{}.lnk",
                p.file_stem().unwrap_or_default().to_string_lossy(),
                args.bytes().map(|c| format!("{c:02x}")).collect::<String>()
            ));
            let _com = ComGuard::enter();
            unsafe {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.SetPath(PCWSTR(wide_path(p).as_ptr()))?;
                link.SetArguments(PCWSTR(wide_str(args).as_ptr()))?;
                link.cast::<IPersistFile>()?
                    .Save(PCWSTR(wide_path(&path).as_ptr()), false)?;
            }
            Ok(path)
        }
        _ => Err(io::Error::other("该系统入口不能固定")),
    }
}
pub fn open_with(app: &Path, file: &Path) -> io::Result<()> {
    if !file.is_file() || !file.is_absolute() {
        return Err(io::Error::other("文件不可用"));
    }
    let mut args = OsString::new();
    let mut directory = None;
    let executable = if app
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("lnk"))
    {
        let _com = ComGuard::enter();
        let link =
            load_shortcut(&wide_path(app)).ok_or_else(|| io::Error::other("快捷方式不可用"))?;
        let mut buf = vec![0u16; 32768];
        let value = |buf: &[u16]| {
            OsString::from_wide(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())])
        };
        unsafe {
            link.GetArguments(&mut buf)?;
            args = value(&buf);
            if link.GetWorkingDirectory(&mut buf).is_ok() && buf[0] != 0 {
                directory = Some(PathBuf::from(value(&buf)));
            }
        }
        shortcut_target(&link).ok_or_else(|| io::Error::other("无法解析应用目标"))?
    } else {
        app.to_owned()
    };
    if !executable
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
        || !executable.is_file()
    {
        return Err(io::Error::other("该应用不支持文件参数"));
    }
    if [
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "wscript.exe",
        "cscript.exe",
        "mshta.exe",
    ]
    .iter()
    .any(|name| {
        executable
            .file_name()
            .is_some_and(|f| f.eq_ignore_ascii_case(name))
    }) {
        return Err(io::Error::other("不支持将文件拖入脚本解释器"));
    }
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new(&executable);
    if !args.is_empty() {
        command.raw_arg(args);
    }
    if let Some(dir) = directory
        .as_deref()
        .filter(|p| p.is_dir())
        .or_else(|| executable.parent())
    {
        command.current_dir(dir);
    }
    command.arg(file).spawn().map(|_| ())
}

pub fn resolve_shortcut(path: &Path) -> Option<PathBuf> {
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk")) {
        let _com = ComGuard::enter();
        load_shortcut(&wide_path(path)).and_then(|link| shortcut_target(&link))
    } else {
        None
    }
}

fn shortcut_icon_location(path: &[u16]) -> Option<(Vec<u16>, i32)> {
    // Read the shortcut's metadata without resolving or launching its target.
    let link = load_shortcut(path)?;
    unsafe {
        let mut file = vec![0; 32_768];
        let mut index = 0;
        if link.GetIconLocation(&mut file, &mut index).is_ok() && file[0] != 0 {
            file.truncate(file.iter().position(|&part| part == 0)? + 1);
            return Some((file, index));
        }
    }
    shortcut_target(&link).map(|target| (wide_path(&target), 0))
}

fn extract_icon(path: &[u16], index: i32, size: u32) -> Option<ColorImage> {
    let mut handle = ptr::null_mut();
    unsafe { SHDefExtractIconW(path.as_ptr(), index, 0, &mut handle, ptr::null_mut(), size) };
    if handle.is_null() {
        return None;
    }
    let image = draw_hicon(handle, size as usize);
    unsafe { DestroyIcon(handle) };
    image
}

fn shell_icon(path: &[u16], pixels: u32) -> Option<ColorImage> {
    let side = pixels.clamp(1, 256) as i32;
    // The winit Win32 event thread is initialized for OLE by native file drag and drop.
    unsafe {
        let item: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None).ok()?;
        let bitmap = item
            .GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY)
            .ok()?;
        let image = bitmap_image(bitmap.0);
        DeleteObject(bitmap.0);
        image
    }
}

fn bitmap_image(bitmap: HBITMAP) -> Option<ColorImage> {
    unsafe {
        let mut details = BITMAP::default();
        if GetObjectW(
            bitmap,
            size_of::<BITMAP>() as i32,
            ptr::from_mut(&mut details).cast(),
        ) == 0
        {
            return None;
        }
        let (width, height) = (details.bmWidth, details.bmHeight);
        if !(1..=1024).contains(&width) || !(1..=1024).contains(&height) {
            return None;
        }
        let mut info = bitmap_info(width, height);
        let mut bytes = vec![0; width as usize * height as usize * 4];
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let scanned = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            bytes.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        DeleteDC(dc);
        (scanned == height)
            .then(|| rgba_image([width as usize, height as usize], &mut bytes))
            .flatten()
    }
}

fn bitmap_info(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn rgba_image(size: [usize; 2], pixels: &mut [u8]) -> Option<ColorImage> {
    if !pixels.chunks_exact(4).any(|pixel| pixel[3] != 0) {
        return None;
    }
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(ColorImage::from_rgba_premultiplied(size, pixels))
}

fn legacy_icon(path: &[u16]) -> Option<ColorImage> {
    let mut info = SHFILEINFOW::default();
    unsafe {
        if SHGetFileInfoW(
            path.as_ptr(),
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        ) == 0
            || info.hIcon.is_null()
        {
            return None;
        }
        let image = draw_hicon(info.hIcon, 32);
        DestroyIcon(info.hIcon);
        image
    }
}

fn draw_hicon(handle: HICON, size: usize) -> Option<ColorImage> {
    unsafe {
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let bitmap_info = bitmap_info(size as i32, size as i32);
        let mut pixels = ptr::null_mut();
        let bitmap = CreateDIBSection(
            dc,
            &bitmap_info,
            DIB_RGB_COLORS,
            &mut pixels,
            ptr::null_mut(),
            0,
        );
        let mut image = None;
        if !bitmap.is_null() {
            let previous = SelectObject(dc, bitmap);
            if !previous.is_null() && !pixels.is_null() {
                ptr::write_bytes(pixels.cast::<u8>(), 0, size * size * 4);
                let drawn = DrawIconEx(
                    dc,
                    0,
                    0,
                    handle,
                    size as i32,
                    size as i32,
                    0,
                    ptr::null_mut(),
                    DI_NORMAL,
                );
                GdiFlush();
                let pixels = slice::from_raw_parts_mut(pixels.cast::<u8>(), size * size * 4);
                if drawn != 0 {
                    image = rgba_image([size, size], pixels);
                }
            }
            if !previous.is_null() {
                SelectObject(dc, previous);
            }
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
        image
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    use super::*;

    #[test]
    fn shortcut_can_supply_a_high_resolution_icon_from_its_executable() {
        unsafe { OleInitialize(None).unwrap() };
        let explorer = PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("explorer.exe");
        let shortcut =
            std::env::temp_dir().join(format!("aurix-icon-{}.lnk", std::process::id()));
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(PCWSTR(wide_path(&explorer).as_ptr())).unwrap();
            link.SetIconLocation(PCWSTR(wide_path(&explorer).as_ptr()), 0)
                .unwrap();
            link.cast::<IPersistFile>()
                .unwrap()
                .Save(PCWSTR(wide_path(&shortcut).as_ptr()), false)
                .unwrap();
        }
        assert_eq!(
            indexed_shortcut_target(&shortcut).as_deref(),
            Some(explorer.as_path())
        );
        let (resource, index) = shortcut_icon_location(&wide_path(&shortcut)).unwrap();
        assert_eq!(resource, wide_path(&explorer));
        assert_eq!(index, 0);
        let link = load_shortcut(&wide_path(&shortcut)).unwrap();
        assert_eq!(shortcut_target(&link).as_deref(), Some(explorer.as_path()));
        drop(link);
        let image = app_icon(&shortcut);
        let search_icon = app_icon_at_size(&shortcut, 48).expect("shortcut has a search icon");
        assert_eq!(search_icon.size, [48, 48]);
        unsafe { OleUninitialize() };
        std::fs::remove_file(shortcut).unwrap();
        let image = image.expect("Explorer has a high-resolution Shell icon");
        assert_eq!(image.size, [256, 256]);
        assert!(image.pixels.iter().any(|pixel| pixel.a() == 0));
    }

    #[test]
    fn builtin_icons_extract_valid_images() {
        unsafe { OleInitialize(None).unwrap() };
        let pc_icon = builtin_icon(BuiltinApp::ThisPc);
        let cmd_icon = builtin_icon(BuiltinApp::Cmd);
        unsafe { OleUninitialize() };
        let pc_icon = pc_icon.expect("This PC should produce a Shell icon");
        let cmd_icon = cmd_icon.expect("CMD should produce an executable icon");
        assert!(pc_icon.width() > 0 && pc_icon.height() > 0);
        assert!(cmd_icon.width() > 0 && cmd_icon.height() > 0);
    }
}
