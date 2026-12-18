use super::*;
impl PluginSettings {
    pub(super) fn secrets(
        &mut self,
        ui: &mut Ui,
        registry: &Registry,
    ) -> Option<PluginSettingsAction> {
        let mut action = None;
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
            if ui
                .add_enabled(
                    !self.dirty(),
                    egui::RadioButton::new(active, format!("{name} ({id}){suffix}")),
                )
                .on_disabled_hover_text("请先保存或取消编辑")
                .clicked()
                && (!active || !saved)
            {
                action = Some(PluginSettingsAction::Provider(id.to_owned()));
            }
        }

        row_divider(ui);
        let mut any = false;
        for d in &registry.discoveries {
            let Some(i) = registry.details(d) else {
                continue;
            };
            if !i.fields.iter().any(|f| f.kind == Type::Secret) {
                continue;
            }
            any = true;
            ui.push_id(&d.directory, |ui| {
                let expanded = self.in_detail && self.selected.as_ref() == Some(&d.directory);
                ui.horizontal(|ui| {
                    let title = row_label(
                        ui,
                        [ui.available_width() - 76., 26.],
                        egui::Label::new(RichText::new(i.name).strong()).truncate(),
                    );
                    title.on_hover_text(i.name);
                    if secondary_button(ui, if expanded { "收起" } else { "编辑" }, true).clicked()
                    {
                        self.navigate(if expanded {
                            Destination::Back
                        } else {
                            Destination::Select(d.directory.clone())
                        });
                    }
                });
                if expanded {
                    action = self.edit(ui, registry, d, true).or(action.take());
                } else {
                    if d.id.as_deref() == Some("translation")
                        && !i.prefs.migrated()
                        && self.legacy.present()
                    {
                        ui.colored_label(AMBER, "检测到旧配置，编辑时可迁移。");
                    }
                    if let Some(err) = &i.prefs.error {
                        status_banner(ui, Err(err));
                    }
                    for f in i.fields.iter().filter(|f| f.kind == Type::Secret) {
                        ui.horizontal(|ui| {
                            row_label(
                                ui,
                                [ui.available_width() - 80., 22.],
                                egui::Label::new(&f.label).truncate(),
                            )
                            .on_hover_text(&f.label);
                            let status = if i.prefs.error.is_some() {
                                "不可用"
                            } else if i.prefs.has_secret(&f.key) {
                                "已配置"
                            } else {
                                "未配置"
                            };
                            ui.colored_label(
                                if status == "已配置" {
                                    super::super::MINT
                                } else {
                                    MUTED
                                },
                                status,
                            );
                        });
                    }
                }
                row_divider(ui);
            });
        }
        if !any {
            ui.label("暂无需要配置的密钥");
        }
        action
    }
}
