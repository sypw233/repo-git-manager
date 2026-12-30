use super::*;

impl App {
    pub(super) fn enter_diff(&mut self, select_file: Option<&str>) {
        let Some(row) = self.current_row() else {
            return;
        };
        let repo_abs = match row {
            ListRow::Repo { index, .. } => Some(self.store.repos[index].abs_path.clone()),
            ListRow::Dir { repos, .. } => repos
                .iter()
                .map(|&i| &self.store.repos[i])
                .find(|r| !r.changes.is_empty())
                .map(|r| r.abs_path.clone()),
        };
        let Some(abs) = repo_abs else {
            self.show_toast("没有可查看的改动", theme::YELLOW);
            return;
        };
        self.enter_diff_for(&abs, select_file);
    }

    pub(super) fn enter_diff_for(&mut self, repo_abs: &str, select_file: Option<&str>) {
        let Some(fresh) = self.repo_by_abs(repo_abs) else {
            return;
        };
        if !self.latest_refresh.contains_key(repo_abs) {
            self.spawn_refresh(vec![fresh.clone()], None);
        }
        let mut selected = 0;
        if let Some(path) = select_file {
            if let Some(pos) = fresh.changes.iter().position(|f| f.path == path) {
                selected = pos;
            }
        }
        self.diff_seq += 1;
        let seq = self.diff_seq;
        self.diff = Some(DiffState {
            repo: fresh.clone(),
            files: fresh.changes.clone(),
            selected,
            file_scroll: 0,
            scroll: 0,
            diff: None,
            loading: true,
            error: None,
            seq,
            view_h: 10,
            max_scroll: 0,
            files_view: Rect::default(),
            wrapped: Vec::new(),
        });
        self.diff_scroll = 0;
        self.diff_sel = None;
        self.diff_lines.clear();
        self.diff_view = None;
        self.pane_drag = None;
        self.mode = Mode::Diff;
        self.clear_detail_selection();
        self.hover = None;
        self.load_selected_diff();
    }

    pub(super) fn refresh_open_diff(&mut self, background: bool) {
        let Some(d) = self.diff.as_mut() else { return };
        let Some(fresh) = self
            .store
            .repos
            .iter()
            .find(|r| r.abs_path == d.repo.abs_path)
        else {
            return;
        };
        if fresh.changes.is_empty() {
            let error = fresh.error.clone();
            if self.mode == Mode::Diff {
                self.menu = None;
                self.close_diff();
                if let Some(err) = error {
                    self.show_toast(&format!("读取仓库失败：{err}"), theme::RED);
                } else if background {
                    self.show_toast("没有可查看的改动", theme::YELLOW);
                }
            } else {
                self.diff = None;
                self.backdrop = None;
                if let Some(confirm) = &mut self.confirm {
                    if confirm.origin == Mode::Diff {
                        confirm.origin = Mode::List;
                    }
                }
            }
            return;
        }
        let old = d.files.get(d.selected);
        let selected = fresh
            .changes
            .iter()
            .position(|f| Some(&f.path) == old.map(|f| &f.path))
            .unwrap_or_else(|| d.selected.min(fresh.changes.len() - 1));
        let reload = !background || old != fresh.changes.get(selected) || d.repo.head != fresh.head;
        d.repo = fresh.clone();
        d.files = fresh.changes.clone();
        d.selected = selected;
        d.file_scroll = d.file_scroll.min(d.max_file_scroll());
        if reload {
            self.load_selected_diff();
        }
    }

    pub(super) fn load_selected_diff(&mut self) {
        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        let Some(file) = diff.files.get(diff.selected).cloned() else {
            return;
        };
        self.diff_seq += 1;
        let seq = self.diff_seq;
        let repo_abs = diff.repo.abs_path.clone();
        if let Some(d) = self.diff.as_mut() {
            d.reveal_file();
            d.seq = seq;
            d.loading = true;
            d.diff = None;
            d.wrapped.clear();
            d.error = None;
            d.scroll = 0;
        }
        self.diff_scroll = 0;
        self.diff_sel = None;
        self.diff_lines.clear();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = load_file_diff(&repo_abs, file);
            let _ = tx.send(AppEvent::DiffLoaded { seq, result });
        });
    }

    fn diff_move_file(&mut self, delta: isize) {
        let Some(diff) = self.diff.as_mut() else {
            return;
        };
        if diff.files.is_empty() {
            return;
        }
        let next =
            (diff.selected as isize + delta).clamp(0, diff.files.len() as isize - 1) as usize;
        if next == diff.selected {
            diff.reveal_file();
            return;
        }
        diff.selected = next;
        self.load_selected_diff();
    }

    pub(super) fn select_diff_file_by_path(&mut self, path: &str) {
        let Some(diff) = self.diff.as_mut() else {
            return;
        };
        if let Some(pos) = diff.files.iter().position(|f| f.path == path) {
            diff.selected = pos;
            self.load_selected_diff();
        }
    }

    pub(super) fn diff_scroll_by(&mut self, delta: isize) {
        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        let max = diff.max_scroll;
        let next = (diff.scroll as isize + delta).clamp(0, max as isize) as usize;
        if let Some(d) = self.diff.as_mut() {
            d.scroll = next;
        }
        self.diff_scroll = next;
    }

    fn close_diff(&mut self) {
        self.diff = None;
        self.diff_sel = None;
        self.diff_lines.clear();
        self.diff_view = None;
        self.pane_drag = None;
        self.mode = Mode::List;
        self.hover = None;
    }

    pub(super) fn handle_diff_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                if self.diff_sel.is_some() {
                    self.clear_pane_selection(TextPane::Diff);
                    self.show_toast("已清除文本选区", theme::MUTED);
                } else {
                    self.close_diff();
                }
            }
            KeyCode::Char('q') | KeyCode::Char('d') => self.close_diff(),
            KeyCode::Up | KeyCode::Char('k') => self.diff_move_file(-1),
            KeyCode::Down | KeyCode::Char('j') => self.diff_move_file(1),
            KeyCode::PageUp => {
                self.diff_scroll_by(-((self.diff_view_h as isize * 85) / 100).max(1))
            }
            KeyCode::PageDown => {
                self.diff_scroll_by(((self.diff_view_h as isize * 85) / 100).max(1))
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.diff_scroll_by(-(self.diff_max_scroll as isize))
            }
            KeyCode::End | KeyCode::Char('G') => self.diff_scroll_by(self.diff_max_scroll as isize),
            KeyCode::Char('m') | KeyCode::F(10) => self.open_file_context_for_diff_cursor(None),
            KeyCode::Char(' ') => {
                if let Some(idx) = self.diff.as_ref().map(|d| d.selected) {
                    self.toggle_diff_file_check(idx);
                }
            }
            KeyCode::Char('a') => self.toggle_diff_all_checks(),
            KeyCode::Char('c') => self.open_commit_modal_diff(),
            _ => {}
        }
    }

    fn open_file_context_for_diff_cursor(&mut self, pointer: Option<(u16, u16)>) {
        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        let Some(file) = diff.files.get(diff.selected).cloned() else {
            return;
        };
        let (x, y) = pointer.unwrap_or((self.term_size.0 / 2, self.term_size.1 / 2));
        let repo = diff.repo.clone();
        self.open_file_context(repo, file, true, x, y);
    }

    pub(super) fn dispatch_diff_button(&mut self, key: &str) {
        match key {
            "back" => self.close_diff(),
            "prev" => self.diff_move_file(-1),
            "next" => self.diff_move_file(1),
            "pgup" => self.diff_scroll_by(-((self.diff_view_h as isize * 85) / 100).max(1)),
            "pgdn" => self.diff_scroll_by(((self.diff_view_h as isize * 85) / 100).max(1)),
            "top" => self.diff_scroll_by(-(self.diff_max_scroll as isize)),
            "bottom" => self.diff_scroll_by(self.diff_max_scroll as isize),
            "all" => self.toggle_diff_all_checks(),
            "commit" => self.open_commit_modal_diff(),
            "more" => self.open_overflow_popup(),
            _ => {}
        }
    }

    pub(super) fn toggle_diff_file_check(&mut self, idx: usize) {
        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        let Some(file) = diff.files.get(idx) else {
            return;
        };
        let abs = diff.repo.abs_path.clone();
        let path = file.path.clone();
        self.toggle_commit_file(&abs, &path);
    }

    fn toggle_diff_all_checks(&mut self) {
        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        let abs = diff.repo.abs_path.clone();
        let files = diff.files.clone();
        let all = self.commit_all_selected_for(&abs, &files);
        self.set_commit_all(&abs, !all);
    }
}
