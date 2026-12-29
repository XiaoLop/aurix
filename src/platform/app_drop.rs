use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    rc::Rc,
};

use eframe::egui::{Context, Pos2, ViewportId, pos2};
use windows::{
    Win32::{
        Foundation::{HWND, POINT as ShellPoint, POINTL},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, DVASPECT_CONTENT, FORMATETC,
                IDataObject, TYMED_HGLOBAL,
            },
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE,
                IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
                ReleaseStgMedium, RevokeDragDrop,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{
            CLSID_DragDropHelper, DragQueryFileW, HDROP, IDropTargetHelper, IShellItemArray,
            SHCreateShellItemArrayFromDataObject, SIGDN_FILESYSPATH,
        },
    },
    core::{Ref, Result, implement},
};
use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::ScreenToClient};

#[derive(Default)]
pub struct AppDrops {
    pub hovering: bool,
    pub hovered_paths: Rc<[PathBuf]>,
    pub position: Option<Pos2>,
    pub paths: Vec<PathBuf>,
    pub unsupported: usize,
}

#[derive(Default)]
struct DropState {
    drops: AppDrops,
    screen_position: Option<POINTL>,
}

pub(super) struct AppDropTarget {
    window: HWND,
    state: Rc<RefCell<DropState>>,
}

impl AppDropTarget {
    pub(super) fn register(
        window: windows_sys::Win32::Foundation::HWND,
        ctx: &Context,
    ) -> Result<Self> {
        let window = HWND(window);
        let state = Rc::new(RefCell::new(DropState::default()));
        unsafe { OleInitialize(None)? };
        let target: IDropTarget = DropReceiver::new(window, Rc::clone(&state), ctx).into();
        if let Err(error) = unsafe { RegisterDragDrop(window, &target) } {
            drop(target);
            unsafe { OleUninitialize() };
            return Err(error);
        }
        Ok(Self { window, state })
    }

    pub(super) fn peek_hover(&self) -> (bool, Rc<[PathBuf]>, bool) {
        let state = self.state.borrow();
        (
            state.drops.hovering,
            Rc::clone(&state.drops.hovered_paths),
            !state.drops.paths.is_empty() || state.drops.unsupported != 0,
        )
    }

    pub(super) fn take(&self, ctx: &Context) -> AppDrops {
        let mut state = self.state.borrow_mut();
        let point = if state.drops.hovering {
            state.screen_position
        } else {
            state.screen_position.take()
        };
        let position = point.and_then(|point| {
            let mut client = POINT {
                x: point.x,
                y: point.y,
            };
            if unsafe { ScreenToClient(self.window.0, &mut client) } == 0 {
                return None;
            }
            let scale = ctx.pixels_per_point();
            Some(pos2(client.x as f32 / scale, client.y as f32 / scale))
        });
        AppDrops {
            hovering: state.drops.hovering,
            hovered_paths: Rc::clone(&state.drops.hovered_paths),
            position,
            paths: std::mem::take(&mut state.drops.paths),
            unsupported: std::mem::take(&mut state.drops.unsupported),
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
    window: HWND,
    state: Rc<RefCell<DropState>>,
    ctx: Context,
    supported: Cell<bool>,
    image: RefCell<Option<IDropTargetHelper>>,
}

impl IDropTarget_Impl for DropReceiver_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let files = data.as_ref().map(dropped_paths).unwrap_or_default();
        let supported = !files.paths.is_empty()
            || files.unsupported != 0
            || data.as_ref().is_some_and(|data| {
                (unsafe { data.QueryGetData(&file_drop_format()).is_ok() })
                    || shell_items(data).is_some()
            });
        self.supported.set(supported);
        let effect = set_effect(effect, supported);
        let mut state = self.state.borrow_mut();
        state.drops.hovered_paths = files.paths.into();
        state.drops.hovering = effect != DROPEFFECT_NONE;
        state.screen_position = state.drops.hovering.then_some(*point);
        drop(state);
        self.start_image(data.as_ref(), point, effect);
        self.ctx.request_repaint_of(ViewportId::ROOT);
        Ok(())
    }

    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let effect = set_effect(effect, self.supported.get());
        self.update_hover((effect != DROPEFFECT_NONE).then_some(*point));
        // No live RefCell borrow across a potentially reentrant Shell call.
        let image = self.image.borrow().clone();
        if let Some(image) = image {
            let _ = unsafe { image.DragOver(&shell_point(point), effect) };
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.supported.set(false);
        self.state.borrow_mut().drops.hovered_paths = Rc::default();
        self.update_hover(None);
        self.leave_image();
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let mut files = AppDrops::default();
        if let Some(data) = data.as_ref() {
            files = dropped_paths(data);
        }
        let effect = set_effect(effect, !files.paths.is_empty() || files.unsupported != 0);
        self.supported.set(false);
        let mut state = self.state.borrow_mut();
        state.drops.hovering = false;
        state.drops.hovered_paths = Rc::default();
        if effect != DROPEFFECT_NONE {
            state.screen_position = Some(*point);
            state.drops.paths.extend(files.paths);
            state.drops.unsupported += files.unsupported;
        } else {
            state.screen_position = None;
        }
        drop(state);
        if let Some(data) = data.as_ref() {
            if let Some(image) = self.image.take() {
                let _ = unsafe { image.Drop(data, &shell_point(point), effect) };
            }
        } else {
            self.leave_image();
        }
        self.ctx.request_repaint_of(ViewportId::ROOT);
        Ok(())
    }
}

impl DropReceiver {
    fn new(window: HWND, state: Rc<RefCell<DropState>>, ctx: &Context) -> Self {
        Self {
            window,
            state,
            ctx: ctx.clone(),
            supported: Cell::new(false),
            image: RefCell::new(None),
        }
    }

    // Explorer owns the image. Missing images or disabled Shell effects must never
    // prevent pinning. Acquire the helper only for the duration of an OLE drag.
    fn start_image(&self, data: Option<&IDataObject>, point: &POINTL, effect: DROPEFFECT) {
        self.leave_image();
        let Some(data) = data else { return };
        if self.window.is_invalid() {
            return;
        }
        let helper: Result<IDropTargetHelper> =
            unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) };
        if let Ok(image) = helper
            && unsafe { image.DragEnter(self.window, data, &shell_point(point), effect) }.is_ok()
        {
            self.image.replace(Some(image));
        }
    }

    fn leave_image(&self) {
        if let Some(image) = self.image.take() {
            let _ = unsafe { image.DragLeave() };
        }
    }

    fn update_hover(&self, point: Option<POINTL>) {
        let mut state = self.state.borrow_mut();
        if state.screen_position != point || state.drops.hovering != point.is_some() {
            state.screen_position = point;
            state.drops.hovering = point.is_some();
            drop(state);
            self.ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
}

impl Drop for DropReceiver {
    fn drop(&mut self) {
        self.leave_image();
    }
}

// Unlike egui's local insertion position, the Shell expects physical screen pixels.
fn shell_point(point: &POINTL) -> ShellPoint {
    ShellPoint {
        x: point.x,
        y: point.y,
    }
}

fn set_effect(effect: *mut DROPEFFECT, supported: bool) -> DROPEFFECT {
    if let Some(effect) = unsafe { effect.as_mut() } {
        // Pinning is non-destructive. Some Shell sources offer link without copy.
        *effect = if supported && effect.contains(DROPEFFECT_COPY) {
            DROPEFFECT_COPY
        } else if supported && effect.contains(DROPEFFECT_LINK) {
            DROPEFFECT_LINK
        } else {
            DROPEFFECT_NONE
        };
        return *effect;
    }
    DROPEFFECT_NONE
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
    use std::{fs, os::windows::ffi::OsStrExt, ptr};

    use windows::{
        Win32::{
            System::Ole::{DROPEFFECT_MOVE, OleInitialize, OleUninitialize},
            UI::Shell::{IShellFolder, SHBindToParent, SHParseDisplayName},
        },
        core::PCWSTR,
    };

    use super::*;

    struct OleGuard;
    impl Drop for OleGuard {
        fn drop(&mut self) {
            unsafe { OleUninitialize() }
        }
    }

    fn shell_shortcut() -> (OleGuard, tempfile::TempPath, IDataObject) {
        unsafe { OleInitialize(None).unwrap() };
        let ole = OleGuard;
        let shortcut = tempfile::Builder::new()
            .prefix("AURIX 测试快捷方式-")
            .suffix(".lnk")
            .tempfile()
            .unwrap()
            .into_temp_path();
        let name: Vec<u16> = shortcut.as_os_str().encode_wide().chain([0]).collect();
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
        (ole, shortcut, data)
    }

    #[test]
    fn windows_shell_shortcut_drag_queues_original_file_without_moving_it() {
        let (_ole, shortcut, data) = shell_shortcut();
        let state = Rc::new(RefCell::new(DropState::default()));
        // No HWND: Shell imagery is optional, file drops still work.
        let target: IDropTarget =
            DropReceiver::new(HWND::default(), state.clone(), &Context::default()).into();
        let keys = MODIFIERKEYS_FLAGS::default();
        let point = POINTL::default();
        let mut effect = DROPEFFECT_LINK;
        unsafe { target.DragEnter(&data, keys, point, &mut effect).unwrap() };
        assert_eq!(effect, DROPEFFECT_LINK);
        assert!(state.borrow().drops.hovering);
        // The runner's TEMP may use an 8.3 alias that Shell expands on drop.
        let assert_shortcut = |paths: &[PathBuf]| {
            assert_eq!(paths.len(), 1);
            assert_eq!(
                fs::canonicalize(&paths[0]).unwrap(),
                fs::canonicalize(&shortcut).unwrap()
            );
        };
        assert_shortcut(&state.borrow().drops.hovered_paths);
        assert!(state.borrow().drops.paths.is_empty());
        let moved = POINTL { x: -320, y: 481 };
        effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        unsafe { target.DragOver(keys, moved, &mut effect).unwrap() };
        assert_eq!(effect, DROPEFFECT_COPY);
        assert_eq!(state.borrow().screen_position, Some(moved));
        assert_eq!(shell_point(&moved), ShellPoint { x: -320, y: 481 });
        unsafe { target.DragLeave().unwrap() };
        assert!(!state.borrow().drops.hovering);
        assert!(state.borrow().drops.hovered_paths.is_empty());

        unsafe { target.DragEnter(&data, keys, point, &mut effect).unwrap() };
        unsafe { target.Drop(&data, keys, point, &mut effect).unwrap() };
        assert!(!state.borrow().drops.hovering);
        assert!(state.borrow().drops.hovered_paths.is_empty());
        assert_shortcut(&state.borrow().drops.paths);
        assert!(shortcut.is_file());

        effect = DROPEFFECT_MOVE;
        unsafe { target.Drop(&data, keys, point, &mut effect).unwrap() };
        assert_eq!(effect, DROPEFFECT_NONE);
        assert_eq!(state.borrow().drops.paths.len(), 1);
    }

    #[test]
    #[ignore = "requires Windows Shell drag images on a desktop"]
    fn native_drag_image_ends_on_leave_and_drop() {
        use windows::{
            Win32::{
                Foundation::SIZE,
                Graphics::Gdi::{CreateBitmap, DeleteObject},
                UI::Shell::{IDragSourceHelper, SHDRAGIMAGE},
            },
            core::ComObject,
        };
        use windows_sys::{
            Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP},
            core::w,
        };

        let (_ole, shortcut, data) = shell_shortcut();
        struct HiddenWindow(HWND);
        impl Drop for HiddenWindow {
            fn drop(&mut self) {
                unsafe { DestroyWindow(self.0.0) };
            }
        }
        let window = HiddenWindow(HWND(unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                ptr::null(),
                WS_POPUP,
                -32000,
                -32000,
                80,
                160,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        }));
        assert!(!window.0.is_invalid());
        let receiver = ComObject::new(DropReceiver::new(
            window.0,
            Rc::default(),
            &Context::default(),
        ));
        let target: IDropTarget = receiver.to_interface();
        let keys = MODIFIERKEYS_FLAGS::default();
        let point = POINTL {
            x: -31992,
            y: -31992,
        };
        for commit in [false, true] {
            let source: IDragSourceHelper = unsafe {
                CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).unwrap()
            };
            let pixels = [0xff00ff00_u32; 16 * 16];
            let image = SHDRAGIMAGE {
                sizeDragImage: SIZE { cx: 16, cy: 16 },
                hbmpDragImage: unsafe { CreateBitmap(16, 16, 1, 32, Some(pixels.as_ptr().cast())) },
                ..Default::default()
            };
            assert!(!image.hbmpDragImage.is_invalid());
            if let Err(error) = unsafe { source.InitializeFromBitmap(&image, &data) } {
                // The source helper only takes ownership on success.
                let _ = unsafe { DeleteObject(image.hbmpDragImage.into()) };
                panic!("Shell drag image setup: {error}");
            }
            let mut effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
            unsafe { target.DragEnter(&data, keys, point, &mut effect).unwrap() };
            assert_eq!(effect, DROPEFFECT_COPY);
            assert!(receiver.image.borrow().is_some());
            unsafe { target.DragOver(keys, point, &mut effect).unwrap() };
            if commit {
                unsafe { target.Drop(&data, keys, point, &mut effect).unwrap() };
            } else {
                unsafe { target.DragLeave().unwrap() };
            }
            assert!(receiver.image.borrow().is_none());
            assert_eq!(
                receiver.state.borrow().drops.paths.len(),
                usize::from(commit)
            );
            assert!(shortcut.is_file());
        }
    }
}
