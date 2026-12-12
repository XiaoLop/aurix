use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
    sync::Arc,
    thread::{self, JoinHandle},
};

use windows_sys::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, WAIT_OBJECT_0},
        System::Threading::{
            CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForMultipleObjects,
        },
        UI::WindowsAndMessaging::{PostMessageW, WM_APP},
    },
    w,
};

pub(super) const ACTIVATE_MESSAGE: u32 = WM_APP + 3;

pub struct SingleInstance {
    _mutex: OwnedHandle,
    activation: Arc<OwnedHandle>,
}

impl SingleInstance {
    pub fn acquire(activate_existing: bool) -> io::Result<Option<Self>> {
        Self::acquire_named(
            w!("Local\\AURIX_SingleInstance"),
            w!("Local\\AURIX_Activate"),
            activate_existing,
        )
    }

    fn acquire_named(
        mutex_name: *const u16,
        event_name: *const u16,
        activate_existing: bool,
    ) -> io::Result<Option<Self>> {
        // Keep the event alive before publishing the mutex so activation works during startup.
        let activation = event(event_name)?;
        let mutex = unsafe { CreateMutexW(ptr::null(), 0, mutex_name) };
        let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let mutex = owned(mutex)?;
        if existed {
            if activate_existing {
                signal(&activation)?;
            }
            return Ok(None);
        }
        Ok(Some(Self {
            _mutex: mutex,
            activation: Arc::new(activation),
        }))
    }

    pub(super) fn listen(&self, window: HWND) -> io::Result<ActivationListener> {
        let window = window as usize;
        self.listen_with(move || {
            unsafe { PostMessageW(window as HWND, ACTIVATE_MESSAGE, 0, 0) };
        })
    }

    fn listen_with(
        &self,
        mut activate: impl FnMut() + Send + 'static,
    ) -> io::Result<ActivationListener> {
        let stop = Arc::new(event(ptr::null())?);
        let thread_stop = Arc::clone(&stop);
        let activation = Arc::clone(&self.activation);
        let thread = thread::Builder::new()
            .name("aurix-activation".into())
            .spawn(move || {
                let events = [thread_stop.as_raw_handle(), activation.as_raw_handle()];
                while unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, INFINITE) }
                    == WAIT_OBJECT_0 + 1
                {
                    activate();
                }
            })?;
        Ok(ActivationListener {
            stop,
            thread: Some(thread),
        })
    }
}

pub(super) struct ActivationListener {
    stop: Arc<OwnedHandle>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for ActivationListener {
    fn drop(&mut self) {
        let _ = signal(&self.stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn event(name: *const u16) -> io::Result<OwnedHandle> {
    owned(unsafe { CreateEventW(ptr::null(), 0, 0, name) })
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }
}

fn signal(event: &OwnedHandle) -> io::Result<()> {
    if unsafe { SetEvent(event.as_raw_handle()) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};
    use windows_sys::Win32::{Foundation::WAIT_TIMEOUT, System::Threading::WaitForSingleObject};

    #[test]
    fn repeat_activation_is_delivered_even_before_listener_and_guard_releases() {
        let name = |suffix| {
            format!("Local\\AURIX_TEST_{}_{suffix}", std::process::id())
                .encode_utf16()
                .chain([0])
                .collect::<Vec<_>>()
        };
        let mutex = name("mutex");
        let event = name("event");
        let acquire = |activate| {
            SingleInstance::acquire_named(mutex.as_ptr(), event.as_ptr(), activate).unwrap()
        };
        let first = acquire(false).unwrap();
        assert!(acquire(false).is_none());
        assert_eq!(
            unsafe { WaitForSingleObject(first.activation.as_raw_handle(), 0) },
            WAIT_TIMEOUT
        );
        assert!(acquire(true).is_none());
        let (send, receive) = mpsc::channel();
        let listener = first.listen_with(move || send.send(()).unwrap()).unwrap();
        receive.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(acquire(true).is_none());
        receive.recv_timeout(Duration::from_secs(2)).unwrap();
        drop(listener);
        drop(first);
        assert!(acquire(true).is_some());
    }
}
