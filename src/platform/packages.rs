use std::{
    ffi::OsString,
    fs,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows_sys::{Win32::UI::Controls::Dialogs::*, w};

pub fn choose() -> Result<Option<PathBuf>, String> {
    let mut path = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: w!("AURIX 插件包\0*.aurix\0"),
        nFilterIndex: 1,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrTitle: w!("导入 AURIX 插件"),
        Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        let code = unsafe { CommDlgExtendedError() };
        return if code == 0 {
            Ok(None)
        } else {
            Err(format!("选择文件失败 {code}"))
        };
    }
    let len = path.iter().position(|c| *c == 0).unwrap_or(path.len());
    Ok(Some(OsString::from_wide(&path[..len]).into()))
}
pub fn is_package(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("aurix"))
}

// Queue a path before signaling the single-instance listener. No request implies consent.
fn inbox() -> Option<PathBuf> {
    super::data_dir().map(|d| d.join("plugin-inbox"))
}
pub fn enqueue_argument() -> std::io::Result<()> {
    let Some(file) = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .find(|p| is_package(p))
    else {
        return Ok(());
    };
    let file = std::path::absolute(file)?;
    let dir = inbox().ok_or_else(|| std::io::Error::other("插件数据目录不可用"))?;
    fs::create_dir_all(&dir)?;
    let key = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let temp = dir.join(format!("{key}.tmp"));
    fs::write(&temp, serde_json::to_vec(&file)?)?;
    fs::rename(temp, dir.join(format!("{key}.request")))
}
pub fn incoming() -> Vec<PathBuf> {
    let Some(dir) = inbox() else { return vec![] };
    let mut files = vec![];
    for item in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = item.path();
        if path.extension().is_some_and(|ext| ext == "request")
            && item.file_type().is_ok_and(|t| t.is_file())
            && item.metadata().is_ok_and(|m| m.len() <= 262144)
        {
            if let Ok(data) = fs::read(&path)
                && let Ok(file) = serde_json::from_slice::<PathBuf>(&data)
                && file.is_absolute()
                && is_package(&file)
            {
                files.push(file);
            }
            let _ = fs::remove_file(path);
        }
    }
    files
}
pub fn dropped(ctx: &eframe::egui::Context) -> Vec<PathBuf> {
    ctx.input_mut(|input| {
        let mut files = vec![];
        input.raw.dropped_files.retain(|f| {
            if let Some(path) = &f.path
                && is_package(path)
            {
                files.push(path.clone());
                false
            } else {
                true
            }
        });
        files
    })
}

#[test]
fn b2_drops_preserve_regular_attachments() {
    let ctx = eframe::egui::Context::default();
    ctx.input_mut(|i| {
        for name in ["插件 包.AURIX", "photo.png"] {
            i.raw.dropped_files.push(eframe::egui::DroppedFile {
                path: Some(name.into()),
                ..Default::default()
            });
        }
    });
    assert_eq!(dropped(&ctx), vec![PathBuf::from("插件 包.AURIX")]);
    assert!(dropped(&ctx).is_empty());
    ctx.input(|i| assert_eq!(i.raw.dropped_files.len(), 1));
}
