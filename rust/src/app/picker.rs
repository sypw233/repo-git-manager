use super::*;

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
        let Some(primary) = targets.first().cloned() else {
            return;
        };
        let origin_batch = self.mode == Mode::Batch;
        self.picker_seq += 1;
        let seq = self.picker_seq;
        let title = match kind {
            PickerKind::Push => "推送 · 选择远端",
            PickerKind::Branch => "切换分支",
            PickerKind::Commit => "重置到提交",
            PickerKind::Model => "选择 AI 模型",
        };
        let summary = match kind {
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
            PickerKind::Commit => vec![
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
        self.picker = Some(PickerState {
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
            list_height: 10,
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
            PickerKind::Commit => {
                let repo_abs2 = repo_abs.clone();
                std::thread::spawn(move || {
                    let result = list_commits(&repo_abs2, 0, 10);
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
                return;
            }
            if !p.items[idx as usize].disabled {
                p.selected = idx as usize;
                break;
            }
        }
        let h = p.list_height.max(1);
        if p.selected < p.scroll {
            p.scroll = p.selected;
        } else if p.selected >= p.scroll + h {
            p.scroll = p.selected + 1 - h;
        }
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
            let h = p.list_height.max(1);
            if p.selected < p.scroll {
                p.scroll = p.selected;
            } else if p.selected >= p.scroll + h {
                p.scroll = p.selected + 1 - h;
            }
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
            PickerKind::Push => unreachable!(),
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
        if p.kind != PickerKind::Commit {
            return;
        }
        if p.loading_more || p.loading {
            return;
        }
        if !p.has_more {
            self.show_toast("没有更多提交了", theme::MUTED);
            return;
        }
        p.loading_more = true;
        p.summary = format!(
            "目标：{} · 正在加载更多提交…",
            picker_target_summary(&p.targets)
        );
        let seq = p.seq;
        let skip = p.items.len();
        let abs = p.targets[0].abs_path.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = list_commits(&abs, skip, 10);
            let _ = tx.send(AppEvent::Commits { seq, skip, result });
        });
    }

    pub(super) fn handle_picker_key(&mut self, key: KeyEvent) {
        match key.code {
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
            KeyCode::Enter | KeyCode::Char('\n') => self.picker_confirm(),
            KeyCode::Char('r') => self.picker_refresh(),
            KeyCode::Char('i') => self.picker_manual_input(),
            KeyCode::Char('+') => self.picker_load_more(),
            _ => {}
        }
    }

    pub(super) fn handle_picker_button(&mut self, id: &str) {
        match id {
            "back" => self.push_back(),
            "refresh" => self.picker_refresh(),
            "manual" => self.picker_manual_input(),
            "cancel" => self.picker_cancel(),
            "more" => self.picker_load_more(),
            _ => {}
        }
    }
}
