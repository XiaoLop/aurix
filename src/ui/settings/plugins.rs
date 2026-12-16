use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32, Key, Margin, RichText, Stroke, Ui};

use crate::{
    platform,
    plugins::{PluginConfig, Registry, Source, diagnostics_tail},
};

use super::super::AMBER;
use super::{
    CYAN, DIM, ISLAND_FIELD, MINT, MUTED, RIM_SOFT, TEXT, primary_button, row_divider,
    secondary_button, section_card, status_banner,
};

pub enum PluginSettingsAction {
    Toggle(String, bool),
    Restart(String),
    Directory(PathBuf, bool),
    Reload,
    CredentialsChanged,
}

pub struct PluginSettings {
    selected_log: Option<(String, String)>,
    search: String,
    filter: usize,
    directory: String,
    trust: bool,
    azure: bool,
    config: PluginConfig,
    log_path: Option<PathBuf>,
    last_read: Option<Instant>,
    api_key: String,
    saved_key: String,
    show_key: bool,
    notice: Option<Result<String, String>>,
    log: Result<String, String>,
    copied_path_until: f64,
    copied_log_until: f64,
    open_dir_error: Option<String>,
}

impl PluginSettings {
    pub fn new(data_dir: Option<&Path>, resource_root: &Path) -> Self {
        Self {
            selected_log: None,
            search: String::new(),
            filter: 0,
            directory: String::new(),
            trust: false,
            azure: false,
            config: PluginConfig::new(data_dir, resource_root),
            log_path: data_dir.map(|path| path.join("plugins.log")),
            last_read: None,
            api_key: String::new(),
            saved_key: String::new(),
            show_key: false,
            notice: None,
            log: Ok(String::new()),
            copied_path_until: 0.0,
            copied_log_until: 0.0,
            open_dir_error: None,
        }
    }

    pub fn opened(&mut self) {
        self.last_read = None;
        self.notice = None;
        self.azure = self.config.has_azure_key();
        self.selected_log = None;
        self.show_key = false;
        self.open_dir_error = None;
        match self.config.api_key() {
            Ok(key) => {
                self.api_key.clone_from(&key);
                self.saved_key = key;
            }
            Err(error) => {
                self.api_key.clear();
                self.saved_key.clear();
                self.notice = Some(Err(format!("无法读取翻译密钥：{error}")));
            }
        }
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

    pub fn save_credentials(&mut self, registry: &mut Registry) {
        self.notice = Some(match self.config.save_api_key(&self.api_key) {
            Ok(()) => {
                registry.refresh_workers(Some(&["translation"]));
                self.saved_key = self.api_key.trim().into();
                self.api_key.clone_from(&self.saved_key);
                Ok("已保存翻译密钥，下次翻译将使用新设置。".into())
            }
            Err(error) => Err(format!("无法保存翻译密钥：{error}")),
        });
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
                        Some(_)
                            if id == "translation"
                                && self.saved_key.trim().is_empty()
                                && !self.azure =>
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
                            ui.small("请在下方设置翻译密钥，或配置 Azure Translator。");
                        }
                        if let Some(i) = &info {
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
                                                Ok(log) => redact(&log, &self.saved_key),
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
                        "Python 插件无沙箱，可能读取本机文件和共享密钥，输入时可自动执行预览。",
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
        ui.add_space(12.0);
        section_card(
            ui,
            "翻译服务密钥",
            Some("保存后会写入本地环境配置文件，仅用于请求翻译服务。"),
            None,
            |ui| {
                let dirty = self.api_key.trim() != self.saved_key;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("火山引擎翻译 API Key").size(13.0).color(TEXT));
                    if dirty {
                        badge_pill(ui, "未保存更改", AMBER);
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let input = ui.add(
                        egui::TextEdit::singleline(&mut self.api_key)
                            .password(!self.show_key)
                            .hint_text("输入火山引擎 API Key")
                            .desired_width(270.0),
                    );
                    let enter_save = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if secondary_button(ui, if self.show_key { "隐藏" } else { "显示" }, true)
                        .clicked()
                    {
                        self.show_key = !self.show_key;
                    }
                    if primary_button(ui, "保存密钥", true).clicked() || enter_save {
                        action = Some(PluginSettingsAction::CredentialsChanged);
                    }
                });
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("写入路径：{}", self.config.write_path().display()))
                            .size(11.5)
                            .color(DIM),
                    )
                    .wrap(),
                );
            },
        );

        action
    }

    pub fn draw_diagnostics(&mut self, ui: &mut Ui, data_dir: Result<&Path, &str>) {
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
                        .map(|log| redact(&log, &self.saved_key))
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

fn redact(log: &str, key: &str) -> String {
    if key.is_empty() {
        log.to_owned()
    } else {
        log.replace(key, "[密钥已隐藏]")
    }
}

#[test]
fn a2_management_draws_all_filters_and_invalid_records() {
    let temp = crate::plugins::python::TaskFiles::for_test();
    let mut settings = PluginSettings::new(Some(temp.path()), temp.path());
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
