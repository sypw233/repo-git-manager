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
fn diff_reuses_pending_and_completed_loads_but_rechecks_inputs() {
    let root = tempfile::tempdir().unwrap();
    let abs = root.path().to_str().unwrap();
    let git = |args: &[&str]| {
        let result = crate::git::git(abs, args, 5000);
        assert!(result.ok, "{}", result.stderr);
    };
    git(&["init", "-q"]);
    let a = root.path().join("a");
    fs::write(&a, "before\n").unwrap();
    fs::write(root.path().join("b"), "other\n").unwrap();
    let mut app = App::new(abs.into(), DiscoverOptions::default(), Config::default());
    app.store.repos.push(read_repo_status(abs, abs));
    app.latest_refresh.insert(abs.into(), 1);
    app.enter_diff_for(abs, Some("a"));
    let seq = app.diff_seq;
    app.dispatch_diff_button("next");
    app.dispatch_diff_button("prev");
    assert_eq!(app.diff.as_ref().unwrap().seq, seq);
    assert_eq!(app.diff_seq, seq + 1);
    let receive = |app: &mut App| {
        let ev = app.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        app.handle_app_event(ev);
    };
    receive(&mut app);
    receive(&mut app);
    let shown = |app: &App| app.diff.as_ref().unwrap().diff.clone().unwrap();
    let first = shown(&app);
    assert_eq!(first.file.path, "a");
    app.dispatch_diff_button("next");
    assert_eq!(shown(&app).file.path, "b");
    app.dispatch_diff_button("back");
    app.enter_diff_for(abs, Some("a"));
    assert!(Arc::ptr_eq(&first, &shown(&app)));
    assert_eq!(app.diff_seq, seq + 1);
    fs::write(&a, "updated content\n").unwrap();
    app.load_selected_diff();
    assert!(app.diff.as_ref().unwrap().loading);
    receive(&mut app);
    assert!(shown(&app).lines.iter().any(|l| l.text == "+updated content"));
    git(&["add", "a"]);
    app.load_selected_diff();
    assert!(app.diff.as_ref().unwrap().loading);
    receive(&mut app);
    // 结果到达前文件再次变动时不能把旧结果放进缓存。
    fs::write(&a, "temporary\n").unwrap();
    app.load_selected_diff();
    let stale = app.rx.recv_timeout(Duration::from_secs(5)).unwrap();
    fs::write(&a, "latest\n").unwrap();
    app.handle_app_event(stale);
    receive(&mut app);
    assert!(shown(&app).lines.iter().any(|l| l.text == "+latest"));
    fs::write(&a, "a").unwrap();
    app.load_selected_diff();
    for content in ["ab", "abc"] {
        let ev = app.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        fs::write(&a, content).unwrap();
        app.handle_app_event(ev);
    }
    let diff = app.diff.as_ref().unwrap();
    assert!(!diff.loading && diff.error.is_some());
    app.load_selected_diff();
    receive(&mut app);
    assert!(shown(&app).lines.iter().any(|l| l.text == "+abc"));
}

#[test]
fn diff_rechecks_branch_tip_when_index_and_worktree_are_unchanged() {
    let root = tempfile::tempdir().unwrap();
    let abs = root.path().to_str().unwrap();
    let git = |args: &[&str]| {
        let result = crate::git::git(abs, args, 5000);
        assert!(result.ok, "{}", result.stderr);
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "RGM test"]);
    git(&["config", "user.email", "test@example.invalid"]);
    git(&["config", "core.hooksPath", ".git/no-hooks"]);
    let path = root.path().join("a");
    for line in ["first\n", "second\n"] {
        fs::write(&path, line).unwrap();
        git(&["add", "a"]);
        git(&["commit", "--no-gpg-sign", "-m", "test"]);
    }
    fs::write(path, "worktree\n").unwrap();
    let mut app = App::new(abs.into(), DiscoverOptions::default(), Config::default());
    app.store.repos.push(read_repo_status(abs, abs));
    app.latest_refresh.insert(abs.into(), 1);
    app.enter_diff_for(abs, None);
    for expected in ["-second", "-first"] {
        if expected == "-first" {
            git(&["update-ref", "HEAD", "HEAD^"]);
            app.load_selected_diff();
        }
        let ev = app.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        app.handle_app_event(ev);
        let preview = app.diff.as_ref().unwrap().diff.as_ref().unwrap();
        assert!(preview.lines.iter().any(|l| l.text == expected));
    }
}

#[test]
fn diff_toolbar_keeps_file_actions_distinct_from_back() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.store.repos.push(test_repo("repo", "main"));
    app.latest_refresh.insert("repo".into(), 1);
    app.enter_diff_for("repo", None);
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    terminal.draw(|frame| app.render(frame)).unwrap();
    for key in ["all", "commit", "back", "full", "prev_change", "next_change"] {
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
fn full_diff_toggle_keeps_async_results_separate_and_jumps_between_edits() {
    let root = tempfile::tempdir().unwrap();
    let abs = root.path().to_str().unwrap();
    let git = |args: &[&str]| {
        let result = crate::git::git(abs, args, 5000);
        assert!(result.ok, "{}", result.stderr);
    };
    git(&["init", "-q"]);
    let path = root.path().join("file");
    let base = (0..200).map(|i| format!("row{i:03}\n")).collect::<String>();
    fs::write(&path, &base).unwrap();
    git(&["add", "file"]);
    git(&["-c", "core.hooksPath=.git/no-hooks", "-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "--no-gpg-sign", "-m", "base"]);
    fs::write(path, base.replace("row040", "first").replace("row160", "second")).unwrap();
    let mut app = App::new(abs.into(), DiscoverOptions::default(), Config::default());
    app.store.repos.push(read_repo_status(abs, abs));
    app.latest_refresh.insert(abs.into(), 1);
    app.enter_diff_for(abs, None);
    let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    app.handle_key(KeyCode::Char('f').into());
    for _ in 0..2 {
        let event = app.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        app.handle_app_event(event);
    }
    terminal.draw(|f| app.render(f)).unwrap();
    assert!(app.diff_lines.iter().any(|l| l == " row199"));
    assert_eq!(app.diff_lines[app.diff_scroll + 2], "-row040");
    app.handle_key(KeyCode::Char(']').into());
    assert_eq!(app.diff_lines[app.diff_scroll + 2], "-row160");
    app.dispatch_diff_button("full");
    terminal.draw(|f| app.render(f)).unwrap();
    assert!(!app.diff_lines.iter().any(|l| l == " row199"));
    assert!(app.diff_lines.iter().any(|l| l == "+second"));
    assert!(!app.diff.as_ref().unwrap().loading);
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
fn different_button_and_key_restore_upstream_without_changing_other_filters() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    for (name, ahead, behind, dirty) in [
        ("ahead", 1, 0, false),
        ("behind", 0, 1, true),
        ("fork", 1, 1, true),
        ("equal", 0, 0, true),
    ] {
        app.store.repos.push(RepoInfo {
            upstream: "origin/main".into(),
            comparison_known: true,
            ahead,
            behind,
            dirty,
            ..test_repo(name, "main")
        });
    }
    app.store.set_sync_filter(SyncFilter::Synced);
    app.rebuild_rows();
    let mut terminal = Terminal::new(TestBackend::new(50, 20)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    let button = app
        .hit_regions
        .iter()
        .find(|r| r.id == HitId::Toolbar("different".into()))
        .unwrap()
        .rect;
    app.handle_left_down(button.x, button.y);
    assert_eq!(app.rows.len(), 3);
    assert_eq!(app.store.sync_filter, SyncFilter::Different);
    app.handle_key(KeyCode::Char('D').into());
    assert_eq!(app.rows.len(), 2);
    app.store.set_filter("-fork");
    app.handle_key(KeyCode::Char('E').into());
    assert_eq!(app.store.sync_filter, SyncFilter::Synced);
    assert!(app.store.dirty_only);
    assert_eq!(app.store.filter, "-fork");
    assert!(matches!(&app.rows[..], [ListRow::Repo { index: 3, .. }]));
    app.handle_key(KeyCode::Char('E').into());
    assert!(matches!(&app.rows[..], [ListRow::Repo { index: 1, .. }]));
    app.handle_key(KeyCode::Esc.into());
    assert_eq!(app.store.sync_filter, SyncFilter::All);
    assert_eq!(app.rows.len(), 2);
}

#[test]
fn upstream_menu_combines_filters_and_restores_folds() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    for (i, (ahead, behind)) in [(0, 0), (1, 0), (0, 2), (3, 4), (0, 0), (0, 0)]
        .into_iter()
        .enumerate()
    {
        let mut repo = test_repo(&format!("sdk/lib{i}"), "main");
        repo.ahead = ahead;
        repo.behind = behind;
        repo.comparison_known = i < 4;
        if i != 4 {
            repo.upstream = "origin/main".into();
        }
        repo.dirty = i != 0;
        app.store.repos.push(repo);
    }
    app.store.collapse_all();
    app.rebuild_rows();
    assert_eq!(app.rows.len(), 1);
    assert_eq!(app.store.sync_counts(), [6, 3, 2, 2, 1, 1, 1, 1]);
    app.handle_key(KeyCode::Char('R').into());
    app.handle_key(KeyCode::Char('0').into());
    app.handle_key(KeyCode::Char('2').into());
    assert_eq!(app.rows.len(), 4);
    app.handle_key(KeyCode::Esc.into());
    assert_eq!(app.rows.len(), 1);
    app.store.set_filter("lib -lib1");
    app.store.dirty_only = true;
    app.rebuild_rows();
    app.dispatch_toolbar("sync");
    assert_eq!(app.store.sync_counts(), [4, 2, 1, 2, 1, 0, 1, 1]);
    let mut terminal = Terminal::new(TestBackend::new(50, 20)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    let row = app
        .hit_regions
        .iter()
        .find(|r| r.id == HitId::MenuItem(4))
        .unwrap()
        .rect;
    app.handle_left_down(row.x, row.y);
    assert_eq!(app.store.sync_filter, SyncFilter::Diverged);
    app.store.select_all();
    assert_eq!(app.store.selection, HashSet::from(["sdk/lib3".into()]));
    app.handle_key(KeyCode::Esc.into());
    assert_eq!(app.store.filter, "lib -lib1");
    assert!(app.store.dirty_only);
    app.store.set_filter("@diff @ahead @behind @diverged");
    app.rebuild_rows();
    assert!(matches!(
        app.rows.last(),
        Some(ListRow::Repo { index: 3, .. })
    ));
    assert_eq!(app.rows.len(), 2);
}

#[test]
fn filtered_menu_keeps_its_targets_when_remotes_arrive() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    for path in ["sdk/visible", "sdk/hidden"] {
        app.store.repos.push(RepoInfo {
            abs_path: path.into(),
            path: path.into(),
            dirty: path == "sdk/visible",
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
    assert_eq!(repos.len(), 1);
    assert_eq!(repos[0].remote, "origin");
    app.execute_menu_action(MenuAction::DirSelect, Some(ctx));
    assert_eq!(app.store.selection.len(), 1);
    assert!(app.store.selection.contains("sdk/visible"));
}

#[test]
fn settings_hover_wheel_and_drag_preserve_keyboard_target() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.open_settings();
    let mut terminal = Terminal::new(TestBackend::new(60, 14)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    let region = |id| app.hit_regions.iter().find(|r| r.id == id).unwrap().rect;
    let row = region(HitId::SettingsSlot(1));
    let bar = region(HitId::ScrollBar(ScrollArea::Settings));
    let pos = (row.x, row.y);
    assert!(app.handle_mouse_move(row.x, row.y));
    let frame = terminal.draw(|f| app.render(f)).unwrap();
    assert_eq!(frame.buffer[pos].symbol(), "›");
    assert_eq!(frame.buffer[pos].bg, theme::HOVER_BUTTON_BG);
    assert_eq!(frame.buffer[(row.x, row.y - 1)].symbol(), "▸");
    app.handle_scroll(row.x, row.y, 3);
    let frame = terminal.draw(|f| app.render(f)).unwrap();
    assert_eq!(frame.buffer[pos].symbol(), "›");
    assert_eq!(frame.buffer[(row.x + 2, row.y)].symbol(), "扫");
    assert_eq!((app.settings.scroll, app.settings.selected), (3, 0));
    app.handle_left_down(bar.x, bar.y);
    app.drag_scroll(ScrollArea::Settings, bar.bottom() - 1);
    terminal.draw(|f| app.render(f)).unwrap();
    assert_eq!(app.settings.scroll, app.settings.max_scroll);
    assert_eq!(app.settings.selected, 0);
    assert!(app.hover.is_none());
    app.handle_key(KeyCode::Enter.into());
    assert_eq!(app.settings.scroll, 0);
    assert!(app.input.is_none());
    app.handle_key(KeyCode::Enter.into());
    assert!(matches!(
        app.input.unwrap().purpose,
        InputPurpose::SettingText {
            field: SettingField::AcpCommand
        }
    ));
}

#[test]
fn scrolling_from_disabled_setting_restores_hover_under_stationary_pointer() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.config.low_bandwidth = true;
    app.open_settings();
    let mut terminal = Terminal::new(TestBackend::new(66, 16)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    app.handle_key(KeyCode::End.into());
    terminal.draw(|f| app.render(f)).unwrap();
    let slot = app.settings.view_h - 2;
    let row = app
        .hit_regions
        .iter()
        .find(|r| r.id == HitId::SettingsSlot(slot))
        .unwrap()
        .rect;
    let pos = (row.x, row.y);
    app.handle_mouse_move(row.x, row.y);
    app.handle_left_down(row.x, row.y);
    assert_eq!(app.settings.selected, SettingField::ALL.len() - 1);
    assert_eq!(
        terminal.draw(|f| app.render(f)).unwrap().buffer[pos].symbol(),
        " "
    );
    app.handle_scroll(row.x, row.y, -3);
    assert_eq!(
        terminal.draw(|f| app.render(f)).unwrap().buffer[pos].symbol(),
        "›"
    );
}

#[test]
fn history_menu_uses_scrolled_row_and_restores_picker_on_cancel() {
    use crate::history::Operation;
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    let targets = vec![test_repo("first", "main"), test_repo("second", "topic")];
    app.open_picker(PickerKind::History(1), ActionId::Log, targets, true);
    let commits = (0..30).map(|i| crate::refs::CommitInfo {
        merge: i == 4,
        hash: format!("{i:040x}"), short: format!("{i:08x}"),
        subject: format!("change {i}"), author: "Test".into(), date: "2026-01-01".into(),
    }).collect();
    app.handle_app_event(AppEvent::Commits { seq: app.picker_seq, skip: 0, result: Ok((commits, false)) });
    let mut terminal = Terminal::new(TestBackend::new(30, 13)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    let row = app.hit_regions.iter().find(|r| r.id == HitId::PickerSlot(1)).unwrap().rect;
    app.handle_scroll(row.x, row.y, 3);
    terminal.draw(|f| app.render(f)).unwrap();
    app.handle_right_down(row.x, row.y);
    let menu = app.menu.as_ref().unwrap();
    assert!(menu.summary.contains("change 4"));
    for label in ["撤销此提交", "拣选此提交"] {
        let item = menu.entries.iter().find(|e| e.label == label).unwrap();
        assert!(!item.enabled && item.hint == "合并提交");
    }
    app.handle_key(KeyCode::End.into());
    app.handle_key(KeyCode::Enter.into());
    terminal.draw(|f| app.render(f)).unwrap();
    let confirm = app.confirm.as_ref().unwrap();
    assert_eq!(confirm.targets.len(), 1);
    assert_eq!(confirm.targets[0].path, "second");
    let plan = &confirm.history.as_ref().unwrap().1;
    assert_eq!(plan.op, Operation::Hard);
    assert_eq!(plan.hash, format!("{:040x}", 4));
    app.handle_key(KeyCode::Esc.into());
    let picker = app.picker.as_ref().unwrap();
    assert_eq!((picker.selected, picker.scroll), (4, 3));
    assert!(app.result.is_none() && app.confirm.is_none());
    app.handle_key(KeyCode::Home.into());
    app.handle_key(KeyCode::F(10).into());
    let entries = &app.menu.as_ref().unwrap().entries;
    assert!(entries.iter().any(|e| e.label == "重置 Hard" && !e.enabled));
    assert!(entries.iter().any(|e| e.label == "撤销此提交" && e.enabled));
}

#[test]
fn log_stays_read_only_and_restores_the_selected_commit_and_repo() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.mode = Mode::Batch;
    let mut repo = test_repo("missing-history-test-repo", "main");
    repo.head = "abc12345".into();
    let targets = vec![test_repo("unborn", "main"), repo];
    app.execute_action_flow(ActionId::Log, targets, true);
    assert_eq!(app.picker.as_ref().unwrap().selected, 1);
    app.picker_confirm();
    app.handle_app_event(AppEvent::Commits {
        seq: app.picker_seq,
        skip: 0,
        result: Ok(((0..30).map(|i| crate::refs::CommitInfo {
            merge: false,
            hash: format!("{i:040x}"), short: format!("{i:08x}"),
            subject: format!("change {i}"), author: "Test".into(), date: "2026-01-01".into(),
        }).collect(), true)),
    });
    let mut terminal = Terminal::new(TestBackend::new(50, 16)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    app.handle_key(key(KeyCode::End));
    let scroll = app.picker.as_ref().unwrap().scroll;
    assert!(scroll > 0);
    app.handle_key(key(KeyCode::Char('i')));
    assert!(app.input.is_none());
    app.handle_key(key(KeyCode::Enter));
    assert!(app.in_history_diff());
    let seq = app.diff.as_ref().unwrap().seq;
    app.handle_app_event(AppEvent::HistoryLoaded { seq: seq + 1, result: Err("late".into()) });
    assert!(app.diff.as_ref().unwrap().loading);
    app.diff.as_mut().unwrap().files = Arc::from([ChangedFile {
        xy: "M".into(), path: "file".into(), renamed_from: None,
    }]);
    terminal.draw(|f| app.render(f)).unwrap();
    app.handle_key(key(KeyCode::Char('c')));
    assert!(app.commit_modal.is_none());
    app.handle_key(key(KeyCode::Char('m')));
    assert!(app.menu.as_ref().unwrap().entries.iter().all(|item| !matches!(item.action, MenuAction::FileAction(_))));
    app.handle_key(key(KeyCode::Esc));
    app.handle_key(key(KeyCode::Esc));
    let p = app.picker.as_ref().unwrap();
    assert_eq!((p.selected, p.scroll), (29, scroll));
    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.picker.as_ref().unwrap().selected, 1);
    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.mode, Mode::Batch);
    assert!(app.confirm.is_none() && app.result.is_none());
}

#[test]
fn picker_mouse_browses_without_moving_focus_and_click_uses_visible_row() {
    use crate::refs::PushRefs;
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.open_picker(
        PickerKind::Push,
        ActionId::Push,
        vec![test_repo("a", "main")],
        true,
    );
    app.handle_app_event(AppEvent::PushRefs {
        seq: app.picker_seq,
        lists: vec![Ok(PushRefs {
            remotes: (0..20).map(|i| format!("remote{i}")).collect(),
            local: vec!["main".into()],
            tracking: vec![],
        })],
    });
    let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
    terminal.draw(|f| app.render(f)).unwrap();
    let row = app
        .hit_regions
        .iter()
        .find(|r| r.id == HitId::PickerSlot(1))
        .unwrap()
        .rect;
    app.handle_mouse_move(row.x, row.y);
    app.handle_scroll(row.x, row.y, 3);
    terminal.draw(|f| app.render(f)).unwrap();
    let p = app.picker.as_ref().unwrap();
    assert_eq!((p.scroll, p.selected), (3, 0));
    app.handle_left_down(row.x, row.y);
    assert!(app.picker.as_ref().unwrap().summary.contains("remote4"));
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
        .find(|r| r.id == HitId::SettingsSlot(app.settings.selected - app.settings.scroll))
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
fn update_checks_respect_preferences_and_keep_repository_state() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.store.repos.push(test_repo("project", "main"));
    app.store.toggle_select(0);
    let newer = || {
        AppEvent::UpdateChecked(Ok((
            crate::update::Release {
                tag: "v20.0.0".into(),
                newer: true,
            },
            Duration::from_secs(100),
        )))
    };
    app.config.auto_check_updates = false;
    app.handle_app_event(newer());
    assert!(app.update.latest.is_none() && app.toast.is_none());
    app.config.auto_check_updates = true;
    app.handle_app_event(AppEvent::UpdateChecked(Err("超时")));
    assert!(app.toast.is_none() && app.update.next_check.is_some());
    app.handle_app_event(newer());
    assert!(app.toast.as_ref().unwrap().message.contains("v20.0.0"));
    app.open_settings();
    app.update.manual = true;
    app.handle_app_event(AppEvent::UpdateChecked(Err("无法连接 GitHub")));
    assert_eq!(
        app.setting_value(SettingField::CheckUpdates),
        "无法连接 GitHub"
    );
    assert_eq!(app.update.latest.unwrap().tag, "v20.0.0");
    assert!(app.store.selection.contains("project"));
    assert_eq!(app.mode, Mode::Settings);
    assert!(!app.busy && !app.update.checking);
}

#[test]
fn install_confirmation_cancel_and_retry_stay_in_settings() {
    let mut app = App::new(String::new(), DiscoverOptions::default(), Config::default());
    app.open_settings();
    app.update.latest = Some(crate::update::Release { tag: "v99.0.0".into(), newer: true });
    app.settings.selected = SettingField::ALL.iter().position(|&f| f == SettingField::InstallUpdate).unwrap();
    let mut terminal = Terminal::new(TestBackend::new(50, 20)).unwrap();
    terminal.draw(|frame| app.render(frame)).unwrap();
    app.handle_key(KeyCode::Enter.into());
    terminal.draw(|frame| app.render(frame)).unwrap();
    assert_eq!(app.mode, Mode::Confirm);
    assert!(!app.update.can_check());
    assert_eq!(app.hit_regions.len(), 2);
    assert!(app.hit_regions.iter().all(|hit| matches!(hit.id, HitId::ConfirmYes | HitId::ConfirmNo)));
    app.handle_key(KeyCode::Esc.into());
    assert_eq!(app.mode, Mode::Settings);
    assert!(app.update.can_check());
    app.handle_app_event(AppEvent::UpdateProgress(55));
    assert!(app.setting_value(SettingField::InstallUpdate).contains("55%"));
    app.handle_app_event(AppEvent::UpdateReady(Err("校验失败")));
    assert!(app.setting_value(SettingField::InstallUpdate).contains("重试"));
    assert_eq!(app.update.available(),Some("v99.0.0"));
    assert!(app.update.can_check());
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
