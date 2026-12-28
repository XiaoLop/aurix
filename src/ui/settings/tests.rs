use super::*;
use crate::plugins::Registry;
use egui::{Event, FullOutput, Pos2};

const COMBO: &str = "Ctrl+Alt+Shift+Win+Backspace";
pub(super) struct Page {
    db: Settings,
    files: crate::files::Index,
    appearance: AppearanceSettings,
    shelf: crate::ui::Shelf,
    keys: ShortcutSettings,
    bounds: Rect,
    pub(super) ctx: Context,
    pub(super) center: SettingsCenter,
    pub(super) plugins: PluginSettings,
    pub(super) registry: Registry,
}
impl Page {
    pub(super) fn new() -> Self {
        let temp = crate::plugins::python::TaskFiles::for_test();
        let (registry, _) = Registry::load_sources(
            &crate::plugins::resource_root().unwrap().join("plugins"),
            crate::plugins::UiRegistry::built_in(),
            vec![],
        );
        let plugins = PluginSettings::new(Some(temp.path()), temp.path(), || {});
        let mut shelf = crate::ui::Shelf::default();
        shelf.tools.sync(&registry);
        Self {
            ctx: Context::default(),
            db: Settings::open(":memory:".into()).unwrap(),
            files: Default::default(),
            appearance: AppearanceSettings::load(None),
            shelf,
            keys: ShortcutSettings {
                recorder: Default::default(),
                fields: [(COMBO.into(), None), ("Alt+Shift+D".into(), None)],
            },
            bounds: Rect::NOTHING,
            center: SettingsCenter {
                open: true,
                section: SettingsSection::Plugins,
                ..Default::default()
            },
            plugins,
            registry,
        }
    }
    pub(super) fn frame(
        &mut self,
        width: f32,
        height: f32,
        scale: f32,
        events: Vec<Event>,
    ) -> FullOutput {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, height))),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(scale);
        self.ctx.run(input, |ctx| {
            self.center.show(ctx, &mut self.plugins, |ui, section, p| {
                self.bounds = ui.max_rect();
                match section {
                    SettingsSection::Update => update::draw(ui, None),
                    SettingsSection::General => {
                        self.files.settings(ui, Some(&mut self.db));
                        self.appearance.draw(ui, Some(&mut self.db));
                    }
                    SettingsSection::Tools => self.shelf.tools.settings(ui, Some(&mut self.db)),
                    SettingsSection::Shortcuts => self.keys.bindings(ui, true, |_, _| Ok(())),
                    SettingsSection::Diagnostics => p.draw_diagnostics(
                        ui,
                        &self.registry,
                        Ok(std::path::Path::new(
                            r"C:\Users\Aurix\AppData\Roaming\AURIX",
                        )),
                    ),
                    SettingsSection::Plugins => {
                        assert!(p.draw_plugins(ui, &self.registry).is_none())
                    }
                }
            });
        })
    }
    pub(super) fn draw(&mut self, events: Vec<Event>) -> FullOutput {
        self.frame(920., 640., 1., events)
    }
    pub(super) fn click(&mut self, label: &str) {
        self.click_output(label);
    }
    pub(super) fn click_output(&mut self, label: &str) -> FullOutput {
        self.draw(vec![]);
        let frame = self.draw(vec![]);
        let pos = position(&frame, label).unwrap_or_else(|| panic!("missing {label}"));
        self.draw(vec![Event::PointerMoved(pos)]);
        let button = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        self.draw(vec![button(true)]);
        self.draw(vec![button(false)])
    }
}
pub(super) fn position(frame: &FullOutput, label: &str) -> Option<Pos2> {
    frame.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect().center()),
        _ => None,
    })
}
pub(super) fn control_rect(frame: &FullOutput, label: &str) -> Rect {
    let center = position(frame, label).unwrap_or_else(|| panic!("missing {label}"));
    frame
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(r) if r.rect.contains(center) && r.rect.height() > 15. => {
                Some(r.rect)
            }
            _ => None,
        })
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap_or_else(|| panic!("missing frame for {label}"))
}

#[test]
fn minimizing_preserves_each_settings_section() {
    let mut page = Page::new();
    for section in SettingsSection::ALL {
        page.center.open = true;
        page.center.section = section;
        crate::ui::minimize_panel(&page.ctx, egui::ViewportId::ROOT);
        page.draw(vec![]);
        assert!(page.center.is_open() && page.center.section == section, "{}", section.title());
    }
}

#[test]
fn settings_controls_align_across_sizes_and_scales() {
    use SettingsSection::*;
    let mut page = Page::new();
    crate::ui::configure(&page.ctx);
    page.ctx.style_mut(|s| s.animation_time = 0.);
    for section in [General, Shortcuts, Tools, Diagnostics, Update] {
        page.center.section = section;
        if section == General {
            page.click("文件搜索");
        }
        for size in [
            MIN_WINDOW_SIZE,
            vec2(760., 560.),
            WINDOW_SIZE,
            vec2(1200., 800.),
        ] {
            for scale in [1., 1.25, 1.5, 2.] {
                page.frame(size.x, size.y, scale, vec![]);
                let frame = page.frame(size.x, size.y, scale, vec![]);
                let aligned = |a: f32, b: f32| {
                    assert!(
                        (a - b).abs() <= 1.1,
                        "{} {size:?} {scale}x: {a} vs {b}",
                        section.title()
                    )
                };
                let control = |label: &str| {
                    let rect = control_rect(&frame, label);
                    aligned(rect.height(), style::CONTROL_HEIGHT);
                    assert!(
                        rect.right() <= size.x && rect.bottom() <= size.y,
                        "{label} {rect:?}"
                    );
                    rect
                };
                // File search is a full-width disclosure; grouped controls align to the card inset.
                let bounds = if section == General {
                    page.bounds
                } else {
                    page.bounds - aurix_plugin_sdk::theme::card().total_margin()
                };
                match section {
                    General | Shortcuts => {
                        let first = control(if section == General {
                            "添加目录"
                        } else {
                            "修改"
                        });
                        let last = control(if section == General {
                            "刷新索引"
                        } else {
                            "恢复默认"
                        });
                        aligned(last.right(), bounds.right());
                        aligned(first.center().y, last.center().y);
                        assert!(first.right() < last.left());
                        if section == General {
                            let field = control("目录绝对路径");
                            aligned(field.left(), bounds.left());
                            aligned(field.center().y, first.center().y);
                            assert!(field.right() < first.left());
                        } else {
                            aligned(first.left(), bounds.left());
                            let title = position(&frame, "唤起面板").expect("shortcut title");
                            let first_key = control_rect(&frame, "Ctrl");
                            let last_key = control_rect(&frame, "Backspace");
                            assert!(first_key.left() >= bounds.left() - 1.1);
                            assert!(last_key.right() <= bounds.right() + 1.1);
                            if bounds.width() < 380. {
                                assert!(title.y < first_key.top());
                            }
                            assert!(
                                position(&frame, "Ctrl").unwrap().x
                                    < position(&frame, "Backspace").unwrap().x
                            );
                        }
                    }
                    Tools => {
                        let search = control("搜索工具");
                        aligned(search.left(), bounds.left());
                        aligned(search.right(), bounds.right());
                        aligned(control("恢复默认").right(), search.right());
                        aligned(control("移除").right(), search.right());
                        aligned(control_rect(&frame, "截图").left(), search.left());
                        aligned(control_rect(&frame, "取色").right(), search.right());
                    }
                    Diagnostics => {
                        aligned(control("打开目录").left(), bounds.left());
                        aligned(control("复制日志").right(), bounds.right());
                        aligned(
                            control("复制路径").center().y,
                            control("打开目录").center().y,
                        );
                    }
                    Update => aligned(control("检查更新").right(), bounds.right()),
                    Plugins => unreachable!(),
                }
            }
        }
    }
}

#[test]
fn settings_controls_still_apply_and_confirm_changes() {
    let mut page = Page::new();
    page.ctx.style_mut(|s| s.animation_time = 0.);
    page.center.section = SettingsSection::General;
    page.click("文件搜索");
    page.click("添加目录");
    assert!(position(&page.draw(vec![]), "请输入有效且未添加的绝对目录路径").is_some());
    page.click("快捷工具");
    page.click("移除");
    assert!(position(&page.draw(vec![]), "添加").is_some());
    page.click("恢复默认");
    page.click("取消");
    assert!(position(&page.draw(vec![]), "添加").is_some());
    page.click("恢复默认");
    page.click("恢复");
    assert!(position(&page.draw(vec![]), "添加").is_none());
    page.click("全局快捷键");
    page.click("恢复默认");
    assert_eq!(page.keys.fields[0].0, "Alt+X");
    assert_eq!(page.keys.fields[0].1, Some(Ok(())));
    page.click("数据与诊断");
    page.click("复制路径");
    assert!(position(&page.draw(vec![]), "已复制路径").is_some());
}

#[test]
fn shortcut_keycaps_record_on_release_and_allow_cancellation() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOD_CONTROL, VK_CONTROL, VK_ESCAPE, VK_F9,
    };
    let mut page = Page::new();
    crate::ui::configure(&page.ctx);
    page.center.section = SettingsSection::Shortcuts;
    let recorder = page.keys.recorder.clone();
    page.click("Backspace");
    assert!(
        recorder.preview(ShortcutAction::Toggle).is_some(),
        "keycap click"
    );
    assert!(position(&page.draw(vec![]), "请按下组合键…").is_some());
    recorder.simulate(VK_F9, true, 0);
    recorder.simulate(VK_F9, false, 0);
    assert!(
        recorder
            .preview(ShortcutAction::Toggle)
            .unwrap()
            .1
            .is_some()
    );
    recorder.simulate(VK_CONTROL, true, MOD_CONTROL);
    recorder.simulate(VK_F9, true, MOD_CONTROL);
    recorder.simulate(VK_CONTROL, false, 0);
    assert!(position(&page.draw(vec![]), "F9").is_some());
    assert_eq!(page.keys.fields[0].0, COMBO);
    recorder.simulate(VK_F9, false, 0);
    page.draw(vec![]);
    assert_eq!(page.keys.fields[0], ("Ctrl+F9".into(), Some(Ok(()))));
    assert_eq!(page.keys.fields[1].0, "Alt+Shift+D");
    page.click("修改");
    recorder.simulate(VK_ESCAPE, true, 0);
    assert!(recorder.preview(ShortcutAction::Toggle).is_none());
    assert!(page.center.is_open());
    page.click("F9");
    page.click("热键绑定");
    assert!(recorder.preview(ShortcutAction::Toggle).is_none());
    page.click("D");
    recorder.simulate(
        VK_F9,
        true,
        MOD_CONTROL | windows_sys::Win32::UI::Input::KeyboardAndMouse::MOD_SHIFT,
    );
    recorder.simulate(VK_F9, false, 0);
    page.draw(vec![]);
    assert_eq!(page.keys.fields[1].0, "Ctrl+Shift+F9");
    assert_eq!(page.keys.fields[0].0, "Ctrl+F9");
}

#[test]
fn failed_shortcut_save_keeps_displayed_binding() {
    let mut current = COMBO.to_owned();
    let result = apply_shortcut(
        &mut current,
        ShortcutAction::Toggle.default_shortcut(),
        |_| Err("已被占用".into()),
    );
    assert!(result.is_err());
    assert_eq!(current, COMBO);
}

#[test]
fn appearance_switch_and_tool_drag_keep_their_hit_areas() {
    let mut page = Page::new();
    crate::ui::configure(&page.ctx);
    page.center.section = SettingsSection::General;
    let frame = page.draw(vec![]);
    let switches: Vec<Rect> = frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if (r.rect.size() - style::SWITCH_SIZE).length() < 1. => {
                Some(r.rect)
            }
            _ => None,
        })
        .collect();
    assert_eq!(switches.len(), 3);
    let card_body = page.bounds - aurix_plugin_sdk::theme::card().total_margin();
    for r in &switches {
        assert!((r.right() - card_body.right()).abs() < 1.1);
    }
    let label = position(&frame, "显示功能面板").unwrap();
    let help = position(&frame, "在右侧显示快捷工具、常用文件夹和常用文件。").unwrap();
    let pos = switches[0].center();
    assert!((pos.y - (label.y + help.y) / 2.).abs() < 1.5);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    page.draw(vec![Event::PointerMoved(pos)]);
    page.draw(vec![button(pos, true)]);
    page.draw(vec![button(pos, false)]);
    assert!(!Appearance::load(&page.db).unwrap().shelf);

    page.click("快捷工具");
    let frame = page.draw(vec![]);
    let from = control_rect(&frame, "截图").center();
    let to = control_rect(&frame, "OCR").center();
    page.draw(vec![Event::PointerMoved(from)]);
    page.draw(vec![button(from, true)]);
    page.draw(vec![Event::PointerMoved(to)]);
    page.draw(vec![button(to, false)]);
    let slots: Vec<Option<String>> =
        serde_json::from_str(&page.db.get("quick.tools").unwrap().expect("saved slots")).unwrap();
    assert_eq!(slots[0].as_deref(), Some("ocr"));
    assert_eq!(slots[1].as_deref(), Some("capture"));
}

#[test]
fn disabled_switch_has_a_distinct_thumb_and_no_click_target() {
    let ctx = Context::default();
    let mut value = true;
    let frame = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let response = toggle_switch(ui, &mut value, false);
            assert!(!response.enabled());
            assert!(!response.changed());
        });
    });
    let track = frame.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Rect(r) if r.rect.size() == style::SWITCH_SIZE => Some(r.fill),
        _ => None,
    }).expect("switch track");
    let thumb = frame.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Circle(c) => Some(c.fill),
        _ => None,
    }).expect("switch thumb");
    assert_ne!(thumb, track);
    assert!(value);
}
