use super::super::{SettingsCenter, SettingsSection};
use super::*;
use egui::{Context, Event, FullOutput, Modifiers, Pos2, Rect, vec2};

struct Page {
    ctx: Context,
    center: SettingsCenter,
    plugins: PluginSettings,
    registry: Registry,
}
impl Page {
    fn new() -> Self {
        let temp = crate::plugins::python::TaskFiles::for_test();
        let (registry, _) = Registry::load_sources(
            &crate::plugins::resource_root().unwrap().join("plugins"),
            crate::plugins::UiRegistry::built_in(),
            vec![],
        );
        let mut plugins = PluginSettings::new(Some(temp.path()), temp.path(), || {});
        plugins.search = "translation".into();
        Self {
            ctx: Context::default(),
            center: SettingsCenter {
                open: true,
                section: SettingsSection::Plugins,
                ..Default::default()
            },
            plugins,
            registry,
        }
    }
    fn frame(&mut self, width: f32, height: f32, scale: f32, events: Vec<Event>) -> FullOutput {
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
                if section == SettingsSection::Plugins {
                    assert!(p.draw_plugins(ui, &self.registry).is_none());
                }
            });
        })
    }
    fn draw(&mut self, events: Vec<Event>) -> FullOutput {
        self.frame(920., 640., 1., events)
    }
    fn click(&mut self, label: &str) {
        self.draw(vec![]);
        let frame = self.draw(vec![]);
        let pos = position(&frame, label).unwrap_or_else(|| panic!("missing {label}"));
        self.draw(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.draw(vec![Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Modifiers::NONE,
            }]);
        }
    }
}
fn position(frame: &FullOutput, label: &str) -> Option<Pos2> {
    frame.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
        _ => None,
    })
}
#[test]
fn responsive_plugin_page_preserves_selected_editor() {
    let mut page = Page::new();
    page.click("翻译");
    for (w, h, narrow) in [
        (920., 640., false),
        (580., 420., true),
        (760., 560., true),
        (1200., 800., false),
    ] {
        for scale in [1., 1.25, 1.5, 2.] {
            let frame = page.frame(w, h, scale, vec![]);
            assert_eq!(page.plugins.narrow, narrow);
            assert_eq!(page.plugins.editor.as_ref().unwrap().id, "translation");
            for label in [
                "插件管理",
                "密钥管理",
                "开发者",
                "导入插件",
                "更多",
                "火山引擎 API Key",
            ] {
                let pos = position(&frame, label)
                    .unwrap_or_else(|| panic!("{w} {scale} missing {label}"));
                assert!(pos.x < w && pos.y < h, "{w} {scale} {label} {pos:?}");
            }
        }
    }
}
#[test]
fn secret_navigation_keeps_draft_until_confirmed() {
    let mut page = Page::new();
    page.click("密钥管理");
    page.click("编辑");
    let frame = page.draw(vec![]);
    assert!(position(&frame, "Azure 区域").is_none());
    let e = page.plugins.editor.as_mut().unwrap();
    assert!(e.secrets);
    page.click("未配置");
    let frame = page.draw(vec![Event::Text("synthetic-secret".into())]);
    assert_eq!(
        page.plugins.editor.as_ref().unwrap().draft.edits["volcanoKey"],
        "synthetic-secret"
    );
    assert!(!frame.shapes.iter().any(
        |s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().contains("synthetic-secret"))
    ));
    page.click("开发者");
    assert!(page.plugins.dirty());
    page.click("取消");
    assert!(page.plugins.tab == Tab::Secrets && page.plugins.dirty());
    page.click("开发者");
    page.click("放弃更改");
    assert!(page.plugins.tab == Tab::Developer && page.plugins.editor.is_none());
}
#[test]
fn dirty_close_and_failed_save_preserve_editor() {
    let mut page = Page::new();
    page.click("翻译");
    page.draw(vec![]);
    page.plugins.editor.as_mut().unwrap().dirty = true;
    page.draw(vec![Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert!(page.center.is_open() && page.plugins.destination.is_some());
    page.plugins.saved(Err("test".into()));
    assert!(page.plugins.destination.is_none() && page.plugins.dirty());
    page.plugins.leave(None);
    page.plugins.saved(Ok(()));
    page.draw(vec![]);
    assert!(!page.center.is_open());
}

#[test]
fn fifty_long_paths_filter_and_return_from_narrow_detail() {
    let mut page = Page::new();
    page.plugins.search.clear();
    for n in 0..50 {
        page.registry.discoveries.push(Discovery {
            source: Source::Development,
            id: Some(format!("broken-{n}")),
            directory: PathBuf::from(format!("{}-{n}", "开发目录".repeat(40))),
            error: Some("目录不可用".into()),
        });
    }
    page.frame(580., 420., 1., vec![]);
    page.plugins.filter = 3;
    page.plugins.search = "en-49".into();
    page.click("broken-49");
    let frame = page.frame(580., 420., 1., vec![]);
    assert!(position(&frame, "返回列表").is_some());
    assert!(position(&frame, "目录不可用").is_some());
    page.plugins.escape();
    let frame = page.frame(580., 420., 1., vec![]);
    assert!(position(&frame, "broken-49").is_some());
    assert!(page.center.is_open());
}

#[test]
fn stale_edit_cannot_replace_newer_configuration() {
    let mut page = Page::new();
    page.click("翻译");
    page.draw(vec![]);
    let editor = page.plugins.editor.as_mut().unwrap();
    editor.dirty = true;
    editor.revision = editor.revision.wrapping_add(1);
    let frame = page.draw(vec![]);
    assert!(position(&frame, "插件已变更，旧配置无法保存。").is_some());
    assert!(position(&frame, "保存更改").is_none());
    assert!(page.plugins.dirty());
}
