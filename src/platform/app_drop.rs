use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    rc::Rc,
};

use eframe::egui::{Context, ViewportId};
use windows::{
    Win32::{
        Foundation::{HWND, POINTL},
        System::{
            Com::{CoTaskMemFree, DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL},
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE,
                IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
                ReleaseStgMedium, RevokeDragDrop,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{
            DragQueryFileW, HDROP, IShellItemArray, SHCreateShellItemArrayFromDataObject,
            SIGDN_FILESYSPATH,
        },
    },
    core::{Ref, Result, implement},
};

#[derive(Default)]
pub struct AppDrops {
    pub hovering: bool,
    pub paths: Vec<PathBuf>,
    pub unsupported: usize,
}

pub(super) struct AppDropTarget {
    window: HWND,
    state: Rc<RefCell<AppDrops>>,
}

impl AppDropTarget {
    pub(super) fn register(
        window: windows_sys::Win32::Foundation::HWND,
        ctx: &Context,
    ) -> Result<Self> {
        let window = HWND(window);
        let state = Rc::new(RefCell::new(AppDrops::default()));
        let target: IDropTarget = DropReceiver {
            state: Rc::clone(&state),
            ctx: ctx.clone(),
            supported: Cell::new(false),
        }
        .into();
        unsafe { OleInitialize(None)? };
        if let Err(error) = unsafe { RegisterDragDrop(window, &target) } {
            unsafe { OleUninitialize() };
            return Err(error);
        }
        Ok(Self { window, state })
    }

    pub(super) fn take(&self) -> AppDrops {
        let mut state = self.state.borrow_mut();
        AppDrops {
            hovering: state.hovering,
            paths: std::mem::take(&mut state.paths),
            unsupported: std::mem::take(&mut state.unsupported),
        }
    }
}

impl Drop for AppDropTarget {
    fn drop(&mut self) {
        // Registration and teardown both run on the window's event-loop thread.
        unsafe {
            let _ = RevokeDragDrop(self.window);
            OleUninitialize();
        }
    }
}

#[implement(IDropTarget, Agile = false)]
struct DropReceiver {
    state: Rc<RefCell<AppDrops>>,
    ctx: Context,
    supported: Cell<bool>,
}

impl IDropTarget_Impl for DropReceiver_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let supported = data.as_ref().is_some_and(|data| {
            (unsafe { data.QueryGetData(&file_drop_format()).is_ok() })
                || shell_items(data).is_some()
        });
        self.supported.set(supported);
        self.update_hover(set_effect(effect, supported));
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.update_hover(set_effect(effect, self.supported.get()));
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.supported.set(false);
        self.update_hover(false);
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let mut files = AppDrops::default();
        if let Some(data) = data.as_ref() {
            files = dropped_paths(data);
        }
        let accepted = set_effect(effect, !files.paths.is_empty() || files.unsupported != 0);
        self.supported.set(false);
        let mut state = self.state.borrow_mut();
        state.hovering = false;
        if accepted {
            state.paths.extend(files.paths);
            state.unsupported += files.unsupported;
        }
        drop(state);
        self.ctx.request_repaint_of(ViewportId::ROOT);
        Ok(())
    }
}

impl DropReceiver {
    fn update_hover(&self, hovering: bool) {
        if self.state.borrow().hovering != hovering {
            self.state.borrow_mut().hovering = hovering;
            self.ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
}

fn set_effect(effect: *mut DROPEFFECT, supported: bool) -> bool {
    if let Some(effect) = unsafe { effect.as_mut() } {
        // Pinning is non-destructive. Some Shell sources offer link without copy.
        *effect = if supported && effect.contains(DROPEFFECT_COPY) {
            DROPEFFECT_COPY
        } else if supported && effect.contains(DROPEFFECT_LINK) {
            DROPEFFECT_LINK
        } else {
            DROPEFFECT_NONE
        };
        return *effect != DROPEFFECT_NONE;
    }
    false
}

fn shell_items(data: &IDataObject) -> Option<IShellItemArray> {
    unsafe { SHCreateShellItemArrayFromDataObject(data).ok() }
}

fn dropped_paths(data: &IDataObject) -> AppDrops {
    if let Some(items) = shell_items(data)
        && let Ok(count) = unsafe { items.GetCount() }
        && count > 0
    {
        let paths: Vec<_> = (0..count)
            .filter_map(|index| unsafe {
                let item = items.GetItemAt(index).ok()?;
                let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
                let path = PathBuf::from(OsString::from_wide(name.as_wide()));
                CoTaskMemFree(Some(name.0.cast()));
                Some(path)
            })
            .collect();
        if paths.len() == count as usize {
            return AppDrops {
                paths,
                ..Default::default()
            };
        }
        // Prefer the Shell selection, but recover filesystem paths when the source
        // supplies a more complete HDROP alongside its Shell items.
        let files = file_drop_paths(data);
        if files.len() >= paths.len() && !files.is_empty() {
            return AppDrops {
                unsupported: (count as usize).saturating_sub(files.len()),
                paths: files,
                ..Default::default()
            };
        }
        return AppDrops {
            unsupported: count as usize - paths.len(),
            paths,
            ..Default::default()
        };
    }
    AppDrops {
        paths: file_drop_paths(data),
        ..Default::default()
    }
}

fn file_drop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

fn file_drop_paths(data: &IDataObject) -> Vec<PathBuf> {
    // The data object owns the storage format. Release it via COM even if empty.
    unsafe {
        let Ok(mut medium) = data.GetData(&file_drop_format()) else {
            return Vec::new();
        };
        let paths = if medium.tymed == TYMED_HGLOBAL.0 as u32 && !medium.u.hGlobal.is_invalid() {
            let drop = HDROP(medium.u.hGlobal.0);
            let count = DragQueryFileW(drop, u32::MAX, None);
            (0..count)
                .filter_map(|index| {
                    let length = DragQueryFileW(drop, index, None);
                    let mut buffer = vec![0_u16; length as usize + 1];
                    let read = DragQueryFileW(drop, index, Some(&mut buffer));
                    (read > 0).then(|| PathBuf::from(OsString::from_wide(&buffer[..read as usize])))
                })
                .collect()
        } else {
            Vec::new()
        };
        ReleaseStgMedium(&mut medium);
        paths
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        os::windows::ffi::OsStrExt,
        ptr,
        time::{SystemTime, UNIX_EPOCH},
    };

    use windows::{
        Win32::{
            System::Ole::{DROPEFFECT_MOVE, OleInitialize, OleUninitialize},
            UI::Shell::{IShellFolder, SHBindToParent, SHParseDisplayName},
        },
        core::PCWSTR,
    };

    use super::*;

    #[test]
    fn windows_shell_shortcut_drag_queues_original_file_without_moving_it() {
        unsafe { OleInitialize(None).unwrap() };
        struct OleGuard;
        impl Drop for OleGuard {
            fn drop(&mut self) {
                unsafe { OleUninitialize() }
            }
        }
        let _ole = OleGuard;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("XL Tools 测试快捷方式-{now}.lnk"));
        fs::write(&path, []).unwrap();
        struct Shortcut(PathBuf);
        impl Drop for Shortcut {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
            }
        }
        let shortcut = Shortcut(path);
        let name: Vec<u16> = shortcut.0.as_os_str().encode_wide().chain([0]).collect();
        let data: IDataObject = unsafe {
            let mut full = ptr::null_mut();
            SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut full, 0, None).unwrap();
            let result = (|| -> Result<IDataObject> {
                let mut child = ptr::null_mut();
                let parent: IShellFolder = SHBindToParent(full, Some(&mut child))?;
                parent.GetUIObjectOf(HWND::default(), &[child.cast_const()], None)
            })();
            CoTaskMemFree(Some(full.cast()));
            result.unwrap()
        };
        let state = Rc::new(RefCell::new(AppDrops::default()));
        let target: IDropTarget = DropReceiver {
            state: state.clone(),
            ctx: Context::default(),
            supported: Cell::new(false),
        }
        .into();
        let keys = MODIFIERKEYS_FLAGS::default();
        let point = POINTL::default();
        let mut effect = DROPEFFECT_LINK;
        unsafe { target.DragEnter(&data, keys, point, &mut effect).unwrap() };
        assert_eq!(effect, DROPEFFECT_LINK);
        assert!(state.borrow().hovering);
        unsafe { target.Drop(&data, keys, point, &mut effect).unwrap() };
        assert!(!state.borrow().hovering);
        assert_eq!(state.borrow().paths, [shortcut.0.clone()]);
        assert!(shortcut.0.is_file());

        effect = DROPEFFECT_MOVE;
        unsafe { target.Drop(&data, keys, point, &mut effect).unwrap() };
        assert_eq!(effect, DROPEFFECT_NONE);
        assert_eq!(state.borrow().paths.len(), 1);
    }
}
