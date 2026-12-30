use super::*;

impl App {
    fn commit_paths_default(repo: &RepoInfo) -> BTreeSet<String> {
        repo.changes.iter().map(|f| f.path.clone()).collect()
    }

    fn ensure_commit_entry(&mut self, repo: &RepoInfo) {
        if repo.changes.is_empty() {
            self.commit_selection.remove(&repo.abs_path);
            return;
        }
        self.commit_selection
            .entry(repo.abs_path.clone())
            .or_insert_with(|| Self::commit_paths_default(repo));
    }

    pub fn is_commit_file_selected(&self, repo_abs: &str, path: &str) -> bool {
        match self.commit_selection.get(repo_abs) {
            Some(set) => set.contains(path),
            None => true,
        }
    }

    pub fn commit_all_selected_for(&self, repo_abs: &str, changes: &[ChangedFile]) -> bool {
        !changes.is_empty()
            && changes
                .iter()
                .all(|f| self.is_commit_file_selected(repo_abs, &f.path))
    }

    pub(super) fn toggle_commit_file(&mut self, repo_abs: &str, path: &str) {
        if !self.commit_selection.contains_key(repo_abs) {
            self.set_commit_all(repo_abs, true);
        }
        if let Some(set) = self.commit_selection.get_mut(repo_abs) {
            if !set.remove(path) {
                set.insert(path.to_string());
            }
        }
    }

    pub(super) fn set_commit_all(&mut self, repo_abs: &str, select: bool) {
        let files = self
            .commit_modal
            .as_ref()
            .filter(|m| m.repo_abs == repo_abs)
            .map(|m| &m.files)
            .or_else(|| {
                self.store
                    .repos
                    .iter()
                    .find(|r| r.abs_path == repo_abs)
                    .map(|r| &r.changes)
            });
        let Some(files) = files else { return };
        let paths = if select {
            files.iter().map(|f| f.path.clone()).collect()
        } else {
            BTreeSet::new()
        };
        self.commit_selection.insert(repo_abs.to_string(), paths);
    }

    pub(super) fn prune_commit_selections(&mut self) {
        if self.commit_selection.is_empty() {
            return;
        }
        let repos: HashMap<_, _> = self
            .store
            .repos
            .iter()
            .map(|r| (r.abs_path.as_str(), r))
            .collect();
        self.commit_selection.retain(|abs, selected| {
            if self
                .commit_modal
                .as_ref()
                .is_some_and(|m| m.repo_abs == *abs)
            {
                return true;
            }
            let Some(repo) = repos.get(abs.as_str()) else {
                return false;
            };
            let paths: HashSet<_> = repo.changes.iter().map(|f| f.path.as_str()).collect();
            selected.retain(|path| paths.contains(path.as_str()));
            !paths.is_empty()
        });
    }

    pub(super) fn open_commit_modal_for(&mut self, repo: &RepoInfo, return_mode: Mode) {
        if repo.changes.is_empty() {
            self.show_toast("工作区干净，没有可提交的文件", theme::MUTED);
            return;
        }
        self.ensure_commit_entry(repo);
        self.mode = Mode::Commit;
        self.hover = None;
        self.menu = None;
        self.picker = None;
        self.input = None;
        self.toast = None;
        self.commit_modal = Some(CommitModal {
            repo_abs: repo.abs_path.clone(),
            repo_path: repo.path.clone(),
            files: repo.changes.clone(),
            message: String::new(),
            cursor: 0,
            error: None,
            submitting: false,
            generating: false,
            gen_started: None,
            gen_elapsed_secs: 0,
            gen_cancel: None,
            return_mode,
            box_rect: Rect::default(),
            msg_rect: Rect::default(),
            file_scroll: 0,
            file_view_h: 5,
            file_cursor: 0,
            files_focused: false,
            changes_truncated: repo.changes_truncated,
        });
    }

    pub(super) fn open_commit_modal_current(&mut self) {
        let Some(repo) = self.current_repo().cloned() else {
            self.show_toast("请选中一个仓库", theme::MUTED);
            return;
        };
        self.open_commit_modal_for(&repo, Mode::List);
    }

    pub(super) fn open_commit_modal_diff(&mut self) {
        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        let repo = diff.repo.clone();
        self.open_commit_modal_for(&repo, Mode::Diff);
    }

    pub(super) fn cancel_ai_generation(&mut self) {
        if let Some(modal) = self.commit_modal.as_mut() {
            if let Some(flag) = modal.gen_cancel.take() {
                flag.store(true, Ordering::SeqCst);
            }
            modal.generating = false;
            modal.gen_started = None;
        }
    }

    pub(super) fn close_commit_modal(&mut self) {
        if self.commit_modal.as_ref().is_some_and(|m| m.submitting) {
            return;
        }
        self.cancel_ai_generation();
        let Some(modal) = self.commit_modal.take() else {
            return;
        };
        self.prune_commit_selections();
        self.mode = match modal.return_mode {
            Mode::Diff if self.diff.is_some() => Mode::Diff,
            _ => Mode::List,
        };
        self.hover = None;
    }

    pub(super) fn start_ai_commit(&mut self) {
        let Some((repo_abs, repo_path, files, busy)) = self.commit_modal.as_ref().map(|m| {
            (
                m.repo_abs.clone(),
                m.repo_path.clone(),
                m.files.clone(),
                m.generating || m.submitting,
            )
        }) else {
            return;
        };
        if busy {
            return;
        }
        let selected: Vec<ChangedFile> = files
            .iter()
            .filter(|f| self.is_commit_file_selected(&repo_abs, &f.path))
            .cloned()
            .collect();
        if selected.is_empty() {
            if let Some(modal) = self.commit_modal.as_mut() {
                modal.error = Some("请先勾选至少一个文件再生成提交信息".to_string());
            }
            return;
        }
        let Some(modal) = self.commit_modal.as_mut() else {
            return;
        };
        self.ai_seq += 1;
        let seq = self.ai_seq;
        let cancel = Arc::new(AtomicBool::new(false));
        modal.gen_cancel = Some(cancel.clone());
        modal.generating = true;
        modal.gen_started = Some(Instant::now());
        modal.gen_elapsed_secs = 0;
        modal.error = None;
        let cwd = PathBuf::from(&repo_abs);
        let tx = self.tx.clone();
        let cfg = acp::AcpConfig {
            template: self.config.commit_prompt.clone(),
            command: self.config.effective_acp_command(),
            timeout_secs: self.config.effective_acp_timeout(),
            model: self.config.acp_model.clone(),
        };
        std::thread::spawn(move || {
            let result =
                acp::generate_commit_message(&cwd, &repo_path, &repo_abs, &selected, cancel, &cfg);
            let _ = tx.send(AppEvent::CommitAi { seq, result });
        });
    }

    pub(super) fn submit_commit_modal(&mut self) {
        let Some(modal) = &self.commit_modal else {
            return;
        };
        let message = modal.message.trim().to_string();
        if modal.submitting || modal.generating {
            return;
        }
        if message.is_empty() {
            if let Some(modal) = self.commit_modal.as_mut() {
                modal.error = Some("提交信息不能为空".to_string());
            }
            return;
        }
        let repo_abs = modal.repo_abs.clone();
        let files: Vec<_> = modal
            .files
            .iter()
            .filter(|f| self.is_commit_file_selected(&repo_abs, &f.path))
            .cloned()
            .collect();
        if files.is_empty() {
            if let Some(modal) = self.commit_modal.as_mut() {
                modal.error = Some("请至少勾选一个文件".to_string());
            }
            return;
        }
        let Some(modal) = self.commit_modal.as_mut() else {
            return;
        };
        modal.submitting = true;
        modal.error = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = commit_selected(&repo_abs, &files, &message);
            let _ = tx.send(AppEvent::CommitDone { repo_abs, result });
        });
    }

    pub(super) fn handle_commit_key(&mut self, key: KeyEvent) {
        if !self.commit_modal.as_ref().is_some_and(|m| !m.submitting) {
            return;
        }
        if key.code == KeyCode::Esc {
            self.close_commit_modal();
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(key.code, KeyCode::Char('g') | KeyCode::Char('G')) {
            let generating = self
                .commit_modal
                .as_ref()
                .map(|m| m.generating)
                .unwrap_or(false);
            if generating {
                self.cancel_ai_generation();
                self.show_toast("已取消 AI 生成", theme::MUTED);
            } else {
                self.start_ai_commit();
            }
            return;
        }
        if ctrl && matches!(key.code, KeyCode::Char('s') | KeyCode::Char('S')) {
            self.submit_commit_modal();
            return;
        }
        let Some(m) = &mut self.commit_modal else {
            return;
        };
        if m.submitting || m.generating {
            return;
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            m.files_focused = !m.files_focused;
            return;
        }
        if m.files_focused {
            let abs = m.repo_abs.clone();
            match key.code {
                KeyCode::Enter => m.files_focused = false,
                KeyCode::Up | KeyCode::Char('k') => m.file_cursor = m.file_cursor.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => {
                    m.file_cursor = (m.file_cursor + 1).min(m.files.len() - 1)
                }
                KeyCode::Home => m.file_cursor = 0,
                KeyCode::End => m.file_cursor = m.files.len() - 1,
                KeyCode::Char(' ') => {
                    let path = m.files[m.file_cursor].path.clone();
                    self.toggle_commit_file(&abs, &path);
                }
                KeyCode::Char('a') => {
                    let files = &self.commit_modal.as_ref().unwrap().files;
                    self.set_commit_all(&abs, !self.commit_all_selected_for(&abs, files));
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Enter | KeyCode::Char('\n') => {
                if let Some(modal) = self.commit_modal.as_mut() {
                    let byte_idx = char_to_byte(&modal.message, modal.cursor);
                    modal.message.insert(byte_idx, '\n');
                    modal.cursor += 1;
                    modal.error = None;
                }
            }
            KeyCode::Backspace => {
                if let Some(modal) = self.commit_modal.as_mut() {
                    if modal.cursor > 0 {
                        let byte_idx = char_to_byte(&modal.message, modal.cursor - 1);
                        let ch_len = modal.message[byte_idx..]
                            .chars()
                            .next()
                            .map(|c| c.len_utf8())
                            .unwrap_or(0);
                        modal.message.replace_range(byte_idx..byte_idx + ch_len, "");
                        modal.cursor -= 1;
                        modal.error = None;
                    }
                }
            }
            KeyCode::Delete => {
                if let Some(modal) = self.commit_modal.as_mut() {
                    let count = modal.message.chars().count();
                    if modal.cursor < count {
                        let byte_idx = char_to_byte(&modal.message, modal.cursor);
                        let ch_len = modal.message[byte_idx..]
                            .chars()
                            .next()
                            .map(|c| c.len_utf8())
                            .unwrap_or(0);
                        modal.message.replace_range(byte_idx..byte_idx + ch_len, "");
                        modal.error = None;
                    }
                }
            }
            KeyCode::Left => {
                if let Some(modal) = self.commit_modal.as_mut() {
                    modal.cursor = modal.cursor.saturating_sub(1);
                }
            }
            KeyCode::Right => {
                if let Some(modal) = self.commit_modal.as_mut() {
                    let count = modal.message.chars().count();
                    if modal.cursor < count {
                        modal.cursor += 1;
                    }
                }
            }
            KeyCode::Home | KeyCode::End | KeyCode::Up | KeyCode::Down => {
                m.cursor = line_cursor(&m.message, m.cursor, key.code);
            }
            KeyCode::Char(c) => {
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    || key.modifiers.contains(KeyModifiers::ALT)
                {
                    return;
                }
                if let Some(modal) = self.commit_modal.as_mut() {
                    let byte_idx = char_to_byte(&modal.message, modal.cursor);
                    modal.message.insert(byte_idx, c);
                    modal.cursor += 1;
                    modal.error = None;
                }
            }
            _ => {}
        }
    }
}
