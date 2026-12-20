use super::*;
use serde_json::Value;
#[derive(Default)]
pub(super) struct Editor {
    pub id: String,
    pub revision: u64,
    pub draft: Draft,
    pub dirty: bool,
    pub valid: bool,
    pub secrets: bool,
    pub pending: bool,
    pub confirm_reset: bool,
    pub numbers: std::collections::HashMap<String, String>,
}
impl Editor {
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        fields: &[Field],
        permissions: &[String],
        prefs: &State,
        source: Source,
        legacy: &Legacy,
    ) -> Option<PluginSettingsAction> {
        let d = &mut self.draft;
        ui.spacing_mut().text_edit_width = ui.available_width() - 2. * f32::from(aurix_plugin_sdk::theme::FIELD_PADDING);
        if let Some(error) = &prefs.error {
            status_banner(ui, Err(error));
        }
        if self.id == "translation" && !prefs.migrated() && legacy.present() {
            ui.label("旧配置预览 · 迁移后旧文件仍可能包含明文。保存新设置后停止读取旧值。");
            for (label, v) in [
                ("火山引擎", &legacy.volcano),
                ("Azure", &legacy.azure),
                ("区域", &legacy.region),
            ] {
                ui.small(format!(
                    "{label} · {}",
                    match v {
                        None => "未设置",
                        Some(s) if s.is_empty() => "已清空",
                        _ => "已配置",
                    }
                ));
            }
            if secondary_button(ui, "确认迁移旧配置", !self.dirty).clicked() {
                let mut draft = prefs.draft(fields);
                legacy.apply(&mut draft);
                return Some(PluginSettingsAction::Save(
                    self.id.clone(),
                    self.revision,
                    draft,
                ));
            }
        }
        let mut valid = true;
        for f in fields {
            if self.secrets && f.kind != Type::Secret {
                continue;
            }
            ui.push_id(&f.key, |ui| {
                ui.spacing_mut().item_spacing.y = 6.;
                let k = &f.key;
                ui.label(format!("{}{}", f.label, if f.required { " *" } else { "" }));
                match f.kind {
                    Type::Secret => {
                        let clear = d.clear.contains(k);
                        let value = d.edits.entry(k.clone()).or_default();
                        self.dirty |= ui
                            .add_enabled(
                                !clear,
                                field(value).password(true).hint_text(
                                    RichText::new(if prefs.has_secret(k) {
                                        "已保存，留空保留"
                                    } else {
                                        "未配置"
                                    })
                                    .color(MUTED),
                                ),
                            )
                            .changed();
                        if prefs.has_secret(k)
                            && ui
                                .small_button(if clear {
                                    "撤销清除"
                                } else {
                                    "清除此密钥"
                                })
                                .clicked()
                        {
                            self.dirty = true;
                            if clear {
                                d.clear.remove(k);
                            } else {
                                d.clear.insert(k.clone());
                                value.clear();
                            }
                        }
                    }
                    Type::Boolean => {
                        let mut v = d.values.get(k).and_then(Value::as_bool).unwrap_or(false);
                        self.dirty |= style::checkbox(ui, &mut v, "开启").changed();
                        d.values.insert(k.clone(), v.into());
                    }
                    Type::Number => {
                        let s = self.numbers.entry(k.clone()).or_insert_with(|| {
                            d.values.get(k).map(Value::to_string).unwrap_or_default()
                        });
                        let response = ui.add(field(s));
                        self.dirty |= response.changed();
                        if s.trim().is_empty() {
                            d.values.remove(k);
                        } else if let Ok(n) = serde_json::from_str::<serde_json::Number>(s) {
                            d.values.insert(k.clone(), Value::Number(n));
                        } else {
                            valid = false;
                            let error = super::super::CORAL;
                            ui.painter().rect_stroke(response.rect, 8, Stroke::new(1.0_f32, error), egui::StrokeKind::Inside);
                            ui.label(RichText::new("请输入有效数字").size(12.).color(error));
                        }
                    }
                    Type::String | Type::Textarea => {
                        let mut s = d
                            .values
                            .get(k)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        if f.kind == Type::String {
                            self.dirty |= ui.add(field(&mut s)).changed();
                        } else {
                            self.dirty |= ui
                                .add(
                                    egui::TextEdit::multiline(&mut s)
                                        .desired_rows(4)
                                    .margin(Margin::symmetric(12, 8)),
                                )
                                .changed();
                        }
                        d.values.insert(k.clone(), s.into());
                    }
                    Type::Select => {
                        let mut selected = d
                            .values
                            .get(k)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let before = selected.clone();
                        style::combo(k, ui.available_width())
                            .selected_text(
                                f.options
                                    .iter()
                                    .find(|o| o.value == selected)
                                    .map_or("请选择", |o| o.label.as_str()),
                            )
                            .show_ui(ui, |ui| {
                                if !f.required {
                                    ui.selectable_value(&mut selected, String::new(), "未设置");
                                }
                                for o in &f.options {
                                    ui.selectable_value(&mut selected, o.value.clone(), &o.label);
                                }
                            });
                        self.dirty |= before != selected;
                        if selected.is_empty() {
                            d.values.remove(k);
                        } else {
                            d.values.insert(k.clone(), selected.into());
                        }
                    }
                    Type::Multiselect => {
                        let mut list = d
                            .values
                            .get(k)
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        for o in &f.options {
                            let mut checked = list.iter().any(|v| v == &o.value);
                            if style::checkbox(ui, &mut checked, &o.label).changed() {
                                self.dirty = true;
                                if checked {
                                    list.push(o.value.clone().into())
                                } else {
                                    list.retain(|v| v != &o.value)
                                }
                            }
                        }
                        d.values.insert(k.clone(), Value::Array(list));
                    }
                }
                if let Some(name) = &f.env {
                    let mut mapped = d.mappings.get(k) == Some(name);
                    if style::checkbox(ui, &mut mapped, format!("兼容旧代码，传入环境变量 {name}"))
                        .changed()
                    {
                        self.dirty = true;
                        if mapped {
                            d.mappings.insert(k.clone(), name.clone());
                        } else {
                            d.mappings.remove(k);
                        }
                    }
                }
            });
        }
        if !self.secrets && (!permissions.is_empty() || source != Source::BuiltIn) {
            egui::CollapsingHeader::new("权限管理")
                .id_salt((&self.id, self.pending))
                .icon(style::disclosure)
                .default_open(self.pending)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(
                            "Python 无沙箱，可直接访问系统。以下授权仅限制宿主提供的操作。",
                        )
                        .color(AMBER),
                    );
                    for name in (source != Source::BuiltIn)
                        .then_some("execute")
                        .into_iter()
                        .chain(permissions.iter().map(String::as_str))
                    {
                        let mut enabled = d.grants.contains(name);
                        let label = match name {
                            "execute" => "信任此来源并允许运行和自动预览",
                            "network" => "网络访问",
                            "clipboard.read" => "读取剪贴板",
                            "clipboard.write" => "写入剪贴板",
                            "files.read" => "读取文件",
                            "files.write" => "写入文件",
                            "window" => "前台窗口信息",
                            "storage" => "私有存储",
                            "notification" => "通知",
                            _ => name,
                        };
                        if style::checkbox(ui, &mut enabled, label).changed() {
                            self.dirty = true;
                            if enabled {
                                d.grants.insert(name.into());
                            } else {
                                d.grants.remove(name);
                            }
                        }
                    }
                });
        }
        self.valid = valid && prefs.error.is_none();
        if !d.clear.is_empty() {
            ui.colored_label(AMBER, "保存后将清除已标记的密钥。");
        }
        let label = if d.clear.is_empty() {
            "保存更改"
        } else {
            "确认清除并保存"
        };
        let save = ui
            .horizontal_wrapped(|ui| {
                if !self.secrets && secondary_button(ui, "恢复默认", true).clicked() {
                    self.confirm_reset = true;
                }
                let enabled = self.valid && self.dirty;
                if d.clear.is_empty() {
                    primary_button(ui, label, enabled).clicked()
                } else {
                    style::danger_button(ui, label, enabled).clicked()
                }
            })
            .inner;
        if save {
            return Some(PluginSettingsAction::Save(
                self.id.clone(),
                self.revision,
                d.clone(),
            ));
        }
        if self.confirm_reset {
            ui.label("确认恢复默认并清除此插件已保存的密钥和自定义授权？");
            if style::danger_button(ui, "确认恢复", true).clicked() {
                return Some(PluginSettingsAction::Save(
                    self.id.clone(),
                    self.revision,
                    Draft {
                        reset: true,
                        ..Default::default()
                    },
                ));
            }
            if secondary_button(ui, "取消", true).clicked() {
                self.confirm_reset = false;
            }
        }
        None
    }
}

#[test]
fn a3_editor_renders_all_types_without_submitting() {
    let fields: Vec<Field> = serde_json::from_value(serde_json::json!([
    {"key":"name","type":"string","label":"Name"},
    {"key":"notes","type":"textarea","label":"Notes"},
    {"key":"enabled","type":"boolean","label":"Enabled"},
    {"key":"count","type":"number","label":"Count","default":2},
    {"key":"mode","type":"select","label":"Mode","options":[{"label":"A","value":"a"}]},
    {"key":"tags","type":"multiselect","label":"Tags","options":[{"label":"B","value":"b"}]},
    {"key":"token","type":"secret","label":"Token","env":"SERVICE_TOKEN"}
    ]))
    .unwrap();
    let state = State::default();
    let mut editor = Editor {
        draft: state.draft(&fields),
        ..Default::default()
    };
    let _ = egui::Context::default().run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            assert!(
                editor
                    .draw(
                        ui,
                        &fields,
                        &["network".into()],
                        &state,
                        Source::Development,
                        &Legacy::default()
                    )
                    .is_none()
            );
        });
    });
    assert!(editor.draft.edits["token"].is_empty());
    assert!(editor.draft.grants.is_empty());
    assert_eq!(editor.numbers["count"], "2");
}
