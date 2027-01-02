//! End-to-end candidate ordering with bundled manifests, egui events and isolated usage data.
use super::{
    tests::{frame, key, registry},
    *,
};
use std::time::{Duration, Instant};

const STRONG: [(&str, &str, &str); 2] = [
    ("100+200", "calculate", "300"),
    ("(12+3)*4", "calculate", "60"),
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
        for input in [
            "1000",
            "1.5",
            "1700000000",
            "#ff0000",
            r#"{"a":1}"#,
            "10km",
            "aGVsbG8=",
        ] {
            p.query = input.into();
            let rows = p.results(&r, &[]);
            assert!(
                rows.iter()
                    .any(|row| matches!(row, Candidate::Command(c) if c.id == qr))
            );
            assert!(
                rows.iter().all(|row| match row {
                    Candidate::Command(c) => c.tier == Tier::Fallback,
                    Candidate::SearchTemplate(_) => true,
                    _ => false,
                }),
                "{input}"
            );
        }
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
    for name in ["alpha", "beta"] {
        let plugin = dir.path().join(name);
        std::fs::create_dir(&plugin).unwrap();
        std::fs::write(plugin.join("main.py"), "").unwrap();
        let manifest = serde_json::json!({
            "name":name, "id":name, "version":"1.0.0",
            "backend":{"runtime":"python","entry":"main.py"},
            "commands":[{"id":name,"title":name,"trigger":"responsive",
                         "match":{"features":["number","timestamp"]}}]
        });
        std::fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
    }
    let r = Registry::scan_fixture(dir.path());
    let mut p = Palette::default();
    p.load_usage(&db);
    p.query = "1000".into();
    let rows = p.results(&r, &[]);
    let [
        Candidate::Command(first),
        Candidate::Command(second),
        Candidate::SearchTemplate(_),
    ] = rows.as_slice()
    else {
        panic!("expected two numeric commands before web search")
    };
    assert_eq!((first.tier, second.tier), (Tier::Weak, Tier::Weak));
    let initial = first.id.command().to_owned();
    let preferred = second.id.clone();
    assert!(!p.copied(
        &r,
        Some(preferred.clone()),
        Err(arboard::Error::ClipboardOccupied)
    ));
    assert_eq!(first_tool(&p.results(&r, &[])), initial);
    for input in ["1000", "2000", "3500", "6000"] {
        p.query = input.into();
        assert!(p.copied(&r, Some(preferred.clone()), Ok(())));
    }
    drop(p);
    let mut p = Palette::default();
    p.load_usage(&db);
    p.query = "8888".into();
    assert_eq!(first_tool(&p.results(&r, &[])), preferred.command());
    assert_eq!(
        p.usage
            .command_score(&preferred.usage_key(), Feature::Timestamp, timestamp()),
        0
    );
    p.query = "1700000000".into();
    assert_eq!(first_tool(&p.results(&r, &[])), initial);
    p.usage.clear_commands().unwrap();
    p.query = "8888".into();
    assert_eq!(first_tool(&p.results(&r, &[])), initial);
}

#[test]
fn weak_inputs_and_paste_preserve_apps_files_and_show_all_fallbacks() {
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
            if input == "report" { 3 } else { 2 }
        );
        assert!(matches!(rows.last(), Some(Candidate::SearchTemplate(_))));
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
fn live_previews_keep_first_place_through_fast_enter_and_fallback_training() {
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
        assert_eq!(p.responsive.feature(&p.query), Feature::Json);
    }
}

#[test]
fn keyboard_reaches_last_search_template_without_entering_a_submenu() {
    let dir = tempfile::tempdir().unwrap();
    let config = (1..=5)
        .map(|n| {
            serde_json::json!({
                "prefix": format!("s{n}"), "url": format!("https://example.org/{n}?q={{query}}")
            })
        })
        .collect::<Vec<_>>();
    std::fs::write(
        dir.path().join("search-templates.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    let r = registry();
    let ctx = Context::default();
    let mut p = Palette {
        query: "report".into(),
        search_templates: SearchTemplates::load(dir.path()).unwrap(),
        ..Default::default()
    };
    frame(&ctx, &mut p, &r, Default::default());
    assert_eq!(p.results(&r, &[]).len(), 8);
    for _ in 1..8 {
        frame(
            &ctx,
            &mut p,
            &r,
            egui::RawInput {
                events: vec![key(Key::ArrowDown)],
                ..Default::default()
            },
        );
    }
    assert_eq!(p.selected, 7);
    assert_eq!(p.first_visible, 8 - VISIBLE_RESULTS);
    assert!(p.current_choice().is_none());
    assert!(
        matches!(frame(&ctx, &mut p, &r, enter()), Some(Action::OpenSearchUrl(url)) if url == "https://example.org/5?q=report")
    );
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
fn disabling_selected_tool_preserves_current_input() {
    let mut r = registry();
    let ctx = Context::default();
    let mut p = Palette {
        query: "计算器".into(),
        ..Default::default()
    };
    let choice = p.results(&r, &[])[0].choice().unwrap();
    p.enter_choice(&ctx, choice);
    assert!(p.selected_tool().is_some());
    p.query = "1+2".into();
    r.set_enabled("calculator", false);
    p.sync_plugins(&r, &ctx);
    assert!(p.current_choice().is_none());
    assert_eq!(p.query, "1+2");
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

#[test]
fn exact_collision_prefers_app_until_command_is_pinned() {
    let r = registry();
    let mut p = Palette {
        query: "翻译".into(),
        ..Default::default()
    };
    let translate = r.command_id("translation", "translate");
    p.record_command_use(&translate, features::classify(&p.query));
    let apps = [IndexedApp::new("翻译".into(), "translate.lnk".into())];
    let rows = p.results(&r, &apps);
    assert!(matches!(rows[0], Candidate::App(_)));
    assert!(matches!(&rows[1], Candidate::Command(c) if c.id == translate && c.tier == Tier::Exact));
    p.usage.toggle_pin(&translate.usage_key()).unwrap();
    let rows = p.results(&r, &apps);
    assert_eq!(first_tool(&rows), "translate");
    assert!(matches!(rows[1], Candidate::App(_)));
}

#[test]
fn regular_capped_external_content_match_never_jumps_ahead_of_apps_or_files() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = dir.path().join("clock");
    std::fs::create_dir(&plugin).unwrap();
    std::fs::write(plugin.join("main.py"), "").unwrap();
    let manifest = serde_json::json!({
        "name": "Clock", "id": "clock", "version": "1.0.0",
        "backend": {"runtime": "python", "entry": "main.py"},
        "commands": [{
            "id": "parse",
            "title": "Parse Date",
            "trigger": "responsive",
            "match": {"features": ["timestamp"]}
        }]
    });
    std::fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
    let r = Registry::scan_fixture(dir.path());
    let ext = r.command_id("clock", "parse");
    let mut p = Palette {
        query: "2026-01-01".into(),
        files: crate::files::Index::with_names(&["2026-01-01.log"]),
        ..Default::default()
    };
    let feature = features::classify(&p.query);
    assert_eq!(feature, Feature::Timestamp);
    for _ in 0..5 {
        p.record_command_use(&ext, feature);
    }
    assert!(p.usage.command_score(&ext.usage_key(), feature, timestamp()) > 0);
    let apps = [IndexedApp::new("2026-01-01 Notes".into(), "notes.lnk".into())];
    let rows = p.results(&r, &apps);
    assert!(matches!(rows[0], Candidate::App(_)));
    assert!(matches!(&rows[1], Candidate::File(f, Op::Result) if f.name == "2026-01-01.log"));
    assert!(matches!(
        &rows[2],
        Candidate::Command(c) if c.id == ext && c.tier == Tier::Regular && !c.matched_name && !c.builtin
    ));
}

#[test]
fn name_prefix_stays_ahead_of_files_and_weak_numeric_learning_still_applies() {
    let dir = tempfile::tempdir().unwrap();
    for (id, title) in [("alpha", "Clock Alpha"), ("beta", "Clock Beta")] {
        let plugin = dir.path().join(id);
        std::fs::create_dir(&plugin).unwrap();
        std::fs::write(plugin.join("main.py"), "").unwrap();
        let manifest = serde_json::json!({
            "name": title, "id": id, "version": "1.0.0",
            "backend": {"runtime": "python", "entry": "main.py"},
            "commands": [{
                "id": id,
                "title": title,
                "trigger": "responsive",
                "match": {"features": ["number"]}
            }]
        });
        std::fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
    }
    let r = Registry::scan_fixture(dir.path());
    let mut p = Palette {
        query: "cloc".into(),
        files: crate::files::Index::with_names(&["clock.txt"]),
        ..Default::default()
    };
    let rows = p.results(&r, &[]);
    assert!(matches!(&rows[0], Candidate::Command(c) if c.matched_name && c.tier == Tier::Regular));
    assert!(matches!(&rows[1], Candidate::Command(c) if c.matched_name && c.tier == Tier::Regular));
    assert!(matches!(&rows[2], Candidate::File(f, Op::Result) if f.name == "clock.txt"));

    p.query = "1000".into();
    let rows = p.results(&r, &[]);
    assert_eq!(first_tool(&rows), "alpha");
    let beta = r.command_id("beta", "beta");
    p.record_command_use(&beta, Feature::Number);
    p.query = "2000".into();
    assert_eq!(first_tool(&p.results(&r, &[])), "beta");
}
