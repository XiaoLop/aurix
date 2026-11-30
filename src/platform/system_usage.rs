use std::{
    mem::size_of,
    ptr,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    System::{
        Performance::{
            PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
            PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
            PdhGetFormattedCounterValue, PdhOpenQueryW,
        },
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    },
};

pub const USAGE_SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Default)]
pub struct UsageSnapshot {
    pub cpu: Option<f32>,
    pub memory: Option<f32>,
}

pub struct UsageMonitor {
    latest: Arc<Mutex<UsageSnapshot>>,
    // Dropping the sender wakes the worker so it can release its Windows counter.
    _stop: mpsc::Sender<()>,
}

impl Default for UsageMonitor {
    fn default() -> Self {
        let latest = Arc::new(Mutex::new(UsageSnapshot::default()));
        let worker_latest = Arc::clone(&latest);
        let (stop, stopped) = mpsc::channel();

        let worker = thread::Builder::new()
            .name("system-usage".into())
            .spawn(move || {
                let mut cpu_counter: Option<CpuUsageCounter> = None;
                loop {
                    let started = Instant::now();
                    let memory = memory_usage_percent();
                    let cpu = if let Some(counter) = &cpu_counter {
                        counter.usage_percent()
                    } else {
                        cpu_counter = CpuUsageCounter::new();
                        None
                    };
                    *worker_latest.lock().unwrap() = UsageSnapshot { cpu, memory };

                    let wait = USAGE_SAMPLE_INTERVAL.saturating_sub(started.elapsed());
                    if stopped.recv_timeout(wait) != Err(mpsc::RecvTimeoutError::Timeout) {
                        break;
                    }
                }
            });
        if let Err(error) = worker {
            eprintln!("Could not start system usage sampling: {error}");
        }
        Self {
            latest,
            _stop: stop,
        }
    }
}

impl UsageMonitor {
    pub fn latest(&self) -> UsageSnapshot {
        *self.latest.lock().unwrap()
    }
}

struct CpuUsageCounter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl CpuUsageCounter {
    fn new() -> Option<Self> {
        let mut reader = Self {
            query: ptr::null_mut(),
            counter: ptr::null_mut(),
        };
        let path: Vec<u16> = r"\Processor Information(_Total)\% Processor Time"
            .encode_utf16()
            .chain([0])
            .collect();

        // Collect the first sample so the next reading can compute usage over an interval.
        unsafe {
            if PdhOpenQueryW(ptr::null(), 0, &mut reader.query) != ERROR_SUCCESS
                || PdhAddEnglishCounterW(reader.query, path.as_ptr(), 0, &mut reader.counter)
                    != ERROR_SUCCESS
                || PdhCollectQueryData(reader.query) != ERROR_SUCCESS
            {
                return None;
            }
        }
        Some(reader)
    }

    fn usage_percent(&self) -> Option<f32> {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        unsafe {
            if PdhCollectQueryData(self.query) != ERROR_SUCCESS
                || PdhGetFormattedCounterValue(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    ptr::null_mut(),
                    &mut value,
                ) != ERROR_SUCCESS
                || !matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA)
            {
                return None;
            }
            let percent = value.Anonymous.doubleValue;
            percent
                .is_finite()
                .then(|| percent.clamp(0.0, 100.0) as f32)
        }
    }
}

impl Drop for CpuUsageCounter {
    fn drop(&mut self) {
        if !self.query.is_null() {
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

fn memory_usage_percent() -> Option<f32> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status.dwMemoryLoad as f32)
}
