use super::*;
impl PluginSettings {
    pub(super) fn developer(
        &mut self,
        ui: &mut Ui,
        registry: &Registry,
    ) -> Option<PluginSettingsAction> {
        let mut action = None;
        ui.horizontal(|ui| {
            ui.strong("开发目录");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if secondary_button(
                    ui,
                    if self.linking {
                        "取消"
                    } else {
                        "关联目录"
                    },
                    true,
                )
                .clicked()
                {
                    self.linking = !self.linking;
                    self.trust = false;
                }
            });
        });
        ui.small("模块和资源自动重载。解除关联会保留源文件。");
        if self.linking {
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
                        "Python 无沙箱，可读取本机文件。关联后请在插件详情的「权限管理」中确认执行和自动预览。",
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
        }
        for d in registry
            .discoveries
            .iter()
            .filter(|d| d.source == Source::Development)
        {
            row_divider(ui);
            ui.push_id(&d.directory, |ui| {
                ui.horizontal(|ui| {
                    let label = registry.details(d).map_or("未加载", |i| i.name);
                    row_label(
                        ui,
                        [ui.available_width() - 100., 28.],
                        egui::Label::new(RichText::new(label).strong()).truncate(),
                    )
                    .on_hover_text(label);
                    if ui
                        .button(RichText::new("解除关联").color(super::super::CORAL))
                        .clicked()
                    {
                        action = Some(PluginSettingsAction::Directory(d.directory.clone(), false));
                    }
                });
                let path = d.directory.to_string_lossy();
                ui.add(
                    egui::Label::new(RichText::new(path.as_ref()).small().color(MUTED)).truncate(),
                )
                .on_hover_text(path.as_ref());
                if let Some(error) = &d.error {
                    status_banner(ui, Err(error));
                }
            });
        }
        action
    }
}
