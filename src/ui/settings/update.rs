use super::*;
use crate::updater::{Request, State, Updater, now};

fn elapsed(last: u64) -> String {
    if last == 0 {
        return "尚未检查更新".into();
    }
    let ago = now().saturating_sub(last);
    let time = match ago {
        0..=59 => "刚刚".into(),
        60..=3599 => format!("{} 分钟前", ago / 60),
        3600..=86399 => format!("{} 小时前", ago / 3600),
        _ => format!("{} 天前", ago / 86400),
    };
    format!("上次检查 · {time}")
}

pub(crate) fn draw(ui: &mut Ui, updater: Option<&Updater>) {
    let s = updater.map(Updater::snapshot).unwrap_or_default();
    let repo = option_env!("AURIX_UPDATE_REPO").map(|r| format!("https://github.com/{r}"));
    let action = page(ui, &s, updater.is_some(), repo.as_deref());
    if let Some(u) = updater {
        match action {
            Some(Action::Send(r)) => u.request(r),
            Some(Action::Cancel) => u.cancel(),
            None => {}
        }
    }
}

enum Action {
    Send(Request),
    Cancel,
}

fn page(ui: &mut Ui, s: &State, enabled: bool, repo: Option<&str>) -> Option<Action> {
    let mut action = None;
    section(ui, "AURIX", None, None, |ui| {
        let status = if enabled {
            elapsed(s.last)
        } else if cfg!(feature = "packaged") {
            "此安装包未配置更新源或有效公钥。".into()
        } else {
            "开发版不检查更新。".into()
        };
        setting_row(
            ui,
            concat!("v", env!("CARGO_PKG_VERSION"), "  ·  Windows x64"),
            Some(&status),
            100.,
            |ui| {
                if secondary_button(
                    ui,
                    if s.busy && !s.downloading {
                        "处理中…"
                    } else {
                        "检查更新"
                    },
                    enabled && !s.busy,
                )
                .clicked()
                {
                    action = Some(Action::Send(Request::Check));
                }
            },
        );
        if !s.message.is_empty() {
            ui.add_space(5.);
            ui.add(
                egui::Label::new(RichText::new(&s.message).color(if s.error {
                    CORAL
                } else {
                    MUTED
                }))
                .wrap(),
            );
        }
        if let Some(v) = &s.version {
            hairline(ui);
            let title = if s.downloading {
                "正在下载"
            } else if s.ready {
                "更新已就绪"
            } else {
                "发现新版本"
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{title}  v{v}")).strong().color(MINT));
                if let Some(repo) = repo {
                    ui.hyperlink_to("查看更新内容", format!("{repo}/releases/tag/v{v}"));
                }
            });
            let size = s.size as f32 / 1048576.;
            if s.downloading {
                ui.add(
                    egui::ProgressBar::new(s.progress)
                        .fill(MINT)
                        .show_percentage(),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("{:.1} / {size:.1} MiB", s.progress * size));
                    if secondary_button(ui, "取消下载", true).clicked() {
                        action = Some(Action::Cancel);
                    }
                });
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(150));
            } else if !s.busy {
                let id = ui.make_persistent_id(("confirm-install", v));
                let confirm = s.ready && ui.data(|d| d.get_temp::<bool>(id).unwrap_or_default());
                if confirm {
                    ui.label("请先保存工作。AURIX 将退出，安装完成后自动重启。");
                }
                ui.horizontal_wrapped(|ui| {
                    let label = if confirm {
                        "确认重启并安装".into()
                    } else if s.ready {
                        "重启并更新".into()
                    } else {
                        format!("下载更新 · {size:.1} MiB")
                    };
                    if primary_button(ui, label.as_str(), true).clicked() {
                        if s.ready && !confirm {
                            ui.data_mut(|d| d.insert_temp(id, true));
                        } else {
                            ui.data_mut(|d| d.remove::<bool>(id));
                            action = Some(Action::Send(if s.ready {
                                Request::Install
                            } else {
                                Request::Download
                            }));
                        }
                    }
                    if secondary_button(
                        ui,
                        if s.ready {
                            "稍后安装"
                        } else {
                            "稍后提醒"
                        },
                        true,
                    )
                    .clicked()
                    {
                        ui.data_mut(|d| d.remove::<bool>(id));
                        action = Some(Action::Send(Request::Later));
                    }
                    if !confirm && secondary_button(ui, "跳过此版本", true).clicked() {
                        action = Some(Action::Send(Request::Skip));
                    }
                });
                if s.later {
                    ui.label(RichText::new("下次自动检查时再提醒。").color(MUTED));
                }
            }
        }
    });
    if enabled {
        ui.add_space(14.);
        section(ui, "更新偏好", None, None, |ui| {
            let (mut auto, mut fetch, mut preview) = (s.auto, s.fetch, s.preview);
            for (i, (label, hint, value)) in [
                (
                    "自动检查更新",
                    "启动后在后台检查，每 24 小时一次。",
                    &mut auto,
                ),
                (
                    "自动下载更新",
                    "发现更新后下载，安装前仍需确认。",
                    &mut fetch,
                ),
                (
                    "接收预发布版本",
                    "包含测试版本，可能存在尚未修复的问题。",
                    &mut preview,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                if i > 0 {
                    hairline(ui);
                }
                setting_row(ui, label, Some(hint), 52., |ui| {
                    toggle_switch(ui, value, !s.busy);
                });
            }
            if (auto, fetch, preview) != (s.auto, s.fetch, s.preview) {
                action = Some(Action::Send(Request::Preferences(auto, fetch, preview)));
            }
        });
    }
    if let Some(repo) = repo {
        ui.add_space(14.);
        section(ui, "项目与反馈", None, None, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to("GitHub 仓库", repo);
                ui.hyperlink_to("版本历史", format!("{repo}/releases"));
                ui.hyperlink_to("反馈问题", format!("{repo}/issues"));
            });
        });
    }
    action
}

#[test]
fn restart_requires_a_second_click() {
    use super::tests::position;
    use egui::Event;
    let ctx = Context::default();
    crate::ui::configure(&ctx);
    let state = State {
        ready: true,
        version: Some("1.2.3".into()),
        ..Default::default()
    };
    let frame = |events| {
        let mut result = None;
        let input = egui::RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(358., 640.))),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                style::apply(ui);
                result = page(ui, &state, true, None);
            });
        });
        (output, result)
    };
    let click = |label: &str| {
        frame(vec![]);
        let pos = position(&frame(vec![]).0, label).unwrap_or_else(|| panic!("missing {label}"));
        let button = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(pos)]);
        frame(vec![button(true)]);
        frame(vec![button(false)]).1
    };
    assert!(click("重启并更新").is_none());
    assert!(matches!(
        click("稍后安装"),
        Some(Action::Send(Request::Later))
    ));
    assert!(click("重启并更新").is_none());
    assert!(matches!(
        click("确认重启并安装"),
        Some(Action::Send(Request::Install))
    ));
}
