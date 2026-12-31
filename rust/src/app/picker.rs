use super::*;

const HISTORY_PAGE: usize = 30;

impl App {
    pub(super) fn open_picker(
        &mut self,
        kind: PickerKind,
        action: ActionId,
        targets: Vec<RepoInfo>,
        skip_unavailable: bool,
    ) {
        if kind == PickerKind::Model {
            self.open_model_picker();
            return;
        }
        let index = match kind {
            PickerKind::History(index) => index,
            _ => 0,
        };
        let Some(primary) = targets.get(index).cloned() else {
            return;
        };
        let origin_batch = self.mode == Mode::Batch;
        self.picker_seq += 1;
        let seq = self.picker_seq;
        let title = match kind {
            PickerKind::Push => "推送 · 选择远端",
            PickerKind::Branch => "切换分支",
            PickerKind::Commit => "重置到提交",
            PickerKind::HistoryRepos => "提交历史 · 选择仓库",
            PickerKind::History(_) => "提交历史 Log",
            PickerKind::Model => "选择 AI 模型",
        };
        let summary = match kind {
            PickerKind::HistoryRepos => format!("{} 个仓库 · Enter 查看历史", targets.len()),
            PickerKind::History(_) => format!("正在读取 {} 的提交…", primary.path),
            PickerKind::Push => format!("正在读取 {} 个仓库的远端与分支…", targets.len()),
            PickerKind::Branch => format!("正在读取 {} 个仓库的本地分支…", targets.len()),
            PickerKind::Commit => format!(
                "目标：{} · 正在读取 {} 的提交…",
                picker_target_summary(&targets),
                primary.path
            ),
            PickerKind::Model => String::new(),
        };
        let mut buttons = match kind {
            PickerKind::Branch | PickerKind::Push => vec![
                PickerButton {
                    id: "refresh".into(),
                    label: "刷新 r".into(),
                    danger: false,
                },
                PickerButton {
                    id: "manual".into(),
                    label: "手动输入 i".into(),
                    danger: false,
                },
                PickerButton {
                    id: "cancel".into(),
                    label: "取消 Esc".into(),
                    danger: true,
                },
            ],
            PickerKind::HistoryRepos => vec![PickerButton {
                id: "cancel".into(),
                label: "返回 Esc".into(),
                danger: false,
            }],
            PickerKind::Commit | PickerKind::History(_) => vec![
                PickerButton {
                    id: "more".into(),
                    label: "加载更多 +".into(),
                    danger: false,
                },
                PickerButton {
                    id: "refresh".into(),
                    label: "刷新 r".into(),
                    danger: false,
                },
                PickerButton {
                    id: "manual".into(),
                    label: "手动输入 i".into(),
                    danger: false,
                },
                PickerButton {
                    id: "cancel".into(),
                    label: "取消 Esc".into(),
                    danger: true,
                },
            ],
            PickerKind::Model => Vec::new(),
        };
        if kind == PickerKind::Push {
            buttons.retain(|b| b.id != "manual");
        }
        if matches!(kind, PickerKind::History(_)) {
            self.toast = None;
            buttons[2] = PickerButton {
                id: "copy".into(),
                label: "复制哈希 y".into(),
                danger: false,
            };
            buttons[3] = PickerButton {
                id: "cancel".into(),
                label: "返回 Esc".into(),
                danger: false,
            };
        }
        self.picker = Some(PickerState {
            merges: HashSet::new(),
            push: None,
            branch_lists: Vec::new(),
            kind,
            title: title.to_string(),
            summary,
            items: Vec::new(),
            selected: 0,
            scroll: 0,
            loading: true,
            loading_more: false,
            error: None,
            empty_text: match kind {
                PickerKind::Push => "无可用远端或本地分支".into(),
                PickerKind::Branch => "没有本地分支（按 i 手动输入）".to_string(),
                PickerKind::Commit => "没有提交（按 i 手动输入 ref）".to_string(),
                PickerKind::HistoryRepos | PickerKind::History(_) => "没有可查看的提交".into(),
                PickerKind::Model => String::new(),
            },
            has_more: false,
            action,
            targets: targets.clone(),
            primary_path: primary.path.clone(),
            origin_batch,
            skip_unavailable,
            seq,
            buttons,
            box_rect: Rect::default(),
            list_height: 0,
            scroll_max: 0,
        });
        self.mode = Mode::Picker;
        self.hover = None;
        let tx = self.tx.clone();
        let repo_abs = primary.abs_path.clone();
        match kind {
            PickerKind::Push => {
                let concurrency = self.concurrency;
                std::thread::spawn(move || {
                    let lists = map_pool(&targets, concurrency, |repo, _| {
                        if let Some(err) = &repo.error {
                            return Err(err.clone());
                        }
                        crate::refs::push_refs(&repo.abs_path)
                    });
                    let _ = tx.send(AppEvent::PushRefs { seq, lists });
                });
            }
            PickerKind::Branch => {
                let concurrency = self.concurrency;
                std::thread::spawn(move || {
                    let lists = map_pool(&targets, concurrency, |repo, _| {
                        if let Some(err) = &repo.error {
                            return Err(err.clone());
                        }
                        list_branches(&repo.abs_path)
                    });
                    let _ = tx.send(AppEvent::Branches { seq, lists });
                });
            }
            PickerKind::HistoryRepos => {
                let p = self.picker.as_mut().unwrap();
                p.loading = false;
                p.items = targets
                    .iter()
                    .map(|repo| {
                        let reason = unavailable_reason(ActionId::Log, repo);
                        PickerItem {
                            label: repo.path.clone(),
                            hint: repo.branch.clone(),
                            value: repo.abs_path.clone(),
                            active: false,
                            disabled: reason.is_some(),
                            reason: reason.unwrap_or_default(),
                        }
                    })
                    .collect();
                p.selected = p.items.iter().position(|it| !it.disabled).unwrap_or(0);
            }
            PickerKind::Commit | PickerKind::History(_) => {
                let limit = if kind == PickerKind::Commit {
                    10
                } else {
                    HISTORY_PAGE
                };
                std::thread::spawn(move || {
                    let result = list_commits(&repo_abs, "HEAD", 0, limit);
                    let _ = tx.send(AppEvent::Commits {
                        seq,
                        skip: 0,
                        result,
                    });
                });
            }
            PickerKind::Model => {}
        }
    }

    pub(super) fn picker_move(&mut self, delta: isize) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if p.items.is_empty() {
            return;
        }
        let mut idx = p.selected as isize;
        let len = p.items.len() as isize;
        loop {
            idx += delta;
            if idx < 0 || idx >= len {
                break;
            }
            if !p.items[idx as usize].disabled {
                p.selected = idx as usize;
                break;
            }
        }
        p.reveal_selected();
    }

    fn picker_edge(&mut self, last: bool) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let target = if last {
            p.items.iter().rposition(|it| !it.disabled)
        } else {
            p.items.iter().position(|it| !it.disabled)
        };
        if let Some(i) = target {
            p.selected = i;
            p.reveal_selected();
        }
    }

    pub(super) fn picker_confirm(&mut self) {
        let Some(p) = self.picker.as_ref() else {
            return;
        };
        let Some(item) = p.items.get(p.selected) else {
            return;
        };
        if item.disabled {
            return;
        }
        let value = item.value.clone();
        let kind = p.kind;
        if kind == PickerKind::Push {
            self.choose_push(value);
            return;
        }
        if let PickerKind::History(index) = kind {
            if !p.loading_more {
                self.toast = None;
                self.open_history_diff(index, value, None);
            }
            return;
        }
        let action = p.action;
        let targets = p.targets.clone();
        let skip = p.skip_unavailable;
        match kind {
            PickerKind::Branch => {
                let lists = self.picker.take().unwrap().branch_lists;
                self.mode = Mode::List;
                let checks = lists
                    .iter()
                    .map(|list| crate::actions::checkout_skip_reason(list, &value))
                    .collect();
                self.start_batch(action, &value, targets, skip, checks);
            }
            PickerKind::Push | PickerKind::History(_) => unreachable!(),
            PickerKind::HistoryRepos => {
                let index = p.selected;
                self.mode = if p.origin_batch {
                    Mode::Batch
                } else {
                    Mode::List
                };
                self.open_picker(PickerKind::History(index), action, targets, skip);
            }
            PickerKind::Commit => {
                self.mode = if p.origin_batch {
                    Mode::Batch
                } else {
                    Mode::List
                };
                self.picker = None;
                self.open_confirm(action, value, targets, skip);
            }
            PickerKind::Model => {
                self.config.acp_model = value;
                self.picker = None;
                self.mode = Mode::Settings;
                self.persist_config("AI 模型已保存");
            }
        }
    }

    pub(super) fn picker_cancel(&mut self) {
        let Some(p) = self.picker.take() else { return };
        self.mode = match p.kind {
            PickerKind::Model => Mode::Settings,
            _ if p.origin_batch => Mode::Batch,
            _ => Mode::List,
        };
        if let PickerKind::History(index) = p.kind {
            self.toast = None;
            if p.targets.len() > 1 {
                self.open_picker(PickerKind::HistoryRepos, ActionId::Log, p.targets, true);
                self.picker.as_mut().unwrap().selected = index;
            }
        }
        self.hover = None;
    }

    fn picker_refresh(&mut self) {
        let Some(p) = self.picker.as_ref() else {
            return;
        };
        let kind = p.kind;
        if kind == PickerKind::Model {
            self.open_model_picker();
            return;
        }
        let action = p.action;
        let targets = p.targets.clone();
        let skip = p.skip_unavailable;
        self.mode = if p.origin_batch {
            Mode::Batch
        } else {
            Mode::List
        };
        self.open_picker(kind, action, targets, skip);
    }

    fn picker_manual_input(&mut self) {
        if self
            .picker
            .as_ref()
            .is_some_and(|p| p.action == ActionId::Log)
        {
            return;
        }
        if self
            .picker
            .as_ref()
            .is_some_and(|p| p.kind == PickerKind::Push)
        {
            self.manual_push_target();
            return;
        }
        let Some(p) = self.picker.take() else { return };
        if p.kind == PickerKind::Model {
            self.mode = Mode::Settings;
            self.open_setting_input(SettingField::AcpModel);
            return;
        }
        let return_mode = if p.origin_batch {
            Mode::Batch
        } else {
            Mode::List
        };
        self.mode = return_mode;
        self.open_prompt(p.action, p.targets, p.skip_unavailable, return_mode);
    }

    fn picker_load_more(&mut self) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let (index, limit) = match p.kind {
            PickerKind::Commit => (0, 10),
            PickerKind::History(i) => (i, HISTORY_PAGE),
            _ => return,
        };
        if p.loading_more || p.loading {
            return;
        }
        if !p.has_more {
            self.show_toast("没有更多提交了", theme::MUTED);
            return;
        }
        p.loading_more = true;
        p.summary = format!("正在加载更多提交… · {}", p.primary_path);
        let seq = p.seq;
        let skip = p.items.len();
        let abs = p.targets[index].abs_path.clone();
        let tip = p.items[0].value.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = list_commits(&abs, &tip, skip, limit);
            let _ = tx.send(AppEvent::Commits { seq, skip, result });
        });
    }

    pub(super) fn handle_picker_key(&mut self, key: KeyEvent) {
        self.hover = None;
        match key.code {
            KeyCode::Char('y') => self.copy_history_hash(),
            KeyCode::Char('m') | KeyCode::F(10) | KeyCode::Menu => self.history_menu(None),
            KeyCode::Backspace | KeyCode::Left => self.push_back(),
            KeyCode::Esc => self.picker_cancel(),
            KeyCode::Up | KeyCode::Char('k') => self.picker_move(-1),
            KeyCode::Down | KeyCode::Char('j') => self.picker_move(1),
            KeyCode::PageUp => {
                for _ in 0..8 {
                    self.picker_move(-1);
                }
            }
            KeyCode::PageDown => {
                for _ in 0..8 {
                    self.picker_move(1);
                }
            }
            KeyCode::Home | KeyCode::Char('g') => self.picker_edge(false),
            KeyCode::End | KeyCode::Char('G') => self.picker_edge(true),
            KeyCode::Enter | KeyCode::Char('\n') => {
                if !self
                    .picker
                    .as_mut()
                    .is_some_and(PickerState::reveal_selected)
                {
                    self.picker_confirm();
                }
            }
            KeyCode::Char('r') => self.picker_refresh(),
            KeyCode::Char('i') => self.picker_manual_input(),
            KeyCode::Char('+') => self.picker_load_more(),
            _ => {}
        }
    }

    pub(super) fn handle_picker_button(&mut self, id: &str) {
        match id {
            "copy" => self.copy_history_hash(),
            "back" => self.push_back(),
            "refresh" => self.picker_refresh(),
            "manual" => self.picker_manual_input(),
            "cancel" => self.picker_cancel(),
            "more" => self.picker_load_more(),
            _ => {}
        }
    }

    fn copy_history_hash(&mut self) {
        let Some(p) = self
            .picker
            .as_mut()
            .filter(|p| matches!(p.kind, PickerKind::History(_)))
        else {
            return;
        };
        p.reveal_selected();
        if let Some(item) = p.items.get(p.selected) {
            let hash = item.value.clone();
            self.copy_with_toast(&hash, "提交哈希");
        }
    }
}
