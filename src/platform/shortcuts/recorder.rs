use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use eframe::egui;
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetFocus, GetKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    },
    WindowsAndMessaging::{MSG, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP},
};

use super::*;

#[derive(Clone, Default)]
pub struct ShortcutRecorder(Rc<RefCell<Option<Recording>>>);

struct Recording {
    window: HWND,
    ctx: egui::Context,
    viewport: egui::ViewportId,
    action: ShortcutAction,
    chord: Chord,
}

#[derive(Default)]
struct Chord {
    modifiers: u32,
    pending: Option<Shortcut>,
    error: Option<&'static str>,
    complete: bool,
}

impl Chord {
    fn update(&mut self, key: u16, down: bool, modifiers: u32) {
        self.modifiers = modifiers;
        if let Some(shortcut) = self.pending {
            if !down && key == shortcut.key {
                self.complete = true;
            }
            return;
        }
        if !down || matches!(key, VK_CONTROL | VK_MENU | VK_SHIFT | VK_LWIN | VK_RWIN) {
            return;
        }
        if modifiers == 0 {
            self.error = Some("请同时按住 Ctrl、Alt、Shift 或 Win。");
        } else if (0x30..=0x39).contains(&key)
            || (0x41..=0x5a).contains(&key)
            || (VK_F1..=VK_F1 + 23).contains(&key)
            || NAMED_KEYS.iter().any(|&(_, code)| key == code)
        {
            self.pending = Some(Shortcut { key, modifiers });
            self.error = None;
        } else {
            self.error = Some("不支持此按键，请尝试字母、数字或功能键。");
        }
    }

    fn preview(&self) -> String {
        self.pending.map(|s| s.to_string()).unwrap_or_else(|| {
            MODIFIERS
                .iter()
                .filter_map(|&(name, flag)| (self.modifiers & flag != 0).then_some(name))
                .collect::<Vec<_>>()
                .join("+")
        })
    }
}

impl ShortcutRecorder {
    pub fn start(&self, ctx: &egui::Context, action: ShortcutAction, window: HWND) {
        *self.0.borrow_mut() = Some(Recording {
            window,
            ctx: ctx.clone(),
            viewport: ctx.viewport_id(),
            action,
            chord: Chord::default(),
        });
        ctx.request_repaint();
    }

    pub fn cancel(&self) {
        self.0.borrow_mut().take();
    }

    pub fn preview(&self, action: ShortcutAction) -> Option<(String, Option<&'static str>)> {
        self.0
            .borrow()
            .as_ref()
            .filter(|r| r.action == action)
            .map(|r| (r.chord.preview(), r.chord.error))
    }

    pub fn take_completed(&self) -> Option<(ShortcutAction, Shortcut)> {
        let mut state = self.0.borrow_mut();
        let r = state.as_ref()?;
        if !r.chord.complete {
            return None;
        }
        let result = (r.action, r.chord.pending?);
        state.take();
        Some(result)
    }

    // Use the existing event loop so Tab, Ctrl+V and Alt combinations don't reach widgets.
    pub(in crate::platform) fn handle(&self, msg: &MSG, ids: &[Cell<Option<usize>>]) -> bool {
        let down = match msg.message {
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_HOTKEY => true,
            WM_KEYUP | WM_SYSKEYUP => false,
            _ => return false,
        };
        let mut state = self.0.borrow_mut();
        let Some(r) = state.as_mut() else {
            return false;
        };
        if r.window.is_null() || unsafe { GetFocus() } != r.window {
            state.take();
            return false;
        }
        let (key, modifiers) = if msg.message == WM_HOTKEY {
            // Windows may replace keydown with WM_HOTKEY for our existing bindings.
            if !ids.iter().any(|id| id.get() == Some(msg.wParam)) {
                return false;
            }
            let mask = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN;
            ((msg.lParam >> 16) as u16, msg.lParam as u32 & mask)
        } else {
            if msg.hwnd != r.window {
                return false;
            }
            if down && msg.lParam & (1 << 30) != 0 {
                return true;
            }
            let held = |vk: u16| unsafe { GetKeyState(vk.into()) < 0 };
            let mut flags = 0;
            if held(VK_CONTROL) {
                flags |= MOD_CONTROL;
            }
            if held(VK_MENU) {
                flags |= MOD_ALT;
            }
            if held(VK_SHIFT) {
                flags |= MOD_SHIFT;
            }
            if held(VK_LWIN) || held(VK_RWIN) {
                flags |= MOD_WIN;
            }
            (msg.wParam as u16, flags)
        };
        Self::input(&mut state, key, down, modifiers);
        true
    }

    fn input(state: &mut Option<Recording>, key: u16, down: bool, modifiers: u32) {
        let Some(r) = state.as_mut() else { return };
        r.ctx.request_repaint_of(r.viewport);
        if key == VK_ESCAPE && down {
            state.take();
        } else {
            r.chord.update(key, down, modifiers);
        }
    }

    #[cfg(test)]
    pub fn simulate(&self, key: u16, down: bool, modifiers: u32) {
        Self::input(&mut self.0.borrow_mut(), key, down, modifiers);
    }
}
