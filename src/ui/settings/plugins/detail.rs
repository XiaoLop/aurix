use super::*;
impl PluginSettings {
    pub(super) fn detail(
        &mut self,
        ui: &mut Ui,
        registry: &Registry,
        d: &Discovery,
    ) -> Option<PluginSettingsAction> {
        let mut action = None;
        let info = registry.details(d);
        let id = d.id.as_deref().unwrap_or("未知 ID");
        let path = d.directory.to_string_lossy();

        let title = info.as_ref().map_or(id, |i| i.name);
        trailing_row(ui, RichText::new(title).size(17.).strong(), |ui| {
            ui.menu_button("更多", |ui| {
                if let Some(i) = &info {
                    if !i.disabled
                        && !self.dirty()
                        && ui
                            .button(if i.paused { "重试" } else { "重启插件" })
                            .clicked()
                    {
                        action = Some(PluginSettingsAction::Restart(id.into()));
                        ui.close();
                    }
                    if secondary_button(ui, "读取最近日志", true).clicked() {
                        let tail = self
                            .log_path
                            .as_deref()
                            .and_then(Path::parent)
                            .map(|data| crate::plugins::plugin_log(data, id))
                            .map_or_else(
                                || "数据目录不可用".into(),
                                |path| match diagnostics_tail(&path) {
                                    Ok(log) if log.is_empty() => "暂无运行诊断。".into(),
                                    Ok(log) => {
                                        registry.redact_diagnostics(&self.legacy.redact(&log))
                                    }
                                    Err(e) => format!("读取失败：{e}"),
                                },
                            );
                        ui.close();
                        self.selected_log = Some((id.to_owned(), tail));
                    }
                }
                match d.source {
                    Source::Installed => self.packages.controls(ui, id),
                    Source::Development if !self.dirty() => {
                        if ui
                            .button(RichText::new("解除关联").color(super::super::CORAL))
                            .clicked()
                        {
                            action =
                                Some(PluginSettingsAction::Directory(d.directory.clone(), false));
                            ui.close();
                        }
                    }
                    _ => {}
                }
            });
        });
        let source = match d.source {
            Source::BuiltIn => "内置",
            Source::Development => "开发目录",
            Source::Installed => "已安装",
        };
        if let Some(i) = &info {
            ui.horizontal(|ui| {
                let (status, color) = if i.paused {
                    ("已暂停", super::super::CORAL)
                } else if i.disabled {
                    ("已禁用", MUTED)
                } else if i.pending.is_some() || self.needs_translation_key(id, i.prefs) {
                    ("待配置", AMBER)
                } else {
                    ("已启用", MINT)
                };
                aurix_plugin_sdk::theme::badge(ui, status, color);
                let meta = format!("v{}   ·   {}   ·   {}", i.version, source, i.commands.first().map_or(id, |c| c.0));
                ui.add(egui::Label::new(RichText::new(&meta).size(12.).color(MUTED)).truncate())
                    .on_hover_text(format!("{meta}\n{id}"));
            });
        }
        super::super::hairline(ui);
        if let Some((selected, text)) = &self.selected_log
            && selected == id
        {
            if ui.small_button("关闭日志").clicked() {
                self.selected_log = None;
            } else {
                egui::ScrollArea::vertical()
                    .max_height(128.0)
                    .show(ui, |ui| {
                        ui.monospace(text);
                    });
            }
        }
        if let Some(error) = &d.error {
            status_banner(ui, Err(error));
        }
        if info
            .as_ref()
            .is_some_and(|i| i.pending.is_some() || self.needs_translation_key(id, i.prefs))
        {
            ui.colored_label(
                AMBER,
                info.as_ref()
                    .and_then(|i| i.pending.as_deref())
                    .unwrap_or("请配置火山引擎或 Azure 翻译密钥。"),
            );
        }
        if let Some(i) = &info {
            let configurable = i.prefs.error.is_some()
                || !i.fields.is_empty()
                || !i.permissions.is_empty()
                || d.source != Source::BuiltIn;
            if configurable {
                if !i.fields.is_empty() {
                    ui.strong("配置");
                }
                action = self.edit(ui, registry, d, false).or(action);
            }
            if i.paused {
                status_banner(ui, Err("一分钟内进程异常退出三次，已暂停调用。"));
            }
            egui::CollapsingHeader::new(RichText::new("插件信息").strong())
                .icon(style::disclosure)
                .default_open(!configurable)
                .show_unindented(ui, |ui| {
                    info_row(ui, "标识", id);
                    info_row(ui, "目录", path.as_ref());
                    for (key, title, words, desc) in &i.commands {
                        super::super::hairline(ui);
                        info_row(ui, "命令", &format!("{title}  ·  {key}"));
                        if !desc.is_empty() {
                            info_row(ui, "说明", desc);
                        }
                        if !words.is_empty() {
                            info_row(ui, "关键词", &words.join("、"));
                        }
                    }
                });
        } else {
            info_row(ui, "目录", path.as_ref());
        }
        if info.is_none() && ui.button("重试").clicked() {
            action = Some(PluginSettingsAction::Reload);
        }
        action
    }
    pub(super) fn edit(
        &mut self,
        ui: &mut Ui,
        registry: &Registry,
        d: &Discovery,
        secrets: bool,
    ) -> Option<PluginSettingsAction> {
        let i = registry.details(d)?;
        let id = d.id.as_ref()?;
        let revision = registry.revision();
        if self.editor.as_ref().is_none_or(|e| {
            !e.dirty && (e.id != *id || e.revision != revision || e.secrets != secrets)
        }) {
            self.editor = Some(Editor {
                id: id.clone(),
                revision,
                draft: i.prefs.draft(i.fields),
                secrets,
                pending: i.pending.is_some(),
                ..Default::default()
            });
        }
        let editor = self.editor.as_mut()?;
        if editor.revision != revision || editor.id != *id || editor.secrets != secrets {
            status_banner(ui, Err("插件已变更，旧配置无法保存。"));
            if ui.button("重新加载").clicked() {
                self.navigate(Destination::Select(d.directory.clone()));
            }
            return None;
        }
        editor.draw(ui, i.fields, i.permissions, i.prefs, d.source, &self.legacy)
    }
}

fn info_row(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(56., 0.),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(56.);
                ui.label(RichText::new(label).size(12.5).color(MUTED));
            },
        );
        ui.add(
            egui::Label::new(RichText::new(value).size(12.5))
                .wrap()
                .selectable(true),
        );
    });
}
