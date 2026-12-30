use super::*;

impl App {
    pub fn open_settings(&mut self) {
        if self.busy {
            return;
        }
        self.mode = Mode::Settings;
        self.input = None;
        self.menu = None;
        self.picker = None;
        self.hover = None;
        self.toast = None;
        self.settings.selected = 0;
        self.settings.scroll = 0;
    }

    pub(super) fn close_settings(&mut self) {
        self.mode = Mode::List;
        self.hover = None;
        self.maybe_load_cursor_remote();
    }

    pub fn setting_value(&self, field: SettingField) -> String {
        match field {
            SettingField::SyncOutput => match self.config.sync_output {
                None => "自动",
                Some(true) => "开启",
                Some(false) => "关闭",
            }
            .into(),
            SettingField::LowBandwidth => (if self.config.low_bandwidth {
                "开 · 30 FPS"
            } else {
                "关 · 60 FPS"
            })
            .into(),
            SettingField::MenuShadow | SettingField::DimPopups => {
                let enabled = if field == SettingField::MenuShadow {
                    self.config.menu_shadow
                } else {
                    self.config.dim_popups
                };
                if self.config.low_bandwidth {
                    "低带宽已关闭"
                } else if enabled {
                    "开"
                } else {
                    "关"
                }
                .into()
            }
            SettingField::Diagnostics => "查看 F12".into(),
            SettingField::CommitPrompt => if self.config.commit_prompt.trim().is_empty() {
                "默认"
            } else {
                "自定义"
            }
            .into(),
            SettingField::AcpCommand => self.config.acp_command.clone(),
            SettingField::AcpTimeout => self.config.acp_timeout.to_string(),
            SettingField::AcpModel => {
                if self.config.acp_model.trim().is_empty() {
                    "Agent 默认".to_string()
                } else {
                    self.config.acp_model.clone()
                }
            }
            SettingField::Concurrency => self.config.concurrency.to_string(),
            SettingField::DefaultSort => self.config.default_sort.label().to_string(),
            SettingField::DefaultSortDesc => {
                if self.config.default_sort_desc {
                    "降序 ↓".to_string()
                } else {
                    "升序 ↑".to_string()
                }
            }
            SettingField::DefaultDirtyOnly => {
                if self.config.default_dirty_only {
                    "开".to_string()
                } else {
                    "关".to_string()
                }
            }
            SettingField::AutoRemote => {
                if self.config.auto_remote {
                    "开".to_string()
                } else {
                    "关".to_string()
                }
            }
        }
    }

    pub fn setting_hint(&self, field: SettingField) -> String {
        let env_override = match field {
            SettingField::AcpCommand => std::env::var("RGM_ACP_COMMAND")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|_| "RGM_ACP_COMMAND"),
            SettingField::AcpTimeout => std::env::var("RGM_ACP_TIMEOUT")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|_| "RGM_ACP_TIMEOUT"),
            SettingField::Concurrency => std::env::var("RGM_CONCURRENCY")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|_| "RGM_CONCURRENCY"),
            _ => None,
        };
        let base = match field {
            SettingField::SyncOutput => "自动仅对 ≥1 KiB 的更新发送同步标记",
            SettingField::LowBandwidth => "降低连续交互帧率，关闭阴影和可选压暗",
            SettingField::MenuShadow | SettingField::DimPopups if self.config.low_bandwidth => {
                "请先关闭低带宽模式"
            }
            SettingField::DimPopups => "危险操作确认始终压暗背景",
            SettingField::MenuShadow => "切换菜单右侧和下方阴影",
            SettingField::Diagnostics => "查看上一帧的耗时与输出量",
            SettingField::AcpModel => "Enter 获取并选择模型",
            SettingField::CommitPrompt => "编辑生成规范和多行模板",
            SettingField::DefaultSort => "Enter 切换字段",
            SettingField::DefaultSortDesc => "Enter 切换方向",
            SettingField::DefaultDirtyOnly | SettingField::AutoRemote => "Enter 切换开关",
            _ => "Enter 编辑",
        };
        match env_override {
            Some(var) => format!("{} · 环境变量 {} 覆盖", base, var),
            None => base.to_string(),
        }
    }

    pub(super) fn open_setting_input(&mut self, field: SettingField) {
        let value = match field {
            SettingField::CommitPrompt if self.config.commit_prompt.trim().is_empty() => {
                acp::DEFAULT_PROMPT.into()
            }
            SettingField::CommitPrompt => self.config.commit_prompt.clone(),
            SettingField::AcpCommand => self.config.acp_command.clone(),
            SettingField::AcpTimeout => self.config.acp_timeout.to_string(),
            SettingField::AcpModel => self.config.acp_model.clone(),
            SettingField::Concurrency => self.config.concurrency.to_string(),
            _ => String::new(),
        };
        let placeholder = match field {
            SettingField::AcpCommand => "如 opencode acp 或 my-agent --acp",
            SettingField::AcpTimeout => "5 - 600，默认 90",
            SettingField::AcpModel => "留空使用 Agent 默认，或输入模型 ID",
            SettingField::Concurrency => "1 - 32，默认 8",
            _ => "",
        };
        self.input = Some(InputState {
            purpose: InputPurpose::SettingText { field },
            label: field.label().to_string(),
            placeholder: placeholder.to_string(),
            value: value.clone(),
            cursor: value.chars().count(),
            error: None,
            validate: None,
        });
        self.toast = None;
        self.hover = None;
    }

    pub(super) fn persist_config(&mut self, msg: &str) {
        match self.config.save() {
            Ok(()) => self.show_toast(msg, theme::GREEN),
            Err(e) => self.show_toast(&format!("保存设置失败：{}", e), theme::RED),
        }
    }

    pub(super) fn activate_setting_row(&mut self) {
        let Some(&field) = SettingField::ALL.get(self.settings.selected) else {
            return;
        };
        match field {
            SettingField::Diagnostics => self.diagnostics = true,
            SettingField::SyncOutput
            | SettingField::LowBandwidth
            | SettingField::DimPopups
            | SettingField::MenuShadow => {
                match field {
                    SettingField::SyncOutput => {
                        self.config.sync_output = match self.config.sync_output {
                            None => Some(true),
                            Some(true) => Some(false),
                            Some(false) => None,
                        }
                    }
                    SettingField::LowBandwidth => {
                        self.config.low_bandwidth = !self.config.low_bandwidth
                    }
                    _ if self.config.low_bandwidth => return,
                    SettingField::DimPopups => self.config.dim_popups = !self.config.dim_popups,
                    _ => self.config.menu_shadow = !self.config.menu_shadow,
                }
                self.persist_config(&format!("{}：{}", field.label(), self.setting_value(field)));
            }
            SettingField::AcpModel => self.open_model_picker(),
            SettingField::DefaultSort => {
                let idx = SortField::ALL
                    .iter()
                    .position(|f| *f == self.config.default_sort)
                    .unwrap_or(0);
                let next = SortField::ALL[(idx + 1) % SortField::ALL.len()];
                self.config.default_sort = next;
                self.store
                    .set_sort(next, Some(self.config.default_sort_desc));
                self.rebuild_rows();
                self.persist_config(&format!("默认排序：{}", next.label()));
            }
            SettingField::DefaultSortDesc => {
                self.config.default_sort_desc = !self.config.default_sort_desc;
                self.store
                    .set_sort(self.store.sort.field, Some(self.config.default_sort_desc));
                self.rebuild_rows();
                let msg = format!(
                    "默认排序方向：{}",
                    if self.config.default_sort_desc {
                        "降序 ↓"
                    } else {
                        "升序 ↑"
                    }
                );
                self.persist_config(&msg);
            }
            SettingField::DefaultDirtyOnly => {
                self.config.default_dirty_only = !self.config.default_dirty_only;
                self.store.dirty_only = self.config.default_dirty_only;
                self.rebuild_rows();
                let msg = format!(
                    "启动仅看改动：{}",
                    if self.config.default_dirty_only {
                        "开"
                    } else {
                        "关"
                    }
                );
                self.persist_config(&msg);
            }
            SettingField::AutoRemote => {
                self.config.auto_remote = !self.config.auto_remote;
                let msg = format!(
                    "自动获取远端：{}",
                    if self.config.auto_remote {
                        "开"
                    } else {
                        "关"
                    }
                );
                self.persist_config(&msg);
            }
            _ => self.open_setting_input(field),
        }
    }

    fn settings_move(&mut self, delta: isize) {
        let len = SettingField::ALL.len() as isize;
        let next = (self.settings.selected as isize + delta).clamp(0, len - 1) as usize;
        self.settings.selected = next;
        self.ensure_settings_visible();
    }

    fn settings_edge(&mut self, last: bool) {
        self.settings.selected = if last {
            SettingField::ALL.len().saturating_sub(1)
        } else {
            0
        };
        self.ensure_settings_visible();
    }

    pub(crate) fn ensure_settings_visible(&mut self) {
        let h = self.settings.view_h.max(1);
        if self.settings.selected < self.settings.scroll {
            self.settings.scroll = self.settings.selected;
        } else if self.settings.selected >= self.settings.scroll + h {
            self.settings.scroll = self.settings.selected + 1 - h;
        }
        let max_scroll = SettingField::ALL.len().saturating_sub(h);
        if self.settings.scroll > max_scroll {
            self.settings.scroll = max_scroll;
        }
        self.settings.max_scroll = max_scroll;
    }

    pub(super) fn handle_settings_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.close_settings(),
            KeyCode::Up | KeyCode::Char('k') => self.settings_move(-1),
            KeyCode::Down | KeyCode::Char('j') => self.settings_move(1),
            KeyCode::PageUp => self.settings_move(-5),
            KeyCode::PageDown => self.settings_move(5),
            KeyCode::Home | KeyCode::Char('g') => self.settings_edge(false),
            KeyCode::End | KeyCode::Char('G') => self.settings_edge(true),
            KeyCode::Enter | KeyCode::Char('\n') | KeyCode::Char(' ') => {
                self.activate_setting_row();
            }
            KeyCode::Char('r') => self.open_model_picker(),
            _ => {}
        }
    }

    pub(super) fn open_model_picker(&mut self) {
        self.picker_seq += 1;
        let seq = self.picker_seq;
        self.picker = Some(PickerState {
            push: None,
            branch_lists: Vec::new(),
            kind: PickerKind::Model,
            title: "选择 AI 模型".to_string(),
            summary: "正在连接 Agent 获取模型列表…".to_string(),
            items: Vec::new(),
            selected: 0,
            scroll: 0,
            loading: true,
            loading_more: false,
            error: None,
            empty_text: "正在连接 Agent…".to_string(),
            has_more: false,
            action: ActionId::Status,
            targets: Vec::new(),
            primary_path: self.root.clone(),
            origin_batch: false,
            skip_unavailable: false,
            seq,
            buttons: vec![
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
            box_rect: Rect::default(),
            list_height: 10,
            scroll_max: 0,
        });
        self.mode = Mode::Settings;
        self.hover = None;
        let tx = self.tx.clone();
        let command = self.config.effective_acp_command();
        let timeout = self.config.effective_acp_timeout();
        let cwd = PathBuf::from(&self.root);
        std::thread::spawn(move || {
            let result = acp::fetch_models(&cwd, &command, timeout);
            let _ = tx.send(AppEvent::Models { seq, result });
        });
    }
}
