use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32, Margin, RichText, Stroke, Ui};

use crate::{
    platform,
    plugins::{
        Legacy, PluginConfig, Registry, Source, diagnostics_tail,
        preferences::{Draft, Field, State, Type},
    },
};

use super::super::AMBER;
use super::{
    CYAN, ISLAND_FIELD, MINT, MUTED, RIM_SOFT, TEXT, primary_button, row_divider, secondary_button,
    section_card, status_banner,
};

pub enum PluginSettingsAction {
    Provider(String),
    Toggle(String, bool),
    Restart(String),
    Directory(PathBuf, bool),
    Reload,
    Save(String, u64, Draft),
}

mod packages;

pub struct PluginSettings {
    packages: packages::Packages,
    selected_log: Option<(String, String)>,
    search: String,
    filter: usize,
    directory: String,
    trust: bool,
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
            search: String::new(),
            filter: 0,
            directory: String::new(),
            trust: false,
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
            self.editor = None;
            self.selected_log = None;
        }
        self.notice = Some(result.map(|_| "已保存，下一次调用将使用新配置。".into()));
    }

    pub fn report_change(&mut self, result: Result<(), String>, linked: bool) {
        if linked && result.is_ok() {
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
        self.packages.draw(ui, registry);
        if self.packages.busy() || self.has_confirmation() {
            return None;
        }
        let mut action = None;
        let mut reload = false;
        section_card(
            ui,
            "插件管理",
            Some("按来源和状态管理本地插件。"),
            Some(&mut |ui| {
                reload = secondary_button(ui, "重新扫描", true).clicked();
            }),
            |ui| {
                ui.label("截图翻译提供者");
                let route = registry.translation_route();
                if let Err(message) = &route {
                    ui.small(*message);
                }
                for (id, name) in registry.providers() {
                    let active = route.as_ref().is_ok_and(|cmd| cmd.plugin() == id);
                    let saved = registry.selected_provider() == Some(id);
                    let suffix = if saved && !active {
                        " · 已选但不可用"
                    } else if active && !saved {
                        " · 自动"
                    } else {
                        ""
                    };
                    if ui.radio(active, format!("{name} ({id}){suffix}")).clicked()
                        && (!active || !saved)
                    {
                        action = Some(PluginSettingsAction::Provider(id.to_owned()));
                    }
                }
                ui.separator();
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("搜索插件、命令或关键词")
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal_wrapped(|ui| {
                    for (i, label) in ["全部", "已启用", "已禁用", "异常", "待配置"]
                        .iter()
                        .enumerate()
                    {
                        ui.selectable_value(&mut self.filter, i, *label);
                    }
                });
                if let Some(notice) = &self.notice {
                    status_banner(ui, notice.as_deref().map_err(String::as_str));
                }
                let needle = self.search.trim().to_lowercase();
                let found = |s: &str| s.to_lowercase().contains(&needle);
                let mut count = 0;
                for d in &registry.discoveries {
                    let info = registry.details(d);
                    let id = d.id.as_deref().unwrap_or("未知 ID");
                    let source = match d.source {
                        Source::BuiltIn => "内置",
                        Source::Development => "开发目录",
                        Source::Installed => "已安装",
                    };
                    let state = match &info {
                        None => 3,
                        Some(i) if i.paused => 3,
                        Some(i) if i.disabled => 2,
                        Some(i)
                            if i.pending.is_some()
                                || (id == "translation"
                                    && !i.prefs.has_secret("volcanoKey")
                                    && !i.prefs.has_secret("azureKey")
                                    && (i.prefs.migrated() || !self.legacy.configured())) =>
                        {
                            4
                        }
                        _ => 1,
                    };
                    if self.filter != 0 && self.filter != state {
                        continue;
                    }
                    let path = d.directory.to_string_lossy();
                    if !found(id)
                        && !found(&path)
                        && !info.as_ref().is_some_and(|i| {
                            found(i.name)
                                || i.commands.iter().any(|(key, title, words, _)| {
                                    found(key) || found(title) || words.iter().any(|w| found(w))
                                })
                        })
                    {
                        continue;
                    }
                    count += 1;
                    row_divider(ui);
                    ui.push_id(&d.directory, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let title = info.as_ref().map_or(id, |i| i.name);
                            ui.label(RichText::new(title).strong().color(TEXT));
                            badge_pill(ui, source, CYAN);
                            badge_pill(
                                ui,
                                ["", "已启用", "已禁用", "异常", "待配置"][state],
                                match state {
                                    1 => MINT,
                                    2 => MUTED,
                                    _ => AMBER,
                                },
                            );
                            if let Some(i) = &info {
                                ui.small(format!("v{} · {} 个命令", i.version, i.commands.len()));
                            }
                        });
                        if let Some(error) = &d.error {
                            status_banner(ui, Err(error));
                        }
                        if state == 4 {
                            ui.small(
                                info.as_ref()
                                    .and_then(|i| i.pending.as_deref())
                                    .unwrap_or("请配置火山引擎或 Azure 翻译密钥。"),
                            );
                        }
                        if let Some(i) = &info {
                            if i.prefs.error.is_some()
                                || !i.fields.is_empty()
                                || !i.permissions.is_empty()
                                || d.source != Source::BuiltIn
                            {
                                if secondary_button(ui, "配置与权限", true).clicked() {
                                    self.editor = Some(Editor {
                                        id: id.into(),
                                        revision: registry.revision(),
                                        draft: i.prefs.draft(i.fields),
                                        ..Default::default()
                                    });
                                }
                                if let Some(editor) = self.editor.as_mut().filter(|e| e.id == id) {
                                    if editor.revision != registry.revision() {
                                        ui.label("插件已变更，请重新打开配置。");
                                    } else if let Some(save) = editor.draw(
                                        ui,
                                        i.fields,
                                        i.permissions,
                                        i.prefs,
                                        d.source,
                                        &self.legacy,
                                    ) {
                                        action = Some(save);
                                    }
                                }
                            }
                            if i.paused {
                                status_banner(ui, Err("一分钟内进程异常退出三次，已暂停调用。"));
                            }
                            ui.collapsing(format!("{id} · 命令详情"), |ui| {
                                ui.label(path.as_ref());
                                if secondary_button(ui, "读取最近日志", true).clicked() {
                                    let tail = self
                                        .log_path
                                        .as_deref()
                                        .and_then(Path::parent)
                                        .map(|data| crate::plugins::plugin_log(data, id))
                                        .map_or_else(
                                            || "数据目录不可用".into(),
                                            |path| match diagnostics_tail(&path) {
                                                Ok(log) if log.is_empty() => {
                                                    "暂无运行诊断。".into()
                                                }
                                                Ok(log) => registry
                                                    .redact_diagnostics(&self.legacy.redact(&log)),
                                                Err(e) => format!("读取失败：{e}"),
                                            },
                                        );
                                    self.selected_log = Some((id.to_owned(), tail));
                                }
                                if let Some((selected, text)) = &self.selected_log
                                    && selected == id
                                {
                                    egui::ScrollArea::vertical()
                                        .max_height(128.0)
                                        .show(ui, |ui| {
                                            ui.monospace(text);
                                        });
                                }
                                for (key, title, words, desc) in &i.commands {
                                    ui.label(
                                        RichText::new(format!("{title}  ·  {key}")).color(TEXT),
                                    );
                                    if !desc.is_empty() {
                                        ui.small(*desc);
                                    }
                                    if !words.is_empty() {
                                        ui.small(format!("关键词  {}", words.join("、")));
                                    }
                                }
                            });
                        } else {
                            ui.label(path.as_ref());
                        }
                        ui.horizontal_wrapped(|ui| {
                            if let Some(i) = info {
                                if secondary_button(
                                    ui,
                                    if i.disabled { "启用" } else { "禁用" },
                                    true,
                                )
                                .clicked()
                                {
                                    action =
                                        Some(PluginSettingsAction::Toggle(id.into(), i.disabled));
                                }
                                if !i.disabled
                                    && secondary_button(
                                        ui,
                                        if i.paused { "重试" } else { "重启" },
                                        true,
                                    )
                                    .clicked()
                                {
                                    action = Some(PluginSettingsAction::Restart(id.into()));
                                }
                            } else if secondary_button(ui, "重试", true).clicked() {
                                action = Some(PluginSettingsAction::Reload);
                            }
                            if d.source == Source::Installed {
                                self.packages.controls(ui, id);
                            }
                            if d.source == Source::Development
                                && secondary_button(ui, "解除关联", true).clicked()
                            {
                                action = Some(PluginSettingsAction::Directory(
                                    d.directory.clone(),
                                    false,
                                ));
                            }
                        });
                    });
                }
                if count == 0 {
                    ui.label("暂无符合条件的插件。");
                }
            },
        );
        if reload {
            action = Some(PluginSettingsAction::Reload);
        }
        ui.add_space(12.0);
        section_card(
            ui,
            "开发目录",
            Some("自动重载模块和资源。解除关联会保留源文件。"),
            None,
            |ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.directory)
                            .hint_text("含 plugin.json 的绝对目录")
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    self.trust = false;
                }
                ui.label(
                    RichText::new(
                        "Python 无沙箱，可读取本机文件。关联后请在「配置与权限」中确认执行和自动预览。",
                    )
                    .color(AMBER),
                );
                ui.checkbox(&mut self.trust, "我信任此目录及后续代码变更");
                if primary_button(
                    ui,
                    "关联开发目录",
                    self.trust && !self.directory.trim().is_empty(),
                )
                .clicked()
                {
                    action = Some(PluginSettingsAction::Directory(
                        self.directory.trim().into(),
                        true,
                    ));
                }
            },
        );
        action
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

fn badge_pill(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::NONE
        .fill(color.gamma_multiply(0.12))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.28)))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).color(color));
        });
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
