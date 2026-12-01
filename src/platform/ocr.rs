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

use eframe::egui::{Context, ViewportId};
use image::{ExtendedColorType, ImageEncoder, RgbaImage, codecs::png::PngEncoder};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub(crate) struct Ocr(Receiver<Result<Recognition, String>>);

pub(crate) struct Recognition {
    pub languages: Vec<String>,
    pub selected: String,
    pub text: Result<String, String>,
}

impl Ocr {
    pub(crate) fn start(
        ctx: &Context,
        viewport: ViewportId,
        image: Arc<RgbaImage>,
        language: Option<String>,
    ) -> io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("screenshot-ocr".into())
            .spawn(move || {
                let result = runtime_directory().and_then(|directory| {
                    recognize_with_languages(&directory, &image, language.as_deref())
                });
                if sender.send(result).is_ok() {
                    ctx.request_repaint_of(viewport);
                }
            })?;
        Ok(Self(receiver))
    }

    pub(crate) fn result(&self) -> Option<Result<Recognition, String>> {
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
        return Err("安装目录缺少 OCR 引擎或 tessdata 目录。请重新安装 AURIX。".into());
    }

    if let Some(directory) =
        env::var_os("AURIX_TESSERACT_DIR").or_else(|| env::var_os("XL_TOOLS_TESSERACT_DIR"))
    {
        let directory = PathBuf::from(directory);
        if directory.is_absolute() && has_runtime(&directory) {
            return Ok(directory);
        }
        return Err(
            "AURIX_TESSERACT_DIR 必须指向包含 tesseract.exe 和 tessdata 目录的绝对路径。".into(),
        );
    }

    let path = env::var_os("PATH").unwrap_or_default();
    let candidates: Vec<_> = env::split_paths(&path)
        .chain(
            env::var_os("LOCALAPPDATA")
                .map(|dir| PathBuf::from(dir).join("Programs/Tesseract-OCR")),
        )
        .chain(env::var_os("ProgramFiles").map(|dir| PathBuf::from(dir).join("Tesseract-OCR")))
        .filter(|directory| directory.is_absolute() && has_runtime(directory))
        .collect();
    candidates
        .iter()
        .find(|directory| {
            directory.join("tessdata/chi_sim.traineddata").is_file()
                && directory.join("tessdata/eng.traineddata").is_file()
        })
        .or_else(|| candidates.first())
        .cloned()
        .ok_or_else(|| {
            "找不到 Tesseract。请安装 Tesseract 5 和需要的语言模型，或配置 AURIX_TESSERACT_DIR。"
                .into()
        })
}

fn has_runtime(directory: &Path) -> bool {
    directory.join("tesseract.exe").is_file() && directory.join("tessdata").is_dir()
}

fn tesseract(directory: &Path) -> Command {
    let mut command = Command::new(directory.join("tesseract.exe"));
    // Relative model paths also work when the install directory contains non-ASCII characters.
    command
        .current_dir(directory)
        .env_remove("TESSDATA_PREFIX")
        .creation_flags(CREATE_NO_WINDOW);
    command
}

fn language_choices(output: &str) -> Vec<String> {
    let mut languages: Vec<_> = output
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|language| {
            !language.is_empty()
                && *language != "osd"
                && language
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_/-".contains(&byte))
        })
        .map(str::to_owned)
        .collect();
    languages.sort_unstable();
    languages.dedup();
    if languages.iter().any(|language| language == "chi_sim")
        && languages.iter().any(|language| language == "eng")
    {
        languages.insert(0, "chi_sim+eng".into());
    } else if let Some(index) = languages.iter().position(|language| language == "eng") {
        languages.swap(0, index);
    }
    languages
}

fn recognize_with_languages(
    directory: &Path,
    image: &RgbaImage,
    requested: Option<&str>,
) -> Result<Recognition, String> {
    let output = tesseract(directory)
        .args(["--list-langs", "--tessdata-dir", "tessdata"])
        .output()
        .map_err(|error| format!("无法获取 Tesseract 语言列表：{error}"))?;
    if !output.status.success() {
        return Err(format!(
            "无法获取 Tesseract 语言列表（{}）\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim(),
        ));
    }
    let languages = language_choices(&String::from_utf8_lossy(&output.stdout));
    let Some(default) = languages.first() else {
        return Err(
            "Tesseract 没有可用的识别语言。请将所需的 .traineddata 文件放入 tessdata 目录。".into(),
        );
    };
    let selected = requested.unwrap_or(default).to_owned();
    let text = if languages.contains(&selected) {
        recognize(directory, image, &selected)
    } else {
        Err(format!("识别语言 {selected} 已不可用，请重新选择。"))
    };
    Ok(Recognition {
        languages,
        selected,
        text,
    })
}

fn recognize(directory: &Path, image: &RgbaImage, language: &str) -> Result<String, String> {
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(|error| format!("无法编码截图：{error}"))?;

    let mut child = tesseract(directory)
        .args([
            "stdin",
            "stdout",
            "--tessdata-dir",
            "tessdata",
            "-l",
            language,
        ])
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
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognition_languages_preserve_the_bilingual_default_when_available() {
        assert_eq!(
            language_choices(
                "List of available languages (6):\r\nosd\r\neng\r\nscript/Latin\r\nchi_sim\r\neng\r\n\r\n"
            ),
            ["chi_sim+eng", "chi_sim", "eng", "script/Latin"],
        );
        assert_eq!(
            language_choices("List of available languages (2):\neng\nosd\n"),
            ["eng"]
        );
        assert!(language_choices("List of available languages (1):\nosd\n").is_empty());
    }

    #[test]
    #[ignore = "requires Tesseract with eng and chi_sim plus two synthetic PNGs in AURIX_OCR_TEST_IMAGES"]
    fn installed_english_and_chinese_models_recognize_synthetic_images() {
        let images = PathBuf::from(env::var_os("AURIX_OCR_TEST_IMAGES").unwrap());
        let directory = runtime_directory().unwrap();
        for (language, expected) in [("eng", "AURIXOCRTEST"), ("chi_sim", "截图文字识别测试")]
        {
            let bitmap = image::open(images.join(format!("{language}.png")))
                .unwrap()
                .into_rgba8();
            let report = recognize_with_languages(&directory, &bitmap, Some(language)).unwrap();
            assert_eq!(report.selected, language);
            assert!(report.languages.contains(&report.selected));
            let text = report.text.unwrap();
            assert!(
                text.split_whitespace()
                    .collect::<String>()
                    .contains(expected),
                "{text:?}"
            );
        }
    }
}
