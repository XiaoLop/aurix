//! One short-lived host process per WebView. Never send plugin paths or credentials.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::Instant,
};
#[derive(Serialize, Deserialize)]
struct Start {
    title: String,
    width: u32,
    height: u32,
    resizable: bool,
    origin: String,
    init: Value,
    files: Vec<(String, usize)>,
}
pub(super) fn emit(line: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "\nAURIX:{line}");
    let _ = out.flush();
}
fn host() -> io::Result<()> {
    let mut input = BufReader::new(io::stdin());
    let mut header = String::new();
    input.by_ref().take(1024 * 1024).read_line(&mut header)?;
    let start: Start = serde_json::from_str(&header)?;
    let token = start.init["session"].as_str().unwrap_or_default();
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut assets = HashMap::new();
    let mut remaining = 16usize * 1024 * 1024;
    for (path, len) in start.files {
        remaining = remaining
            .checked_sub(len)
            .ok_or(io::ErrorKind::InvalidData)?;
        let mut data = vec![0; len];
        input.read_exact(&mut data)?;
        assets.insert(path, data);
    }
    let (tx, outgoing) = mpsc::sync_channel(64);
    let (incoming, rx) = mpsc::sync_channel::<Request>(16);
    let stop = Arc::new(AtomicBool::new(false));
    let closed = stop.clone();
    thread::spawn(move || {
        for line in input.lines().map_while(Result::ok) {
            let Ok(value) = serde_json::from_str(&line) else {
                break;
            };
            if tx.try_send(value).is_err() {
                break;
            }
        }
        closed.store(true, Ordering::Release);
    });
    thread::spawn(move || {
        for req in rx {
            emit(&serde_json::to_string(&req).unwrap());
        }
    });
    let window = Window {
        title: start.title,
        width: start.width,
        height: start.height,
        resizable: start.resizable,
        origin: start.origin,
        init: start.init,
        assets: Arc::new(assets),
        incoming,
        outgoing,
        stop,
        ctx: Context::default(),
    };
    browser::run(&window).map_err(|e| io::Error::other(e.to_string()))
}
pub(crate) fn child() -> ! {
    if let Err(error) = host() {
        emit(&format!("error:{error}"));
        std::process::exit(1)
    }
    std::process::exit(0)
}
#[test]
fn window_child() {
    if std::env::var_os("AURIX_WINDOW_CHILD").is_some() {
        child()
    }
}

pub(super) fn run(win: &Window) -> io::Result<()> {
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
    browser::recover()?;
    // The job and all its handles must be gone before removing the browser data.
    let _profile = browser::profile(win).map_err(|e| io::Error::other(e.to_string()))?;
    let mut cmd = Command::new(std::env::current_exe()?);
    #[cfg(test)]
    cmd.args([
        "--exact",
        "plugins::webview::process::window_child",
        "--nocapture",
    ])
    .env("AURIX_WINDOW_CHILD", "1");
    #[cfg(not(test))]
    cmd.arg("--aurix-webview");
    let job = python::ProcessJob::create()?;
    let mut child = cmd
        .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Err(e) = job
        .assign(&child)
        .and_then(|_| python::resume_initial_thread(&child))
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    let _panel = crate::platform::outside_click::WebPanel::register(child.id());
    let mut writer = child.stdin.take().unwrap();
    let reader = BufReader::new(child.stdout.take().unwrap());
    let incoming = win.incoming.clone();
    let ctx = win.ctx.clone();
    let stop = win.stop.clone();
    let read = thread::spawn(move || {
        for line in reader.lines().map_while(Result::ok) {
            let Some(raw) = line.strip_prefix("AURIX:") else {
                continue;
            };
            if raw == "closing" {
                stop.store(true, Ordering::Release);
                ctx.request_repaint();
                continue;
            }
            if let Some(error) = raw.strip_prefix("error:") {
                return Err(io::Error::other(error.to_owned()));
            }
            #[cfg(test)]
            if raw.starts_with("\"c2-test:") {
                super::tests::record(raw);
                continue;
            }
            if let Ok(req) = serde_json::from_str(raw) {
                if incoming.try_send(req).is_err() {
                    stop.store(true, Ordering::Release);
                    break;
                }
                ctx.request_repaint();
            }
        }
        Ok(())
    });
    let header = Start {
        title: win.title.clone(),
        width: win.width,
        height: win.height,
        resizable: win.resizable,
        origin: win.origin.clone(),
        init: win.init.clone(),
        files: win
            .assets
            .iter()
            .map(|(k, v)| (k.clone(), v.len()))
            .collect(),
    };
    writeln!(writer, "{}", serde_json::to_string(&header)?)?;
    for (path, _) in header.files {
        writer.write_all(&win.assets[&path])?;
    }
    while !win.stop.load(Ordering::Acquire) && child.try_wait()?.is_none() {
        match win.outgoing.recv_timeout(Duration::from_millis(25)) {
            Ok(value) => {
                if writeln!(writer, "{value}").is_err() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            Err(_) => break,
        }
    }
    drop(writer);
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait()?.is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    drop(job);
    let status = child.wait()?;
    read.join()
        .map_err(|_| io::Error::other("WebView pipe"))??;
    if !status.success() {
        return Err(io::Error::other(status.to_string()));
    }
    Ok(())
}
