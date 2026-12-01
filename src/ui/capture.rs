#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptureMode {
    Copy,
    Pin,
    Ocr,
    Translate,
}

impl CaptureMode {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Copy => "截图",
            Self::Pin => "截图悬浮",
            Self::Ocr => "截图文字识别",
            Self::Translate => "截图翻译",
        }
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Self::Copy => "调整选区后按 Enter 复制，按住 Shift 松开可悬浮",
            Self::Pin => "调整选区后按 Enter 复制并打开置顶贴图",
            Self::Ocr => "调整选区后按 Enter 识别文字",
            Self::Translate => "调整选区后按 Enter 查看译文",
        }
    }

    pub(super) fn matching(query: &str) -> impl Iterator<Item = Self> {
        let query = query.trim().to_lowercase();
        let pinyin: String = query.chars().filter(|ch| !ch.is_whitespace()).collect();
        [Self::Copy, Self::Pin, Self::Ocr, Self::Translate]
            .into_iter()
            .filter(move |mode| {
                if query.is_empty() {
                    return false;
                }
                if match mode {
                    Self::Copy => query == "screenshot",
                    Self::Pin => matches!(query.as_str(), "screenshot" | "pin screenshot"),
                    Self::Ocr => matches!(query.as_str(), "ocr" | "screenshot ocr"),
                    Self::Translate => {
                        matches!(query.as_str(), "screenshot translate" | "image translate")
                    }
                } {
                    return true;
                }
                let aliases: &[&str] = match mode {
                    Self::Copy => &[],
                    Self::Pin => &["贴图", "悬浮"],
                    Self::Ocr => &["文字识别", "截图识字"],
                    Self::Translate => &["截屏翻译"],
                };
                std::iter::once(mode.title())
                    .chain(aliases.iter().copied())
                    .any(|name| {
                        name.starts_with(&query)
                            || (pinyin.len() >= 2
                                && pinyin.bytes().all(|ch| ch.is_ascii_alphabetic())
                                && crate::search::pinyin_forms(name).is_some_and(
                                    |(full, initials)| {
                                        full.starts_with(&pinyin) || initials.starts_with(&pinyin)
                                    },
                                ))
                    })
            })
    }
}
