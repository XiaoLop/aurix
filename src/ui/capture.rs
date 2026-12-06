#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptureMode {
    Copy,
    Pin,
    Scroll,
    Ocr,
    Translate,
    Color,
}

impl CaptureMode {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Copy => "截图",
            Self::Pin => "截图悬浮",
            Self::Scroll => "长截图",
            Self::Ocr => "截图文字识别",
            Self::Translate => "截图翻译",
            Self::Color => "屏幕取色",
        }
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Self::Copy => "框选后复制到剪贴板，并在命令框显示图片命令",
            Self::Pin => "框选后复制到剪贴板，并打开置顶贴图",
            Self::Scroll => "框选后手动滚动拼接长图，支持实时预览、撤回与贴图",
            Self::Ocr => "框选后在独立面板查看截图和识别文字",
            Self::Translate => "框选后在独立面板查看截图和译文",
            Self::Color => "放大预览屏幕像素，点击复制 HEX，按住 Shift 点击复制 RGB",
        }
    }

    pub(super) fn matching(query: &str) -> impl Iterator<Item = Self> {
        let query = query.trim().to_lowercase();
        let pinyin: String = query.chars().filter(|ch| !ch.is_whitespace()).collect();
        [
            Self::Copy,
            Self::Pin,
            Self::Scroll,
            Self::Ocr,
            Self::Translate,
            Self::Color,
        ]
        .into_iter()
        .filter(move |mode| {
            if query.is_empty() {
                return false;
            }
            if match mode {
                Self::Copy => query == "screenshot",
                Self::Pin => matches!(query.as_str(), "screenshot" | "pin screenshot"),
                Self::Scroll => {
                    matches!(
                        query.as_str(),
                        "scroll screenshot" | "scrolling screenshot" | "long screenshot"
                    ) || (pinyin.len() >= 2
                        && ("changjietu".starts_with(&pinyin) || "cjt".starts_with(&pinyin)))
                }
                Self::Ocr => matches!(query.as_str(), "ocr" | "screenshot ocr"),
                Self::Translate => {
                    matches!(query.as_str(), "screenshot translate" | "image translate")
                }
                Self::Color => matches!(query.as_str(), "color picker" | "eyedropper"),
            } {
                return true;
            }
            let aliases: &[&str] = match mode {
                Self::Copy => &[],
                Self::Pin => &["贴图", "悬浮"],
                Self::Scroll => &["滚动截图"],
                Self::Ocr => &["文字识别", "截图识字"],
                Self::Translate => &["截屏翻译"],
                Self::Color => &["取色"],
            };
            std::iter::once(mode.title())
                .chain(aliases.iter().copied())
                .any(|name| {
                    name.starts_with(&query)
                        || (pinyin.len() >= 2
                            && pinyin.bytes().all(|ch| ch.is_ascii_alphabetic())
                            && crate::search::pinyin_forms(name).is_some_and(|(full, initials)| {
                                full.starts_with(&pinyin) || initials.starts_with(&pinyin)
                            }))
                })
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageAction {
    Pin,
    Ocr,
    SaveAttachment,
}

impl ImageAction {
    pub(super) const ALL: [Self; 3] = [Self::Pin, Self::Ocr, Self::SaveAttachment];

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Pin => CaptureMode::Pin.title(),
            Self::Ocr => CaptureMode::Ocr.title(),
            Self::SaveAttachment => "截图保存为附件",
        }
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Self::Pin => "将当前图片打开为置顶贴图",
            Self::Ocr => "识别当前图片中的文字",
            Self::SaveAttachment => "保存为 PNG，并将图片替换为文件附件",
        }
    }
}
