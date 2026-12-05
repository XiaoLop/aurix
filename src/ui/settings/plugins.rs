use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use eframe::egui::{self, Align, Color32, Key, Layout, Margin, RichText, Stroke, Ui};

use crate::{
    platform,
    plugins::{PluginConfig, Registry, diagnostics_tail},
};

use super::super::AMBER;
use super::{
    CYAN, DIM, ISLAND_FIELD, MINT, MUTED, RIM_SOFT, TEXT, primary_button, row_divider,
    secondary_button, section_card, status_banner,
};

pub enum PluginSettingsAction {
    Reload,
    CredentialsChanged,
}

pub struct PluginSettings {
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
        self.notice = Some(
            match self.config.save_api_key(&self.api_key) {
                Ok(()) => {
                    registry.refresh_workers(Some(&["translation"]));
                    self.saved_key = self.api_key.trim().into();
                    self.api_key.clone_from(&self.saved_key);
                    Ok("已保存翻译密钥，下次翻译将使用新设置。".into())
                }
                Err(error) => Err(format!("无法保存翻译密钥：{error}")),
            },
        );
    }

    pub fn draw_plugins(&mut self, ui: &mut Ui, registry: &Registry) -> Option<PluginSettingsAction> {
        let mut action = None;
        let mut reload_action = |ui: &mut Ui| {
            if secondary_button(ui, "重新加载插件", true).clicked() {
                action = Some(PluginSettingsAction::Reload);
            }
        };

        section_card(
            ui,
            "已加载插件",
            Some("查看当前可用的扩展插件与注册命令数量。"),
            Some(&mut reload_action),
            |ui| {
                let mut loaded = registry.loaded_plugins().peekable();
                if loaded.peek().is_none() {
                    ui.label(RichText::new("当前没有已加载插件").size(12.5).color(MUTED));
                    return;
                }
                for (index, (id, commands)) in loaded.enumerate() {
                    if index > 0 {
                        row_divider(ui);
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(id).size(13.5).strong().color(TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            badge_pill(ui, &format!("{commands} 个命令"), CYAN);
                            badge_pill(ui, "已加载", MINT);
                        });
                    });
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
                    let enter_save =
                        input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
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
                if let Some(notice) = &self.notice {
                    ui.add_space(10.0);
                    match notice {
                        Ok(message) => status_banner(ui, Ok(message.as_str())),
                        Err(message) => status_banner(ui, Err(message.as_str())),
                    }
                }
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
                            if copied { "已复制路径" } else { "复制路径" },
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
        let log_snapshot = self.log.as_ref().ok().filter(|log| !log.is_empty()).cloned();
        let now_secs = ui.input(|i| i.time);
        let copied_log = now_secs < self.copied_log_until;
        let mut copy_clicked = false;
        let mut copy_action = |ui: &mut Ui| {
            let can_copy = log_snapshot.is_some();
            if secondary_button(ui, if copied_log { "已复制日志" } else { "复制日志" }, can_copy)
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
                                            RichText::new(log)
                                                .size(11.5)
                                                .monospace()
                                                .color(MUTED),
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
