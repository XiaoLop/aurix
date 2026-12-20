use super::super::{SettingsCenter, SettingsSection};
use super::*;

pub(super) enum Destination {
    Tab(Tab),
    Select(PathBuf),
    Back,
    Section(SettingsSection),
    Close,
    Review,
}
impl PluginSettings {
    pub(super) fn dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(|e| e.dirty)
    }
    pub(super) fn navigate(&mut self, target: Destination) {
        if self.destination.is_none() {
            self.destination = Some(target);
        }
    }
    pub(in crate::ui::settings) fn leave(&mut self, section: Option<SettingsSection>) {
        self.navigate(section.map_or(Destination::Close, Destination::Section));
    }
    pub(in crate::ui::settings) fn apply_navigation(
        &mut self,
        ctx: &egui::Context,
        center: &mut SettingsCenter,
    ) {
        if self.dirty() {
            return;
        }
        let Some(target) = self.destination.take() else {
            return;
        };
        ctx.request_repaint();
        self.editor = None;
        self.selected_log = None;
        self.notice = None;
        self.linking = false;
        self.trust = false;
        match target {
            Destination::Tab(tab) => {
                self.tab = tab;
                self.in_detail = false;
            }
            Destination::Select(path) => {
                self.selected = Some(path);
                self.in_detail = true;
            }
            Destination::Back => self.in_detail = false,
            Destination::Section(section) => center.section = section,
            Destination::Close => center.close(ctx),
            Destination::Review => {}
        }
    }
    pub(in crate::ui::settings) fn escape(&mut self) {
        if self.destination.take().is_some() {
            self.packages.cancel_review();
            return;
        }
        if self.packages.cancel_review() {
            return;
        }
        if let Some(e) = &mut self.editor
            && e.confirm_reset
        {
            e.confirm_reset = false;
            return;
        }
        if self.tab == Tab::Developer && self.linking {
            self.linking = false;
            self.trust = false;
            return;
        }
        if (self.tab == Tab::Manage && self.narrow || self.tab == Tab::Secrets) && self.in_detail {
            self.navigate(Destination::Back);
        } else {
            self.leave(None);
        }
    }
    pub(super) fn confirm_navigation(
        &mut self,
        ctx: &egui::Context,
        revision: u64,
    ) -> Option<PluginSettingsAction> {
        let e = self.editor.as_ref()?;
        let mut action = None;
        let mut discard = false;
        let mut cancel = false;
        style::modal("plugin-draft").show(ctx, |ui| {
            style::apply(ui);
            ui.set_width(320.);
            ui.label(RichText::new("当前配置尚未保存").size(16.).strong());
            ui.label(RichText::new("放弃更改后，未保存的内容将丢失。").color(MUTED));
            if revision != e.revision {
                ui.label("插件已变更，旧配置无法保存。");
            }
            if !e.draft.clear.is_empty() {
                ui.colored_label(AMBER, "保存将清除已标记的密钥。");
            }
            ui.horizontal(|ui| {
                cancel = secondary_button(ui, "取消", true).clicked();
                discard = style::danger_button(ui, "放弃更改", true).clicked();
                let enabled = e.valid && e.revision == revision;
                let save = if e.draft.clear.is_empty() {
                    primary_button(ui, "保存", enabled)
                } else {
                    style::danger_button(ui, "清除并保存", enabled)
                };
                if save.clicked() {
                    action = Some(PluginSettingsAction::Save(
                        e.id.clone(),
                        e.revision,
                        e.draft.clone(),
                    ));
                }
            });
        });
        if cancel {
            self.destination = None;
            self.packages.cancel_review();
        }
        if discard {
            self.editor = None;
        }
        action
    }
}
