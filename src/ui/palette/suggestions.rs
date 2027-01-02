//! Candidate composition and explicit tool selection.
use super::*;
use std::collections::HashSet;

const MAX_FALLBACKS: usize = 2;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Tool {
    pub id: CommandId,
    label: String,
    keep_input: bool,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum Choice {
    Tool(Tool),
    Search(String, String),
    More,
}

pub(super) struct Scope {
    pub choice: Choice,
    pub previous: String,
}

impl Choice {
    pub fn title(&self) -> &str {
        match self {
            Self::Tool(tool) => &tool.label,
            Self::Search(_, label) => label,
            Self::More => "更多操作",
        }
    }
    pub fn detail(&self) -> &str {
        match self {
            Self::Tool(t) if t.keep_input => "使用当前输入预览结果",
            Self::Tool(_) => "输入要处理的内容",
            Self::Search(..) => "输入网页搜索关键词",
            Self::More => "查看其他可用操作",
        }
    }
}

impl Candidate<'_> {
    pub(super) fn choice(&self) -> Option<Choice> {
        match self {
            Self::Choice(c) => Some(c.clone()),
            Self::Command(c) if c.trigger == Trigger::Responsive => Some(Choice::Tool(Tool {
                id: c.id.clone(),
                label: c.title.into(),
                keep_input: !c.matched_name,
            })),
            _ => None,
        }
    }
}

impl Palette {
    pub(super) fn current_choice(&self) -> Option<&Choice> {
        self.scopes.last().map(|s| &s.choice)
    }
    pub(super) fn selected_tool(&self) -> Option<&Tool> {
        match self.current_choice() {
            Some(Choice::Tool(tool)) => Some(tool),
            _ => None,
        }
    }
    pub(super) fn reset_selection(&mut self) {
        self.selected = 0;
        self.selected_key = None;
        self.first_visible = 0;
        self.wheel_remainder = 0.0;
        self.editing_preview = false;
        self.adopted = None;
        self.responsive = ResponsiveCommands::default();
    }
    pub(super) fn enter_choice(&mut self, ctx: &Context, choice: Choice) {
        let previous = self.query.clone();
        match &choice {
            Choice::Tool(t) if !t.keep_input => self.query.clear(),
            Choice::Search(..) => self.query.clear(),
            _ => (),
        }
        self.scopes.push(Scope { choice, previous });
        self.commands.invalidate_result();
        self.reset_selection();
        let input_id = Id::new(SEARCH_INPUT_ID);
        ctx.memory_mut(|memory| memory.request_focus(input_id));
        if let Some(mut state) = egui::TextEdit::load_state(ctx, input_id) {
            let end = egui::text::CCursor::new(self.query.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ctx, input_id);
        }
        ctx.request_repaint();
    }

    pub(super) fn results<'a>(
        &self,
        registry: &'a Registry,
        apps: &'a [IndexedApp],
    ) -> Vec<Candidate<'a>> {
        let attachments = self.commands.attachments();
        let q = self.query.trim().to_lowercase();
        let plain = attachments.is_empty();
        let scoped = self.selected_tool();
        let more = matches!(self.current_choice(), Some(Choice::More));
        if let Some(Choice::Search(key, _)) = self.current_choice() {
            return self
                .search_templates
                .build(key, &self.query)
                .map(Candidate::SearchTemplate)
                .into_iter()
                .collect();
        }
        let feature = self.responsive.feature(&self.query);
        if plain
            && scoped.is_none()
            && feature != Feature::Json
            && !q.chars().any(char::is_alphanumeric)
        {
            return vec![];
        }
        let commands = registry.matching_for(
            &self.query,
            feature,
            &attachments,
            self.commands.window_context(),
            scoped.map(|t| &t.id),
        );
        let now = timestamp();
        let mut hits = Vec::new();
        let mut push = |tier: Tier, score: u32, item| hits.push((tier, score, item));
        if plain && scoped.is_none() && !more {
            let settings_query: String = q.split_whitespace().collect();
            if ["设置aurix", "aurix设置", "shezhi"].contains(&settings_query.as_str()) {
                push(Tier::PinnedExact, 0, Candidate::Settings);
            }
            for mode in CaptureMode::matching(&self.query) {
                let exact = mode.title() == q
                    || crate::search::pinyin_forms(mode.title())
                        .is_some_and(|(full, initials)| full == q || initials == q);
                push(
                    if exact {
                        Tier::PinnedExact
                    } else {
                        Tier::Regular
                    },
                    0,
                    Candidate::Capture(mode),
                );
            }
            let fresh;
            let indices = match &self.ranked_apps {
                Some(c) if c.query == self.query && std::ptr::eq(c.source.as_ref(), apps) => {
                    &c.indices
                }
                _ => {
                    fresh = self.rank_apps(apps, now);
                    &fresh
                }
            };
            for &(i, exact) in indices {
                push(
                    if exact {
                        Tier::PinnedExact
                    } else {
                        Tier::Regular
                    },
                    0,
                    Candidate::App(&apps[i]),
                );
            }
            if feature == Feature::Url
                && let Some(url) = crate::files::web_url(&self.query)
            {
                push(Tier::Strong, 0, Candidate::OpenUrl(url));
            }
            if feature != Feature::Url
                && !commands
                    .iter()
                    .any(|c| c.tier == Tier::Strong && c.auto_preview)
            {
                for file in self.files.search(&q) {
                    push(Tier::Regular, 0, Candidate::File(file, Op::Result));
                }
            }
            for (key, label, _) in self.search_templates.entries() {
                if key == q
                    || label.to_lowercase() == q
                    || (key == "search" && matches!(q.as_str(), "搜索" | "网页搜索"))
                {
                    push(
                        Tier::PinnedExact,
                        0,
                        Candidate::Choice(Choice::Search(key.into(), label.into())),
                    );
                }
            }
        } else if attachments
            .iter()
            .any(|a| matches!(a, Attachment::Image(_)))
        {
            for op in ImageAction::ALL
                .into_iter()
                .filter(|op| op.title().contains(self.query.trim()))
            {
                push(Tier::Regular, 0, Candidate::Image(op));
            }
        } else if self.draft.is_some()
            && let [Attachment::File(path)] = attachments.as_slice()
        {
            for op in Op::BASIC
                .into_iter()
                .filter(|op| op.title().contains(self.query.trim()))
            {
                push(
                    Tier::Regular,
                    0,
                    Candidate::File(Entry::new(path.clone(), false, false), op),
                );
            }
        }
        for mut c in commands {
            let key = c.id.usage_key();
            let pinned = self.usage.pinned(&key);
            let tier = c.tier.with_pin(pinned);
            if more && tier != Tier::Fallback {
                continue;
            }
            if c.tier == Tier::Fallback
                && registry.provides_translation(&c.id)
                && !self.query.chars().any(char::is_alphabetic)
            {
                continue;
            }
            if !plain || feature == Feature::Url {
                c.title = c.short_title.unwrap_or(c.title);
            }
            let score = if pinned {
                u32::MAX
            } else {
                self.usage.command_score(&key, feature, now)
            };
            let candidate = if c.auto_preview {
                match self.responsive.result(&c.id) {
                    Some(result) => Candidate::Responsive(c, result.clone()),
                    None => Candidate::Pending(c),
                }
            } else if scoped.is_some()
                && let Err(error) = registry.authorize(&c.id)
            {
                Candidate::Responsive(c, Err(error))
            } else {
                Candidate::Command(c)
            };
            push(tier, score, candidate);
        }
        if plain && scoped.is_none() && !q.is_empty() {
            for (key, _, _) in self.search_templates.entries() {
                if let Some(result) = self.search_templates.build(key, &self.query) {
                    push(Tier::Fallback, 0, Candidate::SearchTemplate(result));
                }
            }
        }
        hits.sort_by_key(|(tier, score, _)| tier.sort_key(*score));
        let mut external = HashSet::new();
        let mut rows = vec![];
        let mut fallbacks = 0;
        for (tier, _, candidate) in hits {
            // Keep the best automatic content match per external plugin. Explicit
            // searches and pins still give access to the full command list.
            if plain
                && scoped.is_none()
                && tier != Tier::PinnedExact
                && let Candidate::Command(c) = &candidate
                && !c.builtin
                && !c.matched_name
                && !external.insert(c.id.plugin().to_owned())
            {
                continue;
            }
            if tier == Tier::Fallback {
                fallbacks += 1;
                if more && fallbacks <= MAX_FALLBACKS {
                    continue;
                }
                if !more && fallbacks > MAX_FALLBACKS {
                    rows.push(Candidate::Choice(Choice::More));
                    break;
                }
            }
            rows.push(candidate);
        }
        rows
    }
}
