mod store;

use std::{
    io,
    path::PathBuf,
    ptr,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};

use arboard::SetExtWindows;
use eframe::egui::{Context, ViewportId};
use image::RgbaImage;
use windows_sys::{
    Win32::{
        Foundation::HWND,
        System::{
            DataExchange::{
                AddClipboardFormatListener, CloseClipboard, GetClipboardData, GetClipboardOwner,
                GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
                RegisterClipboardFormatW, RemoveClipboardFormatListener,
            },
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        },
    },
    w,
};

use super::foreground::WindowTarget;
use store::{Payload, Settings, Store};

pub(crate) struct HistoryEntry {
    pub id: i64,
    pub title: String,
    pub source: String,
    pub thumbnail: Option<RgbaImage>,
    search: String,
}

impl HistoryEntry {
    pub fn matches(&self, query: &str) -> bool {
        self.search.contains(query)
    }
}

pub(crate) enum HistoryEvent {
    Restored(Result<u32, String>),
    Unavailable(String),
}

enum Job {
    ClipboardChanged(u32),
    Restore(i64),
    Stop,
}

#[derive(Clone)]
pub(super) struct ClipboardUpdates(Sender<Job>);

impl ClipboardUpdates {
    pub(super) fn changed(&self) {
        let _ = self.0.send(Job::ClipboardChanged(sequence()));
    }
}

pub(crate) struct ClipboardHistory {
    window: HWND,
    jobs: Sender<Job>,
    events: Receiver<HistoryEvent>,
    snapshot: Arc<Mutex<Option<Vec<HistoryEntry>>>>,
}

impl ClipboardHistory {
    pub(super) fn start(
        window: HWND,
        dir: PathBuf,
        ctx: Context,
    ) -> io::Result<(Self, ClipboardUpdates)> {
        let (jobs, requests) = mpsc::channel();
        let (send, events) = mpsc::channel();
        if unsafe { AddClipboardFormatListener(window) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let updates = ClipboardUpdates(jobs.clone());
        let snapshot = Arc::new(Mutex::new(None));
        let worker_snapshot = Arc::clone(&snapshot);
        let history = Self {
            window,
            jobs,
            events,
            snapshot,
        };
        thread::Builder::new()
            .name("aurix-clipboard-history".into())
            .spawn(move || {
                let notify = |event| {
                    if send.send(event).is_ok() {
                        ctx.request_repaint_of(ViewportId::ROOT);
                    }
                };
                let publish = |entries| {
                    *worker_snapshot.lock().unwrap() = Some(entries);
                    ctx.request_repaint_of(ViewportId::ROOT);
                };
                run(dir, requests, notify, publish);
            })?;
        Ok((history, updates))
    }

    pub fn events(&self) -> impl Iterator<Item = HistoryEvent> + '_ {
        self.events.try_iter()
    }

    pub fn take_snapshot(&self) -> Option<Vec<HistoryEntry>> {
        self.snapshot.lock().unwrap().take()
    }

    pub fn restore(&self, id: i64) -> Result<(), String> {
        self.jobs
            .send(Job::Restore(id))
            .map_err(|_| "剪贴板历史不可用。".into())
    }
}

impl Drop for ClipboardHistory {
    fn drop(&mut self) {
        unsafe { RemoveClipboardFormatListener(self.window) };
        let _ = self.jobs.send(Job::Stop);
    }
}

pub(crate) fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn run(
    dir: PathBuf,
    requests: Receiver<Job>,
    notify: impl Fn(HistoryEvent),
    snapshot: impl Fn(Vec<HistoryEntry>),
) {
    let mut store = match Store::open(&dir) {
        Ok(store) => store,
        Err(error) => {
            notify(HistoryEvent::Unavailable(format!(
                "无法打开剪贴板历史：{error}"
            )));
            return;
        }
    };
    let publish = |store: &Store| match store.entries() {
        Ok(entries) => snapshot(entries),
        Err(error) => notify(HistoryEvent::Unavailable(format!(
            "无法读取剪贴板历史：{error}"
        ))),
    };
    publish(&store);
    let formats = PrivacyFormats::register();
    let mut last_sequence = 0;
    for job in requests {
        match job {
            Job::ClipboardChanged(expected) if expected != last_sequence => {
                last_sequence = expected;
                if let Some((source, payload)) = read(expected, &store.settings, &formats) {
                    match store.record(&source, payload) {
                        Ok(true) => publish(&store),
                        Ok(false) => {}
                        Err(error) => notify(HistoryEvent::Unavailable(format!(
                            "无法保存剪贴板历史：{error}"
                        ))),
                    }
                }
            }
            Job::ClipboardChanged(_) => {}
            Job::Restore(id) => {
                let result = store.payload(id).and_then(write);
                if let Ok(restored) = result {
                    last_sequence = restored;
                }
                notify(HistoryEvent::Restored(result));
            }
            Job::Stop => break,
        }
    }
}

struct PrivacyFormats {
    exclude: u32,
    include: u32,
}

impl PrivacyFormats {
    fn register() -> Self {
        unsafe {
            Self {
                exclude: RegisterClipboardFormatW(w!(
                    "ExcludeClipboardContentFromMonitorProcessing"
                )),
                include: RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")),
            }
        }
    }

    fn allowed(&self, expected: u32) -> bool {
        if self.exclude == 0 || self.include == 0 {
            return false;
        }
        for _ in 0..5 {
            if sequence() != expected {
                return false;
            }
            if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
                let allowed = unsafe { IsClipboardFormatAvailable(self.exclude) == 0 }
                    && self.explicitly_allowed();
                unsafe { CloseClipboard() };
                return allowed;
            }
            thread::sleep(Duration::from_millis(5));
        }
        false
    }

    fn explicitly_allowed(&self) -> bool {
        unsafe {
            if IsClipboardFormatAvailable(self.include) == 0 {
                return true;
            }
            let data = GetClipboardData(self.include);
            if data.is_null() || GlobalSize(data) < size_of::<u32>() {
                return false;
            }
            let value = GlobalLock(data).cast::<u32>();
            if value.is_null() {
                return false;
            }
            let allowed = value.read_unaligned() == 1;
            GlobalUnlock(data);
            allowed
        }
    }
}

fn read(
    expected: u32,
    settings: &Settings,
    formats: &PrivacyFormats,
) -> Option<(PathBuf, Payload)> {
    if expected == 0 || sequence() != expected || settings.limit == 0 {
        return None;
    }
    // A foreground window can differ from the owner when other apps write in the background.
    let source = WindowTarget::from_handle(unsafe { GetClipboardOwner() })?.executable()?;
    if !settings.allows(&source) || !formats.allowed(expected) || sequence() != expected {
        return None;
    }
    let mut clipboard = arboard::Clipboard::new().ok()?;
    let payload = match clipboard.get_text() {
        Ok(text) if !text.trim().is_empty() => Payload::Text(text),
        Ok(_) | Err(arboard::Error::ContentNotAvailable) => {
            let raw = clipboard.get_image().ok()?;
            let (width, height) = (
                u32::try_from(raw.width).ok()?,
                u32::try_from(raw.height).ok()?,
            );
            Payload::Image(RgbaImage::from_raw(width, height, raw.bytes.into_owned())?)
        }
        Err(_) => return None,
    };
    // Never pair content from a later copy with the identity checked above.
    (sequence() == expected).then_some((source, payload))
}

fn write(payload: Payload) -> Result<u32, String> {
    let result = arboard::Clipboard::new().and_then(|mut clipboard| match payload {
        Payload::Text(text) => clipboard.set().exclude_from_history().text(text),
        Payload::Image(image) => clipboard.set_image(arboard::ImageData {
            width: image.width() as usize,
            height: image.height() as usize,
            bytes: image.into_raw().into(),
        }),
    });
    result
        .map(|()| sequence())
        .map_err(|error| format!("无法写入剪贴板：{error}"))
}
