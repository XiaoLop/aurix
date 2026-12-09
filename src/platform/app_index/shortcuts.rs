use std::{
    collections::HashSet,
    ffi::OsString,
    fs,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_CommonStartMenu, FOLDERID_Desktop, FOLDERID_PublicDesktop, FOLDERID_StartMenu,
            IShellItem, KF_FLAG_DONT_VERIFY, SHCreateItemFromParsingName, SHGetKnownFolderPath,
            SIGDN_NORMALDISPLAY,
        },
    },
    core::PCWSTR,
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

use super::{IndexedApp, SearchTarget, display_name};
use crate::platform::shell::{indexed_shortcut_target, internet_shortcut_url};

const SKIPPED_DIRECTORIES: &[&str] = &[
    "sdk",
    "doc",
    "docs",
    "samples",
    "sample",
    "examples",
    "example",
    "demos",
    "demo",
    "documentation",
];

pub(super) struct ShortcutSource {
    pub path: PathBuf,
    pub recursive: bool,
}

#[derive(PartialEq, Eq)]
pub(super) struct ShortcutFile {
    path: PathBuf,
    modified: u64,
    created: u64,
    size: u64,
}

pub(super) fn windows_sources() -> Vec<ShortcutSource> {
    [
        (FOLDERID_CommonStartMenu, true),
        (FOLDERID_StartMenu, true),
        (FOLDERID_Desktop, false),
        (FOLDERID_PublicDesktop, false),
    ]
    .into_iter()
    .filter_map(|(folder, recursive)| unsafe {
        let path = SHGetKnownFolderPath(&folder, KF_FLAG_DONT_VERIFY, None).ok()?;
        let result = PathBuf::from(OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0.cast()));
        Some(ShortcutSource {
            path: result,
            recursive,
        })
    })
    .collect()
}

pub(super) fn shortcut_files(sources: &[ShortcutSource]) -> Vec<ShortcutFile> {
    let mut files = Vec::new();
    for source in sources {
        let first = files.len();
        collect_files(&source.path, source.recursive, &mut files);
        files[first..].sort_unstable_by(|left, right| left.path.cmp(&right.path));
    }
    files
}

fn collect_files(directory: &Path, recursive: bool, files: &mut Vec<ShortcutFile>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && recursive {
            let directory_name = entry.file_name();
            if !SKIPPED_DIRECTORIES
                .iter()
                .any(|name| directory_name.eq_ignore_ascii_case(name))
                && entry
                    .metadata()
                    .is_ok_and(|meta| meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
            {
                collect_files(&path, true, files);
            }
        } else if kind.is_file()
            && (has_extension(&path, "lnk") || has_extension(&path, "url"))
            && let Ok(meta) = entry.metadata()
            && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
        {
            files.push(ShortcutFile {
                path,
                modified: meta.last_write_time(),
                created: meta.creation_time(),
                size: meta.file_size(),
            });
        }
    }
}

pub(super) fn read_shortcuts(files: &[ShortcutFile]) -> Vec<IndexedApp> {
    let mut seen = HashSet::new();
    files
        .iter()
        .filter_map(|file| {
            let path = &file.path;
            let name = shortcut_name(path)?;
            let lower_name = name.to_lowercase();
            if lower_name.starts_with("uninstall")
                || lower_name.starts_with("卸载")
                || lower_name.ends_with("卸载")
                || [
                    "website",
                    "网站",
                    "帮助",
                    "help",
                    "readme",
                    "read me",
                    "文档",
                    "manual",
                    "license",
                    "documentation",
                ]
                .iter()
                .any(|word| lower_name.contains(word))
            {
                return None;
            }

            let destination = if has_extension(path, "lnk") {
                indexed_shortcut_target(path)?
            } else {
                path.clone()
            };
            let (app, identity) = if has_extension(&destination, "url") {
                let uri = internet_shortcut_url(&destination)?;
                let parsed = url::Url::parse(&uri).ok()?;
                if matches!(parsed.scheme(), "http" | "https") {
                    return None;
                }
                let identity = uri.to_lowercase();
                let target = SearchTarget::AppProtocol {
                    shortcut: path.clone(),
                    uri,
                };
                (IndexedApp::entry(name, target, false, &[]), identity)
            } else {
                let identity = destination
                    .to_string_lossy()
                    .replace('/', "\\")
                    .to_lowercase();
                (IndexedApp::new(name, path.clone()), identity)
            };
            seen.insert((app.search_name.clone(), identity))
                .then_some(app)
        })
        .collect()
}

fn shortcut_name(path: &Path) -> Option<String> {
    let filename = || Some(path.file_stem()?.to_string_lossy().into_owned());
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let item: windows::core::Result<IShellItem> =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) };
    let Some(name) = item
        .ok()
        .and_then(|item| display_name(&item, SIGDN_NORMALDISPLAY))
    else {
        return filename();
    };
    let display_path = Path::new(&name);
    let name = match (display_path.extension(), path.extension()) {
        (Some(display), Some(actual)) if display.eq_ignore_ascii_case(actual) => {
            display_path.file_stem()?.to_string_lossy().into_owned()
        }
        _ => name,
    };
    if name.trim().is_empty() {
        filename()
    } else {
        Some(name)
    }
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
}
