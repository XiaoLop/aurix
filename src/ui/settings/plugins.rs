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
use super::{MINT, MUTED, TEXT, row_divider, section, status_banner};

use super::style;
use style::{CONTROL_HEIGHT, field, primary_button, secondary_button, trailing_row};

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
    notice_started: Option<Instant>,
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
            notice_started: None,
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
            self.notify(message);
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
        self.notify(if !applied {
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
        self.notify(result.map(|_| "已保存，下一次调用将使用新配置。".into()));
    }

    pub fn report_change(&mut self, result: Result<(), String>, linked: bool) {
        if linked && result.is_ok() {
            self.linking = false;
            self.directory.clear();
            self.trust = false
        }
        self.notify(result.map(|_| "插件状态已更新。".into()));
    }

    fn notify(&mut self, notice: Result<String, String>) {
        self.notice = Some(notice);
        // Count visible time from the first frame, not from a background operation.
        self.notice_started = None;
    }

    fn draw_notice(&mut self, ui: &mut Ui) {
        match &self.notice {
            Some(Ok(text)) => {
                let started = self.notice_started.get_or_insert_with(Instant::now);
                let remaining = Duration::from_secs(3).saturating_sub(started.elapsed());
                if remaining.is_zero() {
                    self.notice = None;
                    return;
                }
                ui.ctx().request_repaint_after(remaining);
                egui::Area::new(ui.id().with("plugin-success"))
                    .order(egui::Order::Foreground)
                    .anchor(egui::Align2::CENTER_BOTTOM, [0., -16.])
                    .interactable(false)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::NONE
                            .fill(aurix_plugin_sdk::theme::ISLAND_SURFACE)
                            .stroke(Stroke::new(1.0_f32, MINT.gamma_multiply(0.35)))
                            .corner_radius(10)
                            .inner_margin(Margin::symmetric(16, 10))
                            .show(ui, |ui| {
                                ui.set_max_width(360.);
                                ui.add(egui::Label::new(RichText::new(text).color(MINT)).wrap());
                            });
                    });
            }
            Some(Err(text)) => {
                let dismiss = ui.horizontal_top(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        let close = secondary_button(ui, "关闭", true).clicked();
                        ui.vertical(|ui| status_banner(ui, Err(text)));
                        close
                    }).inner
                }).inner;
                if dismiss {
                    self.notice = None;
                }
            }
            None => {}
        }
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
            let compact = ui.available_width() < 420.;
            ui.spacing_mut().item_spacing.x = if compact { 8. } else { 20. };
            if compact {
                ui.spacing_mut().button_padding.x = 6.;
            }
            for (tab, label) in [
                (Tab::Manage, "插件管理"),
                (Tab::Secrets, "密钥管理"),
                (Tab::Developer, "开发者"),
            ] {
                if style::tab(ui, label, self.tab == tab).clicked() && self.tab != tab {
                    self.navigate(Destination::Tab(tab));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.tab == Tab::Manage
                    && primary_button(ui, "导入插件", !self.packages.busy()).clicked()
                {
                    self.packages.preview(None);
                }
            });
        });
        ui.add_space(4.);
        super::hairline(ui);
        ui.add_space(8.);
        self.draw_notice(ui);
        if self.packages.busy() && !self.packages.waiting() && self.dirty() {
            self.navigate(Destination::Review);
            ui.ctx().request_repaint();
            return None;
        }
        if self.packages.busy() {
            if self.packages.waiting() {
                self.packages.draw(ui, registry);
            } else {
                style::modal("plugin-review").show(ui.ctx(), |ui| {
                    style::apply(ui);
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
        if let Some(last) = self.last_read
            && self.log_path.is_some()
        {
            crate::request_repaint_in(ui.ctx(), refresh_interval.saturating_sub(last.elapsed()));
        }

        section(
            ui,
            "本地数据目录",
            Some("存储快捷配置数据库、环境文件与插件日志。"),
            None,
            |ui| match data_dir {
                Ok(location) => {
                    let path_text = location.display().to_string();
                    aurix_plugin_sdk::theme::field_box()
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                egui::Label::new(RichText::new(&path_text).size(13.).color(TEXT))
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                    ui.add_space(8.0);
                    let now_secs = ui.input(|i| i.time);
                    let copied = now_secs < self.copied_path_until;
                    if copied {
                        ui.ctx().request_repaint_after(Duration::from_secs_f64(self.copied_path_until - now_secs));
                    }
                    ui.horizontal(|ui| {
                        if primary_button(ui, "打开目录", true).clicked() {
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
                            ui.ctx().request_repaint();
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
        let log_snapshot = self.log.as_ref().ok().filter(|log| !log.is_empty());
        let now_secs = ui.input(|i| i.time);
        let copied_log = now_secs < self.copied_log_until;
        if copied_log {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(self.copied_log_until - now_secs));
        }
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

        section(
            ui,
            "最近诊断",
            Some("每秒自动刷新 plugins.log（已自动脱敏本地密钥）。"),
            Some(&mut copy_action),
            |ui| match &self.log {
                Ok(log) if !log.is_empty() => {
                    aurix_plugin_sdk::theme::field_box()
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            egui::ScrollArea::vertical()
                                .id_salt("aurix-plugins-diagnostics-log")
                                .max_height(210.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(log).size(12.).monospace().color(MUTED),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                });
                        });
                }
                Ok(_) => {
                    crate::ui::widgets::empty_state(
                        ui, crate::ui::widgets::Icon::Terminal, "暂无插件诊断记录",
                        "有新日志时，此处会自动更新。",
                    );
                }
                Err(error) => {
                    status_banner(ui, Err(&format!("无法读取 plugins.log：{error}")));
                }
            },
        );

        if copy_clicked && let Some(log) = log_snapshot {
            ui.ctx().copy_text(log.clone());
            self.copied_log_until = now_secs + 1.6;
            ui.ctx().request_repaint();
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
