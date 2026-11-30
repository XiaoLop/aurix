#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptureMode {
    Copy,
    Pin,
}

impl CaptureMode {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Copy => "截图",
            Self::Pin => "截图悬浮",
        }
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Self::Copy => "框选后复制到剪贴板，按住 Shift 松开可悬浮",
            Self::Pin => "框选后复制到剪贴板，并打开置顶贴图",
        }
    }

    pub(super) fn matching(query: &str) -> impl Iterator<Item = Self> {
        let query = query.trim().to_lowercase();
        let pinyin: String = query.chars().filter(|ch| !ch.is_whitespace()).collect();
        [Self::Copy, Self::Pin].into_iter().filter(move |mode| {
            if query.is_empty() {
                return false;
            }
            if query == "screenshot" || (*mode == Self::Pin && query == "pin screenshot") {
                return true;
            }
            let aliases: &[&str] = match mode {
                Self::Copy => &[],
                Self::Pin => &["贴图", "悬浮"],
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
