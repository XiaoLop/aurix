//! End-to-end candidate ordering with bundled manifests, egui events and isolated usage data.
use super::{
    tests::{frame, key, registry},
    *,
};
use std::time::{Duration, Instant};

const STRONG: [(&str, &str, &str); 6] = [
    ("1700000000", "timestamp", "2023-11-14T22:13:20Z"),
    ("1700000000123", "timestamp", "2023-11-14T22:13:20.123Z"),
    ("#ff0000", "color", "#FF0000"),
    (r#"{"a":1}"#, "json", "{\n  \"a\": 1\n}"),
    ("100+200", "calculate", "300"),
    ("10km to mi", "unit", "6.21371192237 mi"),
];

fn enter() -> egui::RawInput {
    egui::RawInput {
        events: vec![key(Key::Enter)],
        ..Default::default()
    }
}

fn first_tool<'a>(rows: &'a [Candidate<'_>]) -> &'a str {
    match &rows[0] {
        Candidate::Pending(c) | Candidate::Responsive(c, _) | Candidate::Command(c) => {
            c.id.command()
        }
        item => panic!("expected tool, got {}", item.row().0),
    }
}

#[test]
fn cold_start_and_saturated_fallback_keep_the_same_winners() {
    let r = registry();
    let mut p = Palette::default();
    let qr = r.command_id("qrcode", "generate");
    for trained in [false, true] {
        if trained {
            for input in STRONG.iter().map(|case| case.0).chain([
                "1000",
                "report",
                "微信",
                "翻译",
                "https://example.org",
            ]) {
                let f = features::classify(input);
                for _ in 0..1000 {
                    p.record_command_use(&qr, f);
                }
                assert_eq!(p.usage.command_score(&qr.usage_key(), f, timestamp()), 8000);
            }
        }
        for (input, expected, _) in STRONG {
            p.query = input.into();
            let apps = [IndexedApp::new(
                format!("{input} viewer"),
                "viewer.lnk".into(),
            )];
            let rows = p.results(&r, &apps);
            assert_eq!(first_tool(&rows), expected, "{input}, trained={trained}");
            assert!(matches!(&rows[0], Candidate::Pending(c) if c.tier == Tier::Strong));
            assert!(rows[0].action(input).is_none());
            assert!(
                rows.iter()
                    .any(|row| matches!(row, Candidate::Command(c) if c.id == qr))
            );
        }
        p.query = "https://example.org".into();
        assert!(
            matches!(p.results(&r, &[])[0].action(&p.query), Some(Action::OpenSearchUrl(url)) if url == "https://example.org/")
        );
        p.query = "1000".into();
        let rows = p.results(&r, &[]);
        assert_eq!(first_tool(&rows), "unit");
        assert_eq!(rows[0].row().0, "米 → 英里");
        assert!(matches!(&rows[1], Candidate::Pending(c) if c.id.command() == "base"));
        let apps = [IndexedApp::new("微信".into(), "wechat.lnk".into())];
        for input in ["微信", "weixin", "wx"] {
            p.query = input.into();
            assert!(matches!(p.results(&r, &apps)[0], Candidate::App(_)));
        }
        p.query = "翻译".into();
        let rows = p.results(&r, &[]);
        assert_eq!(first_tool(&rows), "translate");
        assert!(
            matches!(rows[0].action(&p.query),Some(Action::RunCommand(_,text)) if text.is_empty())
        );
        assert_eq!(rows.iter().filter(|c| c.row().0 == "翻译").count(), 1);
    }
}

#[test]
fn number_learning_transfers_across_inputs_and_restarts_only_after_adoption() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("learning.db");
    let r = registry();
    let mut p = Palette::default();
    p.load_usage(&db);
    let base = r.command_id("utilities", "base");
    p.query = "1000".into();
    assert!(!p.copied(
        &r,
        Some(base.clone()),
        Err(arboard::Error::ClipboardOccupied)
    ));
    assert_eq!(first_tool(&p.results(&r, &[])), "unit");
    for input in ["1000", "2000", "3500", "6000"] {
        p.query = input.into();
        assert!(p.copied(&r, Some(base.clone()), Ok(())));
    }
    drop(p);
    let mut p = Palette::default();
    p.load_usage(&db);
    p.query = "8888".into();
    assert_eq!(first_tool(&p.results(&r, &[])), "base");
    assert_eq!(
        p.usage
            .command_score(&base.usage_key(), Feature::Timestamp, timestamp()),
        0
    );
    p.query = "1700000000".into();
    assert_eq!(first_tool(&p.results(&r, &[])), "timestamp");
    p.usage.clear_commands().unwrap();
    p.query = "8888".into();
    assert_eq!(first_tool(&p.results(&r, &[])), "unit");
}

#[test]
fn weak_inputs_and_paste_preserve_apps_files_and_limit_fallbacks() {
    let r = registry();
    for input in ["1000", "report"] {
        let apps = [IndexedApp::new(
            format!("{input} viewer"),
            "viewer.lnk".into(),
        )];
        let files = crate::files::Index::with_names(&["1000.csv", "report.pdf"]);
        let mut p = Palette {
            files,
            ..Default::default()
        };
        let ctx = Context::default();
        frame(&ctx, &mut p, &r, Default::default());
        frame(
            &ctx,
            &mut p,
            &r,
            egui::RawInput {
                events: vec![egui::Event::Paste(input.into())],
                ..Default::default()
            },
        );
        assert_eq!(p.query, input);
        let rows = p.results(&r, &apps);
        assert!(matches!(rows[0], Candidate::App(_)));
        assert!(matches!(&rows[1], Candidate::File(f, Op::Result) if f.name.starts_with(input)));
        assert_eq!(
            rows.iter()
                .filter(
                    |c| matches!(c, Candidate::Command(cmd) if cmd.tier == Tier::Fallback)
                        || matches!(c, Candidate::SearchTemplate(_))
                )
                .count(),
            2
        );
        if input == "report" {
            assert!(matches!(rows.last(), Some(Candidate::Choice(Choice::More))));
        }
    }
}

fn wait_for_previews(ctx: &Context, r: &Registry, p: &mut Palette) {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        frame(ctx, p, r, Default::default());
        if !p.responsive.pending() {
            break;
        }
        assert!(Instant::now() < until, "preview timeout");
        std::thread::sleep(Duration::from_millis(8));
    }
}

#[test]
#[ignore = "runs real bundled Python workers"]
fn live_previews_keep_first_place_through_fast_enter_and_learn_from_real_actions() {
    let r = registry();
    let ctx = Context::default();
    let mut p = Palette::default();
    for trained in [false, true] {
        for (input, expected, prefix) in STRONG {
            p.finish_command(&r, &ctx);
            if trained {
                let qr = r.command_id("qrcode", "generate");
                for _ in 0..1000 {
                    p.record_command_use(&qr, features::classify(input));
                }
            }
            frame(&ctx, &mut p, &r, Default::default());
            let action = frame(
                &ctx,
                &mut p,
                &r,
                egui::RawInput {
                    events: vec![egui::Event::Paste(input.into()), key(Key::Enter)],
                    ..Default::default()
                },
            );
            assert!(action.is_none(), "early Enter dispatched {input}");
            assert_eq!(first_tool(&p.results(&r, &[])), expected);
            wait_for_previews(&ctx, &r, &mut p);
            let Some(Action::CopyCommandResult(Some(id), result)) =
                frame(&ctx, &mut p, &r, enter())
            else {
                panic!("missing result for {input}")
            };
            assert_eq!(id.command(), expected);
            assert!(result.starts_with(prefix), "{input}: {result}");
        }
    }
    for input in ["1000", "2000", "3500", "6000", "8888"] {
        p.finish_command(&r, &ctx);
        p.query = input.into();
        wait_for_previews(&ctx, &r, &mut p);
        let rows = p.results(&r, &[]);
        if input == "1000" {
            assert_eq!(first_tool(&rows), "unit");
            assert_eq!(rows[0].row().0, "0.621371192237 mi");
        } else {
            assert_eq!(first_tool(&rows), "base");
        }
        let mut keys = enter();
        if input == "1000" {
            keys.events.insert(0, key(Key::ArrowDown));
        }
        let Some(Action::CopyCommandResult(Some(id), result)) = frame(&ctx, &mut p, &r, keys)
        else {
            panic!("missing {input}")
        };
        assert_eq!(id.command(), "base");
        assert_eq!(result, format!("{:x}", input.parse::<u32>().unwrap()));
        assert!(p.copied(&r, Some(id), Ok(())));
    }
}

#[test]
fn valid_json_without_words_and_multiline_paste_remain_intact() {
    let r = registry();
    for input in ["[{}]", "[ ]", r#"{"":[]}"#, " {\r\n  \"a\": 1\r\n}\n "] {
        let mut p = Palette::default();
        let ctx = Context::default();
        let events = vec![egui::Event::Paste(input.into())];
        frame(
            &ctx,
            &mut p,
            &r,
            egui::RawInput {
                events,
                ..Default::default()
            },
        );
        assert_eq!(p.query, input);
        assert_eq!(first_tool(&p.results(&r, &[])), "json");
    }
}

#[test]
fn non_integer_options_and_editing_a_menu_do_not_leave_stale_actions() {
    let r = registry();
    let ctx = Context::default();
    for n in ["1.5", "1e3"] {
        let mut p = Palette {
            query: n.into(),
            ..Default::default()
        };
        let rows = p.results(&r, &[]);
        assert_eq!(first_tool(&rows), "unit");
        assert!(matches!(
            rows.get(1),
            Some(Candidate::Choice(Choice::Options(_)))
        ));
        p.enter_choice(&ctx, rows[1].choice().unwrap());
        let rows = p.results(&r, &[]);
        assert!(!rows.is_empty());
        assert!(rows.iter().all(
            |item| matches!(item, Candidate::Choice(Choice::Tool(t)) if t.id.command()=="unit")
        ));
        let events = vec![egui::Event::Text("+1".into())];
        frame(
            &ctx,
            &mut p,
            &r,
            egui::RawInput {
                events,
                ..Default::default()
            },
        );
        assert!(p.current_choice().is_none());
        assert_eq!(first_tool(&p.results(&r, &[])), "calculate");
    }
}

#[test]
fn only_explicit_pins_and_exact_names_can_overtake_a_strong_tool() {
    let r = registry();
    let mut p = Palette {
        query: "100+200".into(),
        ..Default::default()
    };
    let qr = r.command_id("qrcode", "generate").usage_key();
    let apps = [IndexedApp::new("100+200".into(), "exact.lnk".into())];
    assert!(matches!(p.results(&r, &apps)[0], Candidate::App(_)));
    p.usage.toggle_pin(&qr).unwrap();
    assert_eq!(first_tool(&p.results(&r, &apps)), "generate");
    p.usage.toggle_pin(&qr).unwrap();
    assert_eq!(first_tool(&p.results(&r, &[])), "calculate");
}

#[test]
fn broad_external_matches_show_the_preferred_command_and_allow_explicit_search() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = dir.path().join("broad");
    std::fs::create_dir(&plugin).unwrap();
    std::fs::write(plugin.join("main.py"), "").unwrap();
    let commands = ["alpha", "beta", "gamma"].map(|id| serde_json::json!({"id":id,"title":id, "match":{"query":".*"}, "trigger":"responsive"}));
    let manifest = serde_json::json!({"name":"Broad", "id":"broad", "version":"1.0.0", "backend":{"runtime":"python","entry":"main.py"}, "commands": commands});
    std::fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
    let r = Registry::scan_fixture(dir.path());
    let mut p = Palette {
        query: "report".into(),
        ..Default::default()
    };
    p.record_command_use(&r.command_id("broad", "beta"), Feature::English);
    let rows = p.results(&r, &[]);
    assert_eq!(first_tool(&rows), "beta");
    assert_eq!(
        rows.iter()
            .filter(|c| matches!(c, Candidate::Command(_)))
            .count(),
        1
    );
    p.query = "broad".into();
    let rows = p.results(&r, &[]);
    assert_eq!(
        rows.iter()
            .filter(|c| matches!(c, Candidate::Command(_)))
            .count(),
        3
    );
}

#[test]
#[ignore = "runs real bundled Python workers"]
fn changing_units_and_returning_refreshes_the_preview_for_the_same_input() {
    let mut r = registry();
    let ctx = Context::default();
    let mut p = Palette {
        query: "1000".into(),
        ..Default::default()
    };
    wait_for_previews(&ctx, &r, &mut p);
    assert_eq!(p.results(&r, &[])[0].row().0, "0.621371192237 mi");
    for title in ["更多换算", "公里 → 英里"] {
        let rows = p.results(&r, &[]);
        let target = rows.iter().find(|row| row.row().0 == title).unwrap();
        p.selected_key = Some(target.key());
        assert!(frame(&ctx, &mut p, &r, enter()).is_none());
        assert_eq!(p.query, "1000");
    }
    assert!(matches!(p.results(&r, &[])[0], Candidate::Pending(_)));
    wait_for_previews(&ctx, &r, &mut p);
    assert!(
        matches!(frame(&ctx, &mut p, &r, enter()), Some(Action::CopyCommandResult(_, result)) if result == "621.371192237 mi")
    );
    assert!(p.cancel_context());
    assert!(matches!(p.current_choice(), Some(Choice::Options(_))));
    assert!(p.cancel_context());
    assert_eq!(p.query, "1000");
    wait_for_previews(&ctx, &r, &mut p);
    assert_eq!(p.results(&r, &[])[0].row().0, "0.621371192237 mi");
    for _ in 0..2 {
        let choice = p.results(&r, &[]).iter().find_map(|c| c.choice()).unwrap();
        p.enter_choice(&ctx, choice);
    }
    assert!(p.selected_tool().is_some());
    r.set_enabled("utilities", false);
    p.sync_plugins(&r, &ctx);
    assert!(p.current_choice().is_none());
    assert_eq!(p.query, "1000");
}

#[test]
fn editing_and_confirming_together_does_not_open_a_generic_action() {
    let r = registry();
    let mut p = Palette::default();
    let ctx = Context::default();
    let events = vec![egui::Event::Paste("report".into()), key(Key::Enter)];
    assert!(
        frame(
            &ctx,
            &mut p,
            &r,
            egui::RawInput {
                events,
                ..Default::default()
            }
        )
        .is_none()
    );
    assert!(
        matches!(frame(&ctx, &mut p, &r, enter()), Some(Action::RunCommand(id, content)) if id.command()=="generate" && content=="report")
    );
}
