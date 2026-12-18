use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use eframe::egui::{self, Margin, RichText, Stroke, Ui};

use crate::{
    platform,
    plugins::{
        Legacy, PluginConfig, Registry, Source, diagnostics_tail,
        preferences::{Draft, Field, State, Type},
    },
};

use super::super::AMBER;
use super::{
    CYAN, ISLAND_FIELD, MUTED, RIM_SOFT, TEXT, primary_button, row_divider, secondary_button,
    section_card, status_banner,
};

// Reserve space for a trailing action without centering short labels.
fn row_label(ui: &mut Ui, size: [f32; 2], label: egui::Label) -> egui::Response {
    ui.allocate_ui_with_layout(
        size.into(),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_size(size.into());
            ui.add(label)
        },
    )
    .inner
}

pub enum PluginSettingsAction {
    Provider(String),
    Toggle(String, bool),
    Restart(String),
    Directory(PathBuf, bool),
    Reload,
    Save(String, u64, Draft),
}

mod detail;
mod developer;
mod list;
mod navigation;
mod secrets;
use navigation::Destination;
mod packages;
use crate::plugins::Discovery;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Manage,
    Secrets,
    Developer,
}

pub struct PluginSettings {
    packages: packages::Packages,
    selected_log: Option<(String, String)>,
    destination: Option<Destination>,
    tab: Tab,
    selected: Option<PathBuf>,
    narrow: bool,
    in_detail: bool,
    search: String,
    filter: usize,
    scan_requested: bool,
    directory: String,
    trust: bool,
    linking: bool,
    legacy: Legacy,
    editor: Option<Editor>,
    config: PluginConfig,
    log_path: Option<PathBuf>,
    last_read: Option<Instant>,
    notice: Option<Result<String, String>>,
    log: Result<String, String>,
    copied_path_until: f64,
    copied_log_until: f64,
    open_dir_error: Option<String>,
}

impl PluginSettings {
    pub fn new(
        data_dir: Option<&Path>,
        resource_root: &Path,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            packages: packages::Packages::new(wake),
            selected_log: None,
            destination: None,
            tab: Tab::Manage,
            selected: None,
            narrow: false,
            in_detail: false,
            search: String::new(),
            filter: 0,
            scan_requested: false,
            directory: String::new(),
            trust: false,
            linking: false,
            legacy: Default::default(),
            editor: None,
            config: PluginConfig::new(data_dir, resource_root),
            log_path: data_dir.map(|path| path.join("plugins.log")),
            last_read: None,
            notice: None,
            log: Ok(String::new()),
            copied_path_until: 0.0,
            copied_log_until: 0.0,
            open_dir_error: None,
        }
    }

    pub fn import(&mut self, paths: Vec<PathBuf>) {
        self.packages.queued.extend(paths);
    }
    pub fn processing(&self) -> bool {
        self.packages.changing.is_some()
    }
    pub fn poll_packages(&mut self, ctx: &egui::Context) -> bool {
        let waiting = self.packages.waiting();
        let changed = self.packages.poll().is_some();
        if let Some(message) = self.packages.take_message() {
            self.notice = Some(message);
        }
        if waiting && !self.packages.waiting() {
            ctx.request_repaint_of(super::SettingsCenter::viewport_id());
        }
        if !self.packages.busy()
            && let Some(path) = self.packages.queued.pop_front()
        {
            self.packages.preview(Some(path));
        }
        changed
    }
    pub fn start_package_change(&mut self, registry: &mut Registry) {
        if let Some(review) = self.packages.confirmed.take() {
            registry.withdraw_installed(review.id());
            self.editor = None;
            self.selected_log = None;
            self.packages.commit(review);
        }
    }
    pub fn has_confirmation(&self) -> bool {
        self.packages.confirmed.is_some()
    }
    pub fn opened(&mut self) {
        self.last_read = None;
        self.notice = None;
        self.editor = None;
        self.selected_log = None;
        self.open_dir_error = None;
        self.legacy = self.config.legacy().unwrap_or_default();
    }

    pub fn report_reload(&mut self, applied: bool, diagnostics: usize) {
        self.last_read = None;
        if applied && diagnostics == 0 && !self.scan_requested {
            return;
        }
        self.scan_requested = false;
        if applied && self.notice.as_ref().is_some_and(Result::is_err) {
            return;
        }
        self.notice = Some(if !applied {
            Err("无法重新加载插件。请查看“数据与诊断”中的最近日志。".into())
        } else if diagnostics > 0 {
            Ok(format!("已重新加载插件，共 {diagnostics} 条诊断。"))
        } else {
            Ok("已重新加载插件。".into())
        });
    }

    pub fn saved(&mut self, result: Result<(), String>) {
        if result.is_ok() {
            if self.tab == Tab::Secrets {
                self.in_detail = false;
            }
            self.editor = None;
            self.selected_log = None;
        }
        if result.is_err() {
            self.destination = None;
        }
        self.notice = Some(result.map(|_| "已保存，下一次调用将使用新配置。".into()));
    }

    pub fn report_change(&mut self, result: Result<(), String>, linked: bool) {
        if linked && result.is_ok() {
            self.linking = false;
            self.directory.clear();
            self.trust = false
        }
        self.notice = Some(result.map(|_| "插件状态已更新。".into()));
    }

    pub fn draw_plugins(
        &mut self,
        ui: &mut Ui,
        registry: &Registry,
    ) -> Option<PluginSettingsAction> {
        if self.destination.is_some() && self.dirty() {
            return self.confirm_navigation(ui.ctx(), registry.revision());
        }
        ui.horizontal(|ui| {
            for (tab, label) in [
                (Tab::Manage, "插件管理"),
                (Tab::Secrets, "密钥管理"),
                (Tab::Developer, "开发者"),
            ] {
                if ui.selectable_label(self.tab == tab, label).clicked() && self.tab != tab {
                    self.navigate(Destination::Tab(tab));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.tab == Tab::Manage
                    && secondary_button(ui, "导入插件", !self.packages.busy()).clicked()
                {
                    self.packages.preview(None);
                }
            });
        });
        row_divider(ui);
        if let Some(notice) = &self.notice {
            let (text, color) = match notice {
                Ok(s) => (s, super::MINT),
                Err(s) => (s, super::CORAL),
            };
            let mut dismiss = false;
            ui.horizontal(|ui| {
                row_label(
                    ui,
                    [ui.available_width() - 42., 24.],
                    egui::Label::new(RichText::new(text).color(color)).truncate(),
                )
                .on_hover_text(text);
                dismiss = ui.small_button("关闭").clicked();
            });
            if dismiss {
                self.notice = None;
            }
        }
        if self.packages.busy() && !self.packages.waiting() && self.dirty() {
            self.navigate(Destination::Review);
            ui.ctx().request_repaint();
            return None;
        }
        if self.packages.busy() {
            if self.packages.waiting() {
                self.packages.draw(ui, registry);
            } else {
                egui::Modal::new("plugin-review".into()).show(ui.ctx(), |ui| {
                    super::apply_settings_style(ui);
                    ui.set_width((ui.ctx().content_rect().width() - 64.).min(440.));
                    egui::ScrollArea::vertical()
                        .max_height(ui.ctx().content_rect().height() - 80.)
                        .show(ui, |ui| self.packages.draw(ui, registry));
                });
            }
            return None;
        }
        self.packages.draw(ui, registry);
        if self.tab == Tab::Manage {
            let action = self.management(ui, registry);
            if matches!(action, Some(PluginSettingsAction::Reload)) {
                self.scan_requested = true;
                self.notice = None;
            }
            return action;
        }
        egui::ScrollArea::vertical()
            .id_salt(self.tab as u8)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.tab == Tab::Secrets {
                    self.secrets(ui, registry)
                } else {
                    self.developer(ui, registry)
                }
            })
            .inner
    }
    pub fn draw_diagnostics(
        &mut self,
        ui: &mut Ui,
        registry: &Registry,
        data_dir: Result<&Path, &str>,
    ) {
        let now = Instant::now();
        let refresh_interval = Duration::from_secs(1);
        if self
            .last_read
            .is_none_or(|last| now.duration_since(last) >= refresh_interval)
        {
            self.log = self.log_path.as_deref().map_or_else(
                || Ok(String::new()),
                |path| {
                    diagnostics_tail(path)
                        .map(|log| registry.redact_diagnostics(&self.legacy.redact(&log)))
                        .map_err(|error| error.to_string())
                },
            );
            self.last_read = Some(now);
        }
        ui.ctx().request_repaint_after(refresh_interval);

        section_card(
            ui,
            "本地数据目录",
            Some("存储快捷配置数据库、环境文件与插件日志。"),
            None,
            |ui| match data_dir {
                Ok(location) => {
                    let path_text = location.display().to_string();
                    egui::Frame::NONE
                        .fill(ISLAND_FIELD)
                        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
                        .corner_radius(8)
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&path_text).size(12.0).monospace().color(TEXT),
                                )
                                .wrap(),
                            );
                        });
                    ui.add_space(8.0);
                    let now_secs = ui.input(|i| i.time);
                    let copied = now_secs < self.copied_path_until;
                    ui.horizontal(|ui| {
                        if secondary_button(ui, "打开目录", true).clicked() {
                            match platform::open_path(location) {
                                Ok(()) => self.open_dir_error = None,
                                Err(error) => {
                                    self.open_dir_error = Some(format!("无法打开目录：{error}"));
                                }
                            }
                        }
                        if secondary_button(
                            ui,
                            if copied {
                                "已复制路径"
                            } else {
                                "复制路径"
                            },
                            true,
                        )
                        .clicked()
                        {
                            ui.ctx().copy_text(path_text);
                            self.copied_path_until = now_secs + 1.6;
                        }
                    });
                    if let Some(error) = &self.open_dir_error {
                        ui.add_space(8.0);
                        status_banner(ui, Err(error.as_str()));
                    }
                }
                Err(error) => {
                    status_banner(ui, Err(error));
                }
            },
        );

        ui.add_space(12.0);
        let log_snapshot = self
            .log
            .as_ref()
            .ok()
            .filter(|log| !log.is_empty())
            .cloned();
        let now_secs = ui.input(|i| i.time);
        let copied_log = now_secs < self.copied_log_until;
        let mut copy_clicked = false;
        let mut copy_action = |ui: &mut Ui| {
            let can_copy = log_snapshot.is_some();
            if secondary_button(
                ui,
                if copied_log {
                    "已复制日志"
                } else {
                    "复制日志"
                },
                can_copy,
            )
            .clicked()
            {
                copy_clicked = true;
            }
        };

        section_card(
            ui,
            "最近诊断",
            Some("每秒自动刷新 plugins.log（已自动脱敏本地密钥）。"),
            Some(&mut copy_action),
            |ui| match &self.log {
                Ok(log) if !log.is_empty() => {
                    egui::Frame::NONE
                        .fill(ISLAND_FIELD)
                        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
                        .corner_radius(8)
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            egui::ScrollArea::vertical()
                                .id_salt("aurix-plugins-diagnostics-log")
                                .max_height(210.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(log).size(11.5).monospace().color(MUTED),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                });
                        });
                }
                Ok(_) => {
                    ui.label(RichText::new("暂无插件诊断记录。").size(12.5).color(MUTED));
                }
                Err(error) => {
                    status_banner(ui, Err(&format!("无法读取 plugins.log：{error}")));
                }
            },
        );

        if copy_clicked && let Some(log) = log_snapshot {
            ui.ctx().copy_text(log);
            self.copied_log_until = now_secs + 1.6;
        }
    }
}

mod editor;
use editor::Editor;

#[test]
fn a2_management_draws_all_filters_and_invalid_records() {
    let temp = crate::plugins::python::TaskFiles::for_test();
    let mut settings = PluginSettings::new(Some(temp.path()), temp.path(), || {});
    let (mut r, _) = Registry::load_sources(
        &crate::plugins::resource_root().unwrap().join("plugins"),
        crate::plugins::UiRegistry::built_in(),
        vec![(Source::Development, temp.path().join("missing"))],
    );
    r.set_enabled("calculator", false);
    assert!(r.details(r.discoveries.last().unwrap()).is_none());
    let ctx = egui::Context::default();
    for filter in 0..5 {
        settings.filter = filter;
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(settings.draw_plugins(ui, &r).is_none());
            });
        });
    }
}

#[cfg(test)]
mod tests;
