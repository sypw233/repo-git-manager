use super::*;
use std::collections::VecDeque;

mod stamp;
use crate::diff::Revision;
use stamp::DiffKey;

#[derive(PartialEq, Eq)]
enum CacheKey {
    Worktree(Box<DiffKey>, bool),
    Commit(String, Option<String>, String, String, bool),
}

#[derive(Default)]
pub(super) struct DiffCache {
    ready: VecDeque<(CacheKey, Arc<FileDiff>)>,
    pending: HashMap<u64, CacheKey>,
}

impl DiffCache {
    fn get(&mut self, key: &CacheKey) -> Option<Arc<FileDiff>> {
        let index = self.ready.iter().position(|(saved, _)| saved == key)?;
        let entry = self.ready.remove(index)?;
        let result = entry.1.clone();
        self.ready.push_front(entry);
        Some(result)
    }
}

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
        self.begin_diff(fresh.clone(), fresh.changes.clone(), selected, None);
        self.load_selected_diff();
    }

    pub fn in_history_diff(&self) -> bool {
        self.diff.as_ref().is_some_and(|d| d.history.is_some())
    }

    pub(super) fn open_history_diff(&mut self, index: usize, hash: String, tip: Option<String>) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        let repo = picker.targets[index].clone();
        let abs = repo.abs_path.clone();
        let history = HistoryDiff {
            comparing: tip.is_some(),
            picker,
            revision: None,
        };
        self.begin_diff(repo, Arc::from([]), 0, Some(Box::new(history)));
        self.diff_seq += 1;
        let seq = self.diff_seq;
        self.diff.as_mut().unwrap().seq = seq;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = match tip {
                Some(tip) => Revision::range(&abs, hash, tip),
                None => Revision::load(&abs, hash),
            };
            let _ = tx.send(AppEvent::HistoryLoaded { seq, result });
        });
    }

    pub(super) fn finish_history(
        &mut self,
        seq: u64,
        result: Result<(Revision, Vec<ChangedFile>), String>,
    ) {
        let Some(d) = self.diff.as_mut().filter(|d| d.seq == seq) else {
            return;
        };
        let Some(history) = &mut d.history else {
            return;
        };
        d.loading = false;
        d.wrapped.clear();
        match result {
            Err(error) => d.error = Some(error),
            Ok((revision, files)) => {
                history.revision = Some(Arc::new(revision));
                d.files = files.into();
                self.load_selected_diff();
            }
        }
    }

    fn begin_diff(
        &mut self,
        repo: RepoInfo,
        files: Arc<[ChangedFile]>,
        selected: usize,
        history: Option<Box<HistoryDiff>>,
    ) {
        self.diff = Some(DiffState {
            full: false,
            changes: Vec::new(),
            focus_change: None,
            history,
            repo,
            files,
            selected,
            file_scroll: 0,
            scroll: 0,
            diff: None,
            loading: true,
            retried: false,
            error: None,
            seq: 0,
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
        self.scroll_drag = None;
        self.backdrop = None;
    }

    pub(super) fn refresh_open_diff(&mut self, background: bool) {
        if self.in_history_diff() {
            return;
        }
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
        let Some(diff) = self.diff.as_mut() else {
            return;
        };
        let Some(file) = diff.files.get(diff.selected).cloned() else {
            return;
        };
        diff.reveal_file();
        let full = diff.full;
        let repo_abs = diff.repo.abs_path.clone();
        let revision = diff.history.as_ref().and_then(|h| h.revision.clone());
        let key = match &revision {
            Some(rev) => Some(CacheKey::Commit(
                repo_abs.clone(),
                rev.parent.clone(),
                rev.hash.clone(),
                file.path.clone(),
                full,
            )),
            None => DiffKey::read(&repo_abs, &file).map(|k| CacheKey::Worktree(Box::new(k), full)),
        };
        let cached = key.as_ref().and_then(|key| self.diff_cache.get(key));
        if let (Some(current), Some(hit)) = (&diff.diff, &cached) {
            if Arc::ptr_eq(current, hit) {
                return;
            }
        }
        diff.diff = cached;
        diff.changes.clear();
        diff.focus_change = full.then_some(0);
        diff.loading = diff.diff.is_none();
        diff.retried = false;
        diff.seq = 0;
        diff.wrapped.clear();
        diff.error = None;
        diff.scroll = 0;
        self.diff_scroll = 0;
        self.diff_sel = None;
        self.diff_lines.clear();
        if !diff.loading {
            return;
        }
        if let Some(key) = &key {
            if let Some((&seq, _)) = self.diff_cache.pending.iter().find(|(_, k)| *k == key) {
                diff.seq = seq;
                return;
            }
        }
        self.diff_seq += 1;
        let seq = self.diff_seq;
        diff.seq = seq;
        if let Some(key) = key {
            self.diff_cache.pending.insert(seq, key);
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = match revision {
                Some(rev) => rev.patch(&repo_abs, file, full),
                None => load_file_diff(&repo_abs, file, full),
            };
            let _ = tx.send(AppEvent::DiffLoaded { seq, result });
        });
    }

    pub(super) fn finish_diff(&mut self, seq: u64, result: FileDiff) {
        let result = Arc::new(result);
        if let Some(key) = self.diff_cache.pending.remove(&seq) {
            if result.error.is_none() {
                if let CacheKey::Worktree(stamp, full) = &key {
                    if DiffKey::read(&stamp.repo, &stamp.file).as_ref() != Some(stamp.as_ref()) {
                        let Some(diff) = self.diff.as_mut().filter(|d| d.seq == seq) else {
                            return;
                        };
                        if diff.retried {
                            diff.loading = false;
                            diff.error = Some("文件或仓库持续变化，请重新选择文件".into());
                            diff.wrapped.clear();
                        } else {
                            self.load_selected_diff();
                            if let Some(diff) = &mut self.diff {
                                diff.retried = true;
                            }
                        }
                        return;
                    }
                    self.diff_cache.ready.retain(|(k, _)| !matches!(k, CacheKey::Worktree(other, mode) if mode == full && other.repo == stamp.repo && other.file.path == stamp.file.path));
                }
                let ready = &mut self.diff_cache.ready;
                if result.lines.len() <= 3004
                    && result.lines.iter().map(|l| l.text.len()).sum::<usize>() <= 1024 * 1024
                {
                    ready.push_front((key, result.clone()));
                    ready.truncate(32);
                }
            }
        }
        if let Some(diff) = self.diff.as_mut().filter(|d| d.seq == seq) {
            diff.loading = false;
            diff.error.clone_from(&result.error);
            diff.diff = Some(result);
            diff.wrapped.clear();
            diff.scroll = 0;
            self.diff_scroll = 0;
        }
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
        self.picker = self.diff.take().and_then(|d| d.history.map(|h| h.picker));
        self.diff_sel = None;
        self.diff_lines.clear();
        self.diff_view = None;
        self.pane_drag = None;
        self.mode = if self.picker.is_some() {
            Mode::Picker
        } else {
            Mode::List
        };
        self.scroll_drag = None;
        self.backdrop = None;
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
            KeyCode::Char('y') => self.dispatch_diff_button("copy"),
            KeyCode::Char('f') => self.dispatch_diff_button("full"),
            KeyCode::Char('[') => self.dispatch_diff_button("prev_change"),
            KeyCode::Char(']') => self.dispatch_diff_button("next_change"),
            _ if self.in_history_diff() => {}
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
            "full" => {
                let Some(d) = self.diff.as_mut().filter(|d| !d.files.is_empty()) else {
                    return;
                };
                let change = d
                    .changes
                    .partition_point(|&row| row <= d.scroll + 2)
                    .saturating_sub(1);
                d.full = !d.full;
                self.load_selected_diff();
                if let Some(d) = self.diff.as_mut() {
                    d.focus_change = Some(change);
                }
            }
            "prev_change" | "next_change" => {
                let Some(d) = self.diff.as_mut().filter(|d| !d.changes.is_empty()) else {
                    return;
                };
                let target = |row: usize| row.saturating_sub(2).min(d.max_scroll);
                let row = if key == "next_change" {
                    d.changes
                        .iter()
                        .find(|&&r| target(r) > d.scroll)
                        .unwrap_or(&d.changes[0])
                } else {
                    d.changes
                        .iter()
                        .rev()
                        .find(|&&r| target(r) < d.scroll)
                        .unwrap_or(d.changes.last().unwrap())
                };
                d.scroll = target(*row);
                self.diff_scroll = d.scroll;
            }
            "copy" => {
                if let Some(h) = self.diff.as_ref().and_then(|d| d.history.as_ref()) {
                    let hash = h.picker.items[h.picker.selected].value.clone();
                    self.copy_with_toast(&hash, "提交哈希");
                }
            }
            "back" => self.close_diff(),
            "prev" => self.diff_move_file(-1),
            "next" => self.diff_move_file(1),
            "pgup" => self.diff_scroll_by(-((self.diff_view_h as isize * 85) / 100).max(1)),
            "pgdn" => self.diff_scroll_by(((self.diff_view_h as isize * 85) / 100).max(1)),
            "top" => self.diff_scroll_by(-(self.diff_max_scroll as isize)),
            "bottom" => self.diff_scroll_by(self.diff_max_scroll as isize),
            "all" if !self.in_history_diff() => self.toggle_diff_all_checks(),
            "commit" if !self.in_history_diff() => self.open_commit_modal_diff(),
            "more" => self.open_overflow_popup(),
            _ => {}
        }
    }

    pub(super) fn toggle_diff_file_check(&mut self, idx: usize) {
        if self.in_history_diff() {
            return;
        }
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
