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
        let state = self.state(registry, d);
        ui.heading(info.as_ref().map_or(id, |i| i.name));
        if let Some(i) = &info {
            ui.small(format!("v{} · {:?}", i.version, d.source));
        }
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
                    } else if let Some(save) =
                        editor.draw(ui, i.fields, i.permissions, i.prefs, d.source, &self.legacy)
                    {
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
                                Ok(log) if log.is_empty() => "暂无运行诊断。".into(),
                                Ok(log) => registry.redact_diagnostics(&self.legacy.redact(&log)),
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
                    ui.label(RichText::new(format!("{title}  ·  {key}")).color(TEXT));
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
                if secondary_button(ui, if i.disabled { "启用" } else { "禁用" }, true).clicked()
                {
                    action = Some(PluginSettingsAction::Toggle(id.into(), i.disabled));
                }
                if !i.disabled
                    && secondary_button(ui, if i.paused { "重试" } else { "重启" }, true).clicked()
                {
                    action = Some(PluginSettingsAction::Restart(id.into()));
                }
            } else if secondary_button(ui, "重试", true).clicked() {
                action = Some(PluginSettingsAction::Reload);
            }
            if d.source == Source::Installed {
                self.packages.controls(ui, id);
            }
            if d.source == Source::Development && secondary_button(ui, "解除关联", true).clicked()
            {
                action = Some(PluginSettingsAction::Directory(d.directory.clone(), false));
            }
        });

        action
    }
}
