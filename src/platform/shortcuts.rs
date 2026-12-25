use std::{fmt, io, str::FromStr};

mod recorder;
pub use recorder::ShortcutRecorder;

use windows_sys::Win32::{
    Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HWND},
    UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
        VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_INSERT, VK_LEFT,
        VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
    },
};

const NAMED_KEYS: &[(&str, u16)] = &[
    ("Space", VK_SPACE),
    ("Tab", VK_TAB),
    ("Escape", VK_ESCAPE),
    ("Enter", VK_RETURN),
    ("Backspace", VK_BACK),
    ("Insert", VK_INSERT),
    ("Delete", VK_DELETE),
    ("Home", VK_HOME),
    ("End", VK_END),
    ("PageUp", VK_PRIOR),
    ("PageDown", VK_NEXT),
    ("Up", VK_UP),
    ("Down", VK_DOWN),
    ("Left", VK_LEFT),
    ("Right", VK_RIGHT),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShortcutAction {
    Toggle,
    Ink,
}

impl ShortcutAction {
    pub const ALL: [Self; 2] = [Self::Toggle, Self::Ink];

    pub fn label(self) -> &'static str {
        match self {
            Self::Toggle => "唤起面板",
            Self::Ink => "屏幕画笔",
        }
    }

    pub fn settings_key(self) -> &'static str {
        match self {
            Self::Toggle => "shortcut.toggle",
            Self::Ink => "shortcut.ink",
        }
    }

    pub fn default_shortcut(self) -> Shortcut {
        let (modifiers, key) = match self {
            Self::Toggle => (MOD_ALT, b'X'),
            Self::Ink => (MOD_ALT | MOD_SHIFT, b'D'),
        };
        Shortcut {
            modifiers,
            key: key.into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shortcut {
    modifiers: u32,
    key: u16,
}

const MODIFIERS: &[(&str, u32)] = &[
    ("Ctrl", MOD_CONTROL),
    ("Alt", MOD_ALT),
    ("Shift", MOD_SHIFT),
    ("Win", MOD_WIN),
];

impl FromStr for Shortcut {
    type Err = &'static str;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let mut parts = input.split('+').map(str::trim);
        let key = parts
            .next_back()
            .and_then(parse_key)
            .ok_or("请输入有效按键，例如字母、数字、F9 或 Space。")?;
        let mut modifiers = 0;
        for part in parts {
            let flag = MODIFIERS
                .iter()
                .find_map(|&(name, flag)| part.eq_ignore_ascii_case(name).then_some(flag))
                .ok_or("修饰键可使用 Ctrl、Alt、Shift 或 Win。")?;
            if modifiers & flag != 0 {
                return Err("每个修饰键只能使用一次。");
            }
            modifiers |= flag;
        }
        if modifiers == 0 {
            return Err("请至少添加一个修饰键。");
        }
        Ok(Self { modifiers, key })
    }
}

fn parse_key(key: &str) -> Option<u16> {
    let key = key.to_ascii_uppercase();
    if let [byte] = key.as_bytes()
        && byte.is_ascii_alphanumeric()
    {
        return Some(u16::from(*byte));
    }
    if let Some(number) = key
        .strip_prefix('F')
        .and_then(|value| value.parse::<u16>().ok())
        && (1..=24).contains(&number)
    {
        return Some(VK_F1 + number - 1);
    }
    NAMED_KEYS
        .iter()
        .find_map(|&(name, code)| key.eq_ignore_ascii_case(name).then_some(code))
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &(name, flag) in MODIFIERS {
            if self.modifiers & flag != 0 {
                write!(f, "{name}+")?;
            }
        }
        if let Some(&(name, _)) = NAMED_KEYS.iter().find(|entry| entry.1 == self.key) {
            f.write_str(name)
        } else if self.key >= VK_F1 {
            write!(f, "F{}", self.key - VK_F1 + 1)
        } else {
            write!(f, "{}", char::from(self.key as u8))
        }
    }
}

struct Registration {
    window: HWND,
    id: i32,
    shortcut: Shortcut,
}

impl Registration {
    fn new(window: HWND, id: i32, shortcut: Shortcut) -> io::Result<Self> {
        if unsafe {
            RegisterHotKey(
                window,
                id,
                shortcut.modifiers | MOD_NOREPEAT,
                shortcut.key.into(),
            )
        } != 0
        {
            return Ok(Self {
                window,
                id,
                shortcut,
            });
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_HOTKEY_ALREADY_REGISTERED as i32) {
            Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("快捷键 {shortcut} 已被占用。"),
            ))
        } else {
            Err(io::Error::other(format!(
                "无法注册快捷键 {shortcut}：{error}"
            )))
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        unsafe { UnregisterHotKey(self.window, self.id) };
    }
}

#[derive(Default)]
pub(super) struct ShortcutBindings([Option<Registration>; ShortcutAction::ALL.len()]);

impl ShortcutBindings {
    #[cfg(test)]
    pub(super) fn active(&self, action: ShortcutAction) -> Option<Shortcut> {
        self.0[action as usize]
            .as_ref()
            .map(|binding| binding.shortcut)
    }

    pub(super) fn rebind(
        &mut self,
        window: HWND,
        action: ShortcutAction,
        shortcut: Shortcut,
        save: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<usize> {
        let slot = &mut self.0[action as usize];
        if let Some(previous) = slot
            && previous.shortcut == shortcut
        {
            save()?;
            return Ok(previous.id as usize);
        }
        let base = 1 + action as i32 * 2;
        let id = if slot.as_ref().is_some_and(|previous| previous.id == base) {
            base + 1
        } else {
            base
        };
        let next = Registration::new(window, id, shortcut)?;
        save()?;
        *slot = Some(next);
        Ok(id as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_normalizes_shortcuts() {
        for (input, canonical) in [
            ("shift + alt + x", "Alt+Shift+X"),
            ("CTRL+F9", "Ctrl+F9"),
            ("Win+space", "Win+Space"),
        ] {
            let shortcut: Shortcut = input.parse().unwrap();
            assert_eq!(shortcut.to_string(), canonical);
            assert_eq!(canonical.parse::<Shortcut>().unwrap(), shortcut);
        }
        for input in ["Alt", "X", "Ctrl+Ctrl+Y", "Ctrl+", "Ctrl+F25"] {
            assert!(input.parse::<Shortcut>().is_err());
        }
    }

    #[test]
    fn windows_conflict_and_failed_save_keep_previous_registration() {
        let mut bindings = ShortcutBindings::default();
        let window = std::ptr::null_mut();
        let action = ShortcutAction::Toggle;
        let first = "Ctrl+Alt+Shift+F23".parse().unwrap();
        let next = "Ctrl+Alt+Shift+F24".parse().unwrap();
        let active = bindings.rebind(window, action, first, || Ok(())).unwrap();
        let external = Registration::new(window, 100, next).unwrap();
        let conflict = bindings.rebind(window, action, next, || panic!("conflict must skip save"));
        assert_eq!(conflict.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        drop(external);
        let failed = bindings.rebind(window, action, next, || Err(io::Error::other("synthetic")));
        assert!(failed.is_err());
        assert_eq!(bindings.active(action), Some(first));
        assert_eq!(
            bindings.rebind(window, action, first, || Ok(())).unwrap(),
            active
        );
        assert!(Registration::new(window, 100, first).is_err());
        assert_ne!(
            bindings.rebind(window, action, next, || Ok(())).unwrap(),
            active
        );
        assert_eq!(bindings.active(action), Some(next));
        assert!(Registration::new(window, 100, first).is_ok());
    }
}
