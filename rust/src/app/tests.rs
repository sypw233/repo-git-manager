use super::*;
use ratatui::{backend::TestBackend, Terminal};

fn test_repo(path: &str, branch: &str) -> RepoInfo {
    RepoInfo {
        abs_path: path.into(),
        path: path.into(),
        branch: branch.into(),
        remote_loaded: true,
        ..Default::default()
    }
}

#[test]
fn push_filters_targets_and_returns_to_batch_on_cancel() {
    use crate::refs::PushRefs;
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.mode = Mode::Batch;
    let targets = ["a", "b", "c"].map(|name| test_repo(name, "main"));
    app.open_picker(PickerKind::Push, ActionId::Push, targets.into(), true);
    app.handle_app_event(AppEvent::PushRefs {
        seq: app.picker_seq,
        lists: vec![
            Ok(PushRefs {
                remotes: vec!["origin".into()],
                local: vec!["main".into(), "topic".into()],
                tracking: vec!["origin/review/old".into(), "other/unrelated".into()],
            }),
            Ok(PushRefs {
                remotes: vec!["origin".into()],
                local: vec!["main".into()],
                tracking: vec!["origin/excluded".into()],
            }),
            Err("无可用远端".into()),
        ],
    });
    app.picker_confirm();
    app.choose_push("topic".into());
    let items = &app.picker.as_ref().unwrap().items;
    assert_eq!(
        items.iter().map(|i| i.value.as_str()).collect::<Vec<_>>(),
        ["topic", "review/old"]
    );
    app.push_back();
    app.choose_push("topic".into());
    app.manual_push_target();
    app.input.as_mut().unwrap().value = "bad:name".into();
    app.submit_push_target();
    assert!(app.input.as_ref().unwrap().error.is_some());
    app.input.as_mut().unwrap().value = "review/new".into();
    app.submit_push_target();
    let confirm = app.confirm.as_ref().unwrap();
    assert_eq!(confirm.arg, "origin topic:review/new");
    assert_eq!(
        confirm.prechecked,
        [None, Some("缺少本地分支".into()), Some("无可用远端".into())]
    );
    app.confirm_no();
    assert_eq!(app.mode, Mode::Batch);
    assert!(!app.busy && app.confirm.is_none() && app.result.is_none());
}

#[test]
fn diff_toolbar_keeps_file_actions_distinct_from_back() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.store.repos.push(test_repo("repo", "main"));
    app.latest_refresh.insert("repo".into(), 1);
    app.enter_diff_for("repo", None);
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    terminal.draw(|frame| app.render(frame)).unwrap();
    for key in ["all", "commit", "back"] {
        assert_eq!(
            app.hit_regions
                .iter()
                .filter(|r| r.id == HitId::DiffBtn(key))
                .count(),
            1
        );
    }
    let mut narrow = Terminal::new(TestBackend::new(50, 20)).unwrap();
    narrow.draw(|frame| app.render(frame)).unwrap();
    for key in ["all", "commit"] {
        assert!(app.toolbar_hidden.iter().any(|(k, _)| k == key));
    }
}

#[test]
fn completed_results_reuse_lines_on_scroll_and_reflow_on_resize() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.mode = Mode::Result;
    app.result = Some(ResultState {
        action: ActionId::Status,
        title: "status".into(),
        results: vec![],
        total: 1,
        done: 0,
        executing: true,
        counts: (0, 0, 0),
        width: 0,
        wrapped: vec![],
    });
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    assert!(app.result_lines[0].contains("正在执行"));
    app.handle_app_event(AppEvent::BatchDone {
        results: vec![BatchResult {
            repo_path: "repo".into(),
            repo_abs: "repo".into(),
            ok: true,
            skipped: false,
            output: "测试输出".repeat(120),
            duration_ms: 1,
        }],
    });
    terminal.draw(|f| app.render(f)).unwrap();
    assert!(app.result_lines[0].contains("repo"));
    let count = app.result_lines.len();
    let cached = app.result_lines.as_ptr();
    app.result_scroll_by(2);
    terminal.draw(|f| app.render(f)).unwrap();
    assert_eq!(app.result_scroll, 2);
    assert_eq!(app.result_lines.as_ptr(), cached);
    let mut narrow = Terminal::new(TestBackend::new(40, 12)).unwrap();
    narrow.draw(|f| app.render(f)).unwrap();
    assert!(app.result_lines.len() > count);
    app.close_result();
    assert!(app.result.is_none() && app.result_lines.is_empty());
}

#[test]
fn overlapping_refresh_keeps_latest_per_repo_even_after_completion() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.store.repos = vec![test_repo("a", "initial"), test_repo("b", "initial")];
    app.latest_refresh = HashMap::from([("a".into(), 2), ("b".into(), 1)]);
    let seq = app.load_seq;
    let refresh = |request, repos| AppEvent::RefreshComplete {
        seq,
        request,
        background: true,
        repos,
    };
    app.handle_app_event(refresh(2, vec![test_repo("a", "new")]));
    app.handle_app_event(refresh(
        1,
        vec![test_repo("a", "old"), test_repo("b", "updated")],
    ));
    assert_eq!(app.store.repos[0].branch, "new");
    assert_eq!(app.store.repos[1].branch, "updated");
    assert!(app.latest_refresh.is_empty());
}

#[test]
fn ai_timer_redraws_once_per_elapsed_second_without_input() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    let mut repo = test_repo("repo", "main");
    repo.changes = vec![ChangedFile {
        xy: "??".into(),
        path: "a".into(),
        renamed_from: None,
    }]
    .into();
    app.open_commit_modal_for(&repo, Mode::List);
    app.commit_modal.as_mut().unwrap().generating = true;
    for secs in [0, 1, 2, 5] {
        app.commit_modal.as_mut().unwrap().gen_started =
            Some(Instant::now() - Duration::from_secs(secs));
        assert_eq!(app.tick(), secs != 0);
        assert_eq!(app.commit_modal.as_ref().unwrap().gen_elapsed_secs, secs);
        assert!(!app.tick());
    }
    app.cancel_ai_generation();
    assert!(!app.tick());
}

#[test]
fn context_commit_keeps_selection_and_modal_file_scope() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    let file = |path: &str| ChangedFile {
        xy: "??".into(),
        path: path.into(),
        renamed_from: None,
    };
    let mut repo = test_repo("repo", "main");
    repo.changes = vec![file("a"), file("b")].into();
    app.store.repos.push(repo.clone());
    app.toggle_commit_file("repo", "a");
    let ctx = ContextTarget::Repo {
        targets: vec![repo],
        summary: String::new(),
    };
    app.execute_menu_action(MenuAction::ContextGit(ActionId::Commit), Some(ctx));
    assert_eq!(app.mode, Mode::Commit);
    assert_eq!(app.commit_selection["repo"], BTreeSet::from(["b".into()]));
    app.store.repos[0].changes = vec![file("c")].into();
    app.prune_commit_selections();
    app.set_commit_all("repo", true);
    assert_eq!(
        app.commit_selection["repo"],
        BTreeSet::from(["a".into(), "b".into()])
    );
}

#[test]
fn filtered_menu_keeps_its_targets_when_remotes_arrive() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    // 保持两个可见仓库，确保被测行仍是目录而不是合并后的仓库。
    for path in ["sdk/visible", "sdk/second", "sdk/hidden"] {
        app.store.repos.push(RepoInfo {
            abs_path: path.into(),
            path: path.into(),
            dirty: path != "sdk/hidden",
            ..Default::default()
        });
        app.pending_remote.insert(path.into());
    }
    app.store.dirty_only = true;
    app.rebuild_rows();
    app.open_dir_context(0, 2, 3);
    app.load_seq = 2;
    let incoming = |seq| AppEvent::RemoteLoaded {
        seq,
        remotes: vec![("sdk/visible".into(), "origin".into())],
    };
    app.handle_app_event(incoming(1));
    assert!(!app.store.repos[0].remote_loaded);
    assert!(app.pending_remote.contains("sdk/visible"));
    app.handle_app_event(incoming(2));
    let ctx = app.menu.take().unwrap().ctx.unwrap();
    let ContextTarget::Dir { repos, .. } = &ctx else {
        panic!("expected directory")
    };
    assert_eq!(repos.len(), 2);
    assert_eq!(repos[0].remote, "origin");
    app.execute_menu_action(MenuAction::DirSelect, Some(ctx));
    assert_eq!(app.store.selection, HashSet::from(["sdk/visible".into(), "sdk/second".into()]));
}

#[test]
fn rule_editor_switches_fields_preserves_filter_and_clears_selection_outside_rule() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    let mut terminal = Terminal::new(TestBackend::new(30, 10)).unwrap();
    app.store.set_filter("sdk");
    app.store.selection.extend(["sdk_en".into(), "sdk_de".into()]);
    app.handle_key(KeyCode::Char('p').into());
    app.handle_paste("sdk_??");
    app.handle_key(KeyCode::Enter.into());
    assert!(app.input.as_ref().unwrap().error.is_some());
    app.handle_key(KeyCode::Tab.into());
    app.handle_paste("sdk_en");
    terminal.draw(|f| app.render(f)).unwrap();
    let button = |app: &App, id| app.hit_regions.iter().find(|r| r.id == id).unwrap().rect;
    let field = button(&app, HitId::RuleMatch);
    app.handle_left_down(field.x, field.y);
    assert_eq!(app.input.as_ref().unwrap().value, "sdk_??");
    app.handle_key(KeyCode::Enter.into());
    assert_eq!(app.opts.rule, Some(RepoRule::new("sdk_??", "sdk_en").unwrap()));
    app.handle_app_event(AppEvent::Load {
        seq: app.load_seq,
        msg: LoadMessage::Done { repos: vec![test_repo("sdk_en", "main")] },
    });
    assert_eq!(app.store.selection, HashSet::from(["sdk_en".into()]));
    assert_eq!(app.store.filter, "sdk");
    app.dispatch_toolbar("repo_rule");
    app.handle_key(KeyCode::Esc.into());
    assert!(app.opts.rule.is_some());
    app.dispatch_toolbar("repo_rule");
    terminal.draw(|f| app.render(f)).unwrap();
    let clear = button(&app, HitId::RuleClear);
    app.handle_left_down(clear.x, clear.y);
    assert!(app.opts.rule.is_none() && app.input.is_none());
}

#[test]
fn rule_template_supports_single_value_and_manual_mode() {
    let mut config = Config::default();
    config.repo_rules.push(crate::config::RuleTemplate {
        name: "语言".into(), pattern: "sdk_??".into(), keep: "sdk_{value}".into(),
    });
    let mut app = App::new(String::new(), DiscoverOptions::default(), config);
    app.handle_key(KeyCode::Char('p').into());
    app.handle_paste("en");
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    app.handle_key(KeyCode::Enter.into());
    assert_eq!(app.opts.rule.as_ref().unwrap().keep.pattern(), "sdk_en");
    app.handle_key(KeyCode::Char('p').into());
    assert_eq!(app.input.as_ref().unwrap().value, "en");
    app.handle_key(KeyCode::F(2).into());
    assert_eq!(app.input.as_ref().unwrap().value, "sdk_??");
    app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    assert!(app.opts.rule.is_none());
}

#[test]
fn settings_feedback_leaves_current_row_clickable_after_resize() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.open_settings();
    app.handle_key(KeyCode::End.into());
    app.show_toast("保存成功", theme::GREEN);
    let mut terminal = Terminal::new(TestBackend::new(30, 13)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    let row = app
        .hit_regions
        .iter()
        .find(|r| r.id == HitId::SettingsRow(app.settings.selected))
        .unwrap()
        .rect;
    app.handle_left_down(row.x, row.y);
    assert!(app.diagnostics);
}

#[test]
fn sort_shadow_is_local_and_low_bandwidth_disables_it() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
    let original = terminal.draw(|f| app.render(f)).unwrap().buffer.clone();
    app.open_sort_popup();
    let menu = terminal.draw(|f| app.render(f)).unwrap().buffer.clone();
    let rect = app.menu.as_ref().unwrap().box_rect;
    assert_eq!(menu[(0, 0)], original[(0, 0)]);
    let shadow = (rect.right(), rect.y + 1);
    assert_ne!(menu[shadow].bg, original[shadow].bg);
    app.config.low_bandwidth = true;
    let low = terminal.draw(|f| app.render(f)).unwrap().buffer;
    assert_eq!(low[shadow], original[shadow]);
    app.handle_key(KeyCode::Esc.into());
    assert_eq!(terminal.draw(|f| app.render(f)).unwrap().buffer, &original);
}

#[test]
fn diagnostics_intercepts_confirmation_and_release_is_idle() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.config.low_bandwidth = true;
    let mut terminal = Terminal::new(TestBackend::new(98, 28)).unwrap();
    let header = terminal.draw(|f| app.render(f)).unwrap().buffer[(1, 0)].bg;
    app.open_confirm(
        ActionId::Clean,
        String::new(),
        vec![test_repo("demo", "main")],
        false,
    );
    assert_ne!(
        terminal.draw(|f| app.render(f)).unwrap().buffer[(1, 0)].bg,
        header
    );
    app.handle_key(KeyCode::F(12).into());
    app.handle_key(KeyCode::Char('y').into());
    assert!(app.diagnostics && app.confirm.is_some() && !app.busy);
    app.handle_key(KeyCode::Esc.into());
    assert!(!app.diagnostics && app.confirm.is_some());
    assert!(!app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: 1,
        row: 2,
        modifiers: KeyModifiers::NONE,
    }));
}

#[test]
fn settings_overlay_dims_workspace_and_restores_it_without_click_through() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.config.dim_popups = true;
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let original = terminal
        .draw(|frame| app.render(frame))
        .unwrap()
        .buffer
        .clone();
    let exit = app
        .hit_regions
        .iter()
        .find(|r| r.id == HitId::Toolbar("quit".into()))
        .unwrap()
        .rect;
    app.open_settings();
    let shaded = terminal
        .draw(|frame| app.render(frame))
        .unwrap()
        .buffer
        .clone();
    let pos = (1, 0);
    assert_eq!(shaded[pos].symbol(), original[pos].symbol());
    let Color::Rgb(r, g, b) = original[pos].bg else {
        panic!("RGB header")
    };
    assert_eq!(shaded[pos].bg, Color::Rgb(r / 2, g / 2, b / 2));
    app.handle_key(KeyCode::Enter.into());
    terminal.draw(|frame| app.render(frame)).unwrap();
    assert!(app
        .hit_regions
        .iter()
        .all(|r| matches!(r.id, HitId::InputConfirm | HitId::InputCancel)));
    app.handle_left_down(exit.x, exit.y);
    assert!(app.input.is_some() && !app.quit);
    app.handle_key(KeyCode::Esc.into());
    assert_eq!(
        terminal.draw(|frame| app.render(frame)).unwrap().buffer,
        &shaded
    );
    app.handle_key(KeyCode::Esc.into());
    assert_eq!(
        terminal.draw(|frame| app.render(frame)).unwrap().buffer,
        &original
    );
    assert!(app.backdrop.is_none());
}

#[test]
fn confirmation_scrolls_all_targets_then_returns_to_batch() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    let mut terminal = Terminal::new(TestBackend::new(38, 10)).unwrap();
    app.mode = Mode::Batch;
    app.batch.selected = 5;
    let repos = (1..=30)
        .map(|i| RepoInfo {
            path: format!("仓库-{i}"),
            ..Default::default()
        })
        .collect();
    app.open_confirm(ActionId::Clean, String::new(), repos, true);
    terminal.draw(|frame| app.render(frame)).unwrap();
    app.handle_key(KeyCode::End.into());
    let last_page = terminal.draw(|frame| app.render(frame)).unwrap();
    let text: String = last_page
        .buffer
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text.contains("30. 仓 库 -30"), "{text}");
    assert!(app.hit_regions.iter().all(|r| matches!(
        r.id,
        HitId::ConfirmYes | HitId::ConfirmNo | HitId::ScrollBar(ScrollArea::Confirm)
    )));
    app.handle_key(KeyCode::Esc.into());
    assert_eq!((app.mode, app.batch.selected), (Mode::Batch, 5));
    assert!(!app.busy);
}

#[test]
fn tiny_terminal_blocks_hidden_confirmation_and_allows_cancel() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.open_confirm(ActionId::Clean, String::new(), Vec::new(), true);
    let mut terminal = Terminal::new(TestBackend::new(37, 10)).unwrap();
    terminal.draw(|frame| app.render(frame)).unwrap();
    assert!(app.hit_regions.is_empty());
    app.handle_key(KeyCode::Char('y').into());
    assert!(app.confirm.is_some());
    app.handle_key(KeyCode::Esc.into());
    assert!(app.confirm.is_none());
    assert_eq!(app.mode, Mode::List);
}
