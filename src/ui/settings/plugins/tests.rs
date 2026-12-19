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

fn control_rect(frame: &FullOutput, label: &str) -> Rect {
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
fn toolbar_and_plugin_controls_share_edges_across_scales() {
    let mut page = Page::new();
    crate::ui::configure(&page.ctx);
    page.plugins.search.clear();
    for (w, h) in [(580., 420.), (760., 560.), (920., 640.), (1200., 800.)] {
        for scale in [1., 1.25, 1.5, 2.] {
            page.frame(w, h, scale, vec![]);
            let frame = page.frame(w, h, scale, vec![]);
            let aligned =
                |a: f32, b: f32| assert!((a - b).abs() <= 1.1, "{w} at {scale}: {a} vs {b}");
            let search = control_rect(&frame, "搜索插件或命令");
            let filter = control_rect(&frame, "全部");
            let scan = control_rect(&frame, "重新扫描");
            let import = control_rect(&frame, "导入插件");
            for rect in [search, filter, scan, import] {
                aligned(rect.height(), CONTROL_HEIGHT);
                assert!(rect.right() <= w && rect.top() >= 0.);
            }
            aligned(filter.left(), search.left());
            aligned(scan.right(), search.right());
            aligned(filter.center().y, scan.center().y);
            aligned(position(&frame, "插件管理").unwrap().y, import.center().y);
            assert!(position(&frame, "开发者").unwrap().x + 24. < import.left());
            if !page.plugins.narrow {
                let more = control_rect(&frame, "更多");
                aligned(more.right(), import.right());
                aligned(more.center().y, search.center().y);
                let row = control_rect(&frame, "计算器");
                aligned(row.left(), search.left());
                aligned(row.right(), search.right());
            }
        }
    }
    page.click("翻译");
    let frame = page.draw(vec![]);
    aligned_editor_field(&frame);
}
fn aligned_editor_field(frame: &FullOutput) {
    let field = control_rect(frame, "未配置");
    let more = control_rect(frame, "更多");
    assert!((field.right() - more.right()).abs() <= 1.1);
    assert!((field.height() - CONTROL_HEIGHT).abs() <= 1.1);
}
