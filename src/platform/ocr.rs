use std::{
    env,
    io::{self, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

use image::{ExtendedColorType, ImageEncoder, RgbaImage, codecs::png::PngEncoder};
use windows_sys::Win32::{Foundation::HWND, System::Threading::CREATE_NO_WINDOW};

use super::wake_launcher;

pub(crate) struct Ocr(Receiver<Result<String, String>>);

impl Ocr {
    pub(super) fn start(
        window: HWND,
        ctx: eframe::egui::Context,
        image: Arc<RgbaImage>,
    ) -> io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        // The handle is only used to post a wake-up to the UI thread.
        let window = window as usize;
        thread::Builder::new()
            .name("screenshot-ocr".into())
            .spawn(move || {
                let result =
                    runtime_directory().and_then(|directory| recognize(&directory, &image));
                if sender.send(result).is_ok() {
                    wake_launcher(window as HWND, &ctx);
                }
            })?;
        Ok(Self(receiver))
    }

    pub(crate) fn result(&self) -> Option<Result<String, String>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("文字识别已中断。".into())),
        }
    }
}

fn runtime_directory() -> Result<PathBuf, String> {
    if cfg!(feature = "packaged") {
        let directory = crate::plugins::resource_root()
            .map_err(|error| format!("无法定位 OCR 安装目录：{error}"))?
            .join("ocr");
        if has_runtime(&directory) {
            return Ok(directory);
        }
        return Err("安装目录缺少 OCR 引擎或中英文语言模型。请重新安装 AURIX。".into());
    }

    if let Some(directory) =
        env::var_os("AURIX_TESSERACT_DIR").or_else(|| env::var_os("XL_TOOLS_TESSERACT_DIR"))
    {
        let directory = PathBuf::from(directory);
        if directory.is_absolute() && has_runtime(&directory) {
            return Ok(directory);
        }
        return Err(
            "AURIX_TESSERACT_DIR 必须指向包含 tesseract.exe 和两个语言模型的绝对路径。".into(),
        );
    }

    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .chain(env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("Programs/Tesseract-OCR")))
        .chain(env::var_os("ProgramFiles").map(|dir| PathBuf::from(dir).join("Tesseract-OCR")))
        .find(|directory| directory.is_absolute() && has_runtime(directory))
        .ok_or_else(|| "找不到 Tesseract。请安装 Tesseract 5 及 chi_sim、eng 语言模型，或配置 AURIX_TESSERACT_DIR。".into())
}

fn has_runtime(directory: &Path) -> bool {
    directory.join("tesseract.exe").is_file()
        && directory.join("tessdata/chi_sim.traineddata").is_file()
        && directory.join("tessdata/eng.traineddata").is_file()
}

fn recognize(directory: &Path, image: &RgbaImage) -> Result<String, String> {
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(|error| format!("无法编码截图：{error}"))?;

    // Relative model paths also work when the install directory contains non-ASCII characters.
    let mut child = Command::new(directory.join("tesseract.exe"))
        .current_dir(directory)
        .args([
            "stdin",
            "stdout",
            "--tessdata-dir",
            "tessdata",
            "-l",
            "chi_sim+eng",
        ])
        .env_remove("TESSDATA_PREFIX")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("无法启动 Tesseract：{error}"))?;

    let mut input = child.stdin.take().expect("Tesseract stdin was piped");
    let (output, written) = thread::scope(|scope| {
        let writer = scope.spawn(move || input.write_all(&png));
        (
            child.wait_with_output(),
            writer.join().expect("PNG input writer panicked"),
        )
    });
    let output = output.map_err(|error| format!("无法读取文字识别结果：{error}"))?;
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() || diagnostics.contains("Failed loading language") {
        return Err(format!(
            "文字识别失败（{}）\n{}",
            output.status,
            diagnostics.trim()
        ));
    }
    written.map_err(|error| format!("无法将截图交给 Tesseract：{error}"))?;
    let text =
        String::from_utf8(output.stdout).map_err(|error| format!("识别结果编码无效：{error}"))?;
    if text.trim().is_empty() {
        return Err("选区内未识别到文字。".into());
    }
    Ok(text.trim_end().to_owned())
}
