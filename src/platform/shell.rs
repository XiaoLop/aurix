use std::{
    ffi::OsString,
    io,
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr, slice,
};

use eframe::egui::ColorImage;
use windows::{
    Win32::{
        Foundation::SIZE,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ},
        UI::Shell::{
            IShellItemImageFactory, IShellLinkW, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
            ShellLink,
        },
    },
    core::{Interface, PCWSTR},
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
        WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx, HICON, SW_SHOWNORMAL},
    },
};

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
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
    let path = wide_path(path);
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpFile: path.as_ptr(),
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

pub fn launch_app(path: &Path) -> io::Result<()> {
    let extension = path.extension();
    let target = if extension.is_some_and(|ext| ext.eq_ignore_ascii_case("lnk")) {
        load_shortcut(&wide_path(path)).and_then(|link| shortcut_target(&link))
    } else {
        None
    };
    if super::edge_browser::is_edge_executable(target.as_deref().unwrap_or(path))
        && super::edge_browser::activate_existing()
    {
        return Ok(());
    }
    open_path(path)
}

pub fn app_icon(path: &Path) -> Option<ColorImage> {
    const SOURCE_PIXELS: u32 = 256;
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
        .and_then(|(file, index)| extract_icon(&file, index, SOURCE_PIXELS))
        .or_else(|| shell_icon(&wide, SOURCE_PIXELS))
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
            std::env::temp_dir().join(format!("xl-tools-icon-{}.lnk", std::process::id()));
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
        let (resource, index) = shortcut_icon_location(&wide_path(&shortcut)).unwrap();
        assert_eq!(resource, wide_path(&explorer));
        assert_eq!(index, 0);
        let link = load_shortcut(&wide_path(&shortcut)).unwrap();
        assert_eq!(shortcut_target(&link).as_deref(), Some(explorer.as_path()));
        drop(link);
        let image = app_icon(&shortcut);
        unsafe { OleUninitialize() };
        std::fs::remove_file(shortcut).unwrap();
        let image = image.expect("Explorer has a high-resolution Shell icon");
        assert_eq!(image.size, [256, 256]);
        assert!(image.pixels.iter().any(|pixel| pixel.a() == 0));
    }
}
