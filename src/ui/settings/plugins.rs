use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use eframe::egui::{self, Ui};

use crate::plugins::{PluginConfig, Registry, diagnostics_tail};

use super::{CORAL, MINT, MUTED};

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
    notice: Option<Result<String, String>>,
    log: Result<String, String>,
}

impl PluginSettings {
    pub fn new(data_dir: Option<&Path>, resource_root: &Path) -> Self {
        Self {
            config: PluginConfig::new(data_dir, resource_root),
            log_path: data_dir.map(|path| path.join("plugins.log")),
            last_read: None,
            api_key: String::new(),
            saved_key: String::new(),
            notice: None,
            log: Ok(String::new()),
        }
    }

    pub fn opened(&mut self) {
        self.last_read = None;
        self.notice = None;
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
            Err("无法重新加载插件。请查看最近诊断。".into())
        } else if diagnostics > 0 {
            Ok(format!("已重新加载插件，共 {diagnostics} 条诊断。"))
        } else {
            Ok("已重新加载插件。".into())
        });
    }

    pub fn save_credentials(&mut self, registry: &mut Registry) {
        self.notice = Some(
            match registry.save_translation_key(&self.config, &self.api_key) {
                Ok(()) => {
                    self.saved_key = self.api_key.trim().into();
                    self.api_key.clone_from(&self.saved_key);
                    Ok("已保存翻译密钥，下次翻译将使用新设置。".into())
                }
                Err(error) => Err(format!("无法保存翻译密钥：{error}")),
            },
        );
    }

    pub fn draw(&mut self, ui: &mut Ui, registry: &Registry) -> Option<PluginSettingsAction> {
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
        ui.strong("插件与密钥");
        let mut action = None;
        if ui.button("重新加载插件").clicked() {
            action = Some(PluginSettingsAction::Reload);
        }
        let mut loaded = registry.loaded_plugins().peekable();
        if loaded.peek().is_none() {
            ui.colored_label(MUTED, "当前没有已加载插件");
        }
        for (id, commands) in loaded {
            ui.label(format!("{id} · 已加载 · {commands} 个命令"));
        }
        ui.add_space(8.0);
        ui.label("火山引擎翻译 API Key");
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.api_key)
                    .password(true)
                    .desired_width(300.0),
            );
            if ui.button("保存密钥").clicked() {
                action = Some(PluginSettingsAction::CredentialsChanged);
            }
        });
        ui.colored_label(MUTED, self.config.write_path().display().to_string());
        match &self.notice {
            Some(Ok(message)) => {
                ui.colored_label(MINT, message);
            }
            Some(Err(message)) => {
                ui.colored_label(CORAL, message);
            }
            None => {}
        }
        ui.add_space(8.0);
        ui.strong("最近诊断");
        match &self.log {
            Ok(log) if !log.is_empty() => {
                ui.add(egui::Label::new(log).wrap());
            }
            Ok(_) => {
                ui.colored_label(MUTED, "暂无插件诊断");
            }
            Err(error) => {
                ui.colored_label(CORAL, format!("无法读取 plugins.log：{error}"));
            }
        }
        action
    }
}

fn redact(log: &str, key: &str) -> String {
    if key.is_empty() {
        log.to_owned()
    } else {
        log.replace(key, "[密钥已隐藏]")
    }
}
