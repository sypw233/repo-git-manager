use super::*;

impl App {
    pub(super) fn open_repo_context(&mut self, row_idx: usize, x: u16, y: u16) {
        let Some(ListRow::Repo { index, .. }) = self.rows.get(row_idx) else {
            return;
        };
        let repo = &self.store.repos[*index];
        let targets =
            if self.store.selection.len() > 1 && self.store.selection.contains(&repo.abs_path) {
                self.store
                    .repos
                    .iter()
                    .filter(|r| self.store.selection.contains(&r.abs_path))
                    .cloned()
                    .collect::<Vec<_>>()
            } else {
                vec![repo.clone()]
            };
        self.ensure_remotes_for(&targets);
        let summary = if targets.len() > 1 {
            format!("已勾选 {} 个仓库", targets.len())
        } else {
            format!("目标：{}", targets[0].path)
        };
        let entries = self.build_repo_context_entries(&targets);
        let ctx = ContextTarget::Repo { targets, summary };
        self.open_context_menu(ctx, entries, "仓库操作", x, y);
    }

    pub(super) fn open_dir_context(&mut self, row_idx: usize, x: u16, y: u16) {
        let Some(ListRow::Dir {
            dir, repos, dirty, ..
        }) = self.rows.get(row_idx).cloned()
        else {
            return;
        };
        let repos: Vec<_> = repos.iter().map(|&i| self.store.repos[i].clone()).collect();
        self.ensure_remotes_for(&repos);
        let summary = format!("目录 {}（{} 个仓库，{} 个有改动）", dir, repos.len(), dirty);
        let entries = self.build_dir_context_entries(&dir, &repos);
        let ctx = ContextTarget::Dir {
            dir,
            repos,
            summary,
        };
        self.open_context_menu(ctx, entries, "目录操作", x, y);
    }

    pub(super) fn open_file_context(
        &mut self,
        repo: RepoInfo,
        file: ChangedFile,
        from_diff: bool,
        x: u16,
        y: u16,
    ) {
        let display_path = if repo.path == "." {
            file.path.clone()
        } else {
            format!("{}/{}", repo.path, file.path)
        };
        let ctx = ContextTarget::File {
            repo_abs: repo.abs_path.clone(),
            repo: Box::new(repo),
            file: file.clone(),
            display_path,
            from_diff,
        };
        let mut entries = self.build_file_context_entries(&file);
        if from_diff && self.in_history_diff() {
            entries.retain(|e| !matches!(e.action, MenuAction::FileAction(_)));
        }
        self.open_context_menu(ctx, entries, "文件操作", x, y);
    }

    fn open_context_menu(
        &mut self,
        ctx: ContextTarget,
        entries: Vec<MenuEntry>,
        title: &str,
        x: u16,
        y: u16,
    ) {
        let summary = ctx.summary();
        let selected = entries.iter().position(|e| e.is_selectable()).unwrap_or(0);
        self.menu = Some(MenuState {
            kind: MenuKind::Context,
            title: title.to_string(),
            summary,
            entries,
            selected,
            scroll: 0,
            x,
            y,
            box_rect: Rect::default(),
            visible_rows: 12,
            ctx: Some(ctx),
        });
        self.hover = None;
    }

    fn ensure_remotes_for(&mut self, targets: &[RepoInfo]) {
        let paths: Vec<_> = targets
            .iter()
            .filter(|repo| !repo.remote_loaded && self.pending_remote.insert(repo.abs_path.clone()))
            .map(|repo| repo.abs_path.clone())
            .collect();
        self.load_remotes(paths);
    }

    pub(super) fn load_remotes(&self, paths: Vec<String>) {
        if paths.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        let concurrency = self.concurrency;
        let seq = self.load_seq;
        std::thread::spawn(move || {
            let remotes = map_pool(&paths, concurrency, |path, _| {
                (path.clone(), load_remote_for(path))
            });
            let _ = tx.send(AppEvent::RemoteLoaded { seq, remotes });
        });
    }

    pub fn action_availability(action: ActionId, targets: &[&RepoInfo]) -> (bool, String, String) {
        let mut applicable = 0usize;
        let mut reasons: Vec<String> = Vec::new();
        for repo in targets {
            match unavailable_reason(action, repo) {
                None => applicable += 1,
                Some(r) => {
                    if !reasons.contains(&r) {
                        reasons.push(r);
                    }
                }
            }
        }
        if applicable == 0 {
            let reason = if reasons.len() == 1 {
                reasons[0].clone()
            } else if reasons.len() > 1 {
                let first: Vec<String> = reasons.iter().take(2).cloned().collect();
                format!("无适用仓库（{}）", first.join("/"))
            } else {
                "不可用".to_string()
            };
            return (false, reason, String::new());
        }
        let hint = if applicable < targets.len() {
            format!("{}/{}", applicable, targets.len())
        } else {
            String::new()
        };
        (true, String::new(), hint)
    }

    fn git_context_entries(&self, targets: &[RepoInfo]) -> Vec<MenuEntry> {
        let refs: Vec<_> = targets.iter().collect();
        let mut entries = Vec::new();
        let groups: [(&str, &[ActionId]); 3] = [
            (
                "同步",
                &[
                    ActionId::Fetch,
                    ActionId::Pull,
                    ActionId::Push,
                    ActionId::Status,
                    ActionId::Log,
                ],
            ),
            (
                "工作区",
                &[
                    ActionId::AddAll,
                    ActionId::UnstageAll,
                    ActionId::Commit,
                    ActionId::Stash,
                    ActionId::StashPop,
                    ActionId::Discard,
                    ActionId::Clean,
                ],
            ),
            (
                "分支与重置",
                &[ActionId::Checkout, ActionId::Branch, ActionId::ResetHard],
            ),
        ];
        for (group, ids) in groups {
            entries.push(MenuEntry::header(group));
            for id in ids {
                let Some(def) = find_action(*id) else {
                    continue;
                };
                let (enabled, reason, hint) = Self::action_availability(*id, &refs);
                let label = match id {
                    ActionId::Fetch => "获取 Fetch".to_string(),
                    ActionId::Pull => "拉取 Pull".to_string(),
                    ActionId::Push => "指定分支推送 Push…".to_string(),
                    ActionId::Status => "查看状态 Status".to_string(),
                    ActionId::Log => "提交历史 Log".to_string(),
                    ActionId::AddAll => "暂存全部 Add -A".to_string(),
                    ActionId::UnstageAll => "取消暂存 Unstage".to_string(),
                    ActionId::Commit if targets.len() == 1 => "按文件提交… Commit".to_string(),
                    ActionId::Commit => "批量提交全部改动…".to_string(),
                    ActionId::Stash => "贮藏 Stash push -u".to_string(),
                    ActionId::StashPop => "弹出贮藏 Stash pop".to_string(),
                    ActionId::Discard => "放弃未暂存改动…".to_string(),
                    ActionId::Clean => "清理未跟踪文件…".to_string(),
                    ActionId::Checkout => "切换分支…".to_string(),
                    ActionId::Branch => "新建并切换分支…".to_string(),
                    ActionId::ResetHard => "重置到指定提交…".to_string(),
                    _ => def.title.to_string(),
                };
                entries.push(MenuEntry::item(
                    &label,
                    if enabled { &hint } else { &reason },
                    MenuAction::ContextGit(*id),
                    enabled,
                    def.destructive,
                    false,
                ));
            }
        }
        entries
    }

    fn build_repo_context_entries(&self, targets: &[RepoInfo]) -> Vec<MenuEntry> {
        let mut entries = Vec::new();
        entries.push(MenuEntry::header("常用"));
        let any_changes = targets.iter().any(|r| !r.changes.is_empty());
        entries.push(MenuEntry::item(
            "查看 Diff",
            if any_changes { "" } else { "无改动" },
            MenuAction::ContextOpenDiff,
            any_changes,
            false,
            false,
        ));
        let refresh_label = if targets.len() > 1 {
            format!("刷新状态（{} 个仓库）", targets.len())
        } else {
            "刷新状态".to_string()
        };
        entries.push(MenuEntry::item(
            &refresh_label,
            "r",
            MenuAction::ContextRefresh,
            true,
            false,
            false,
        ));
        entries.push(MenuEntry::item(
            "复制相对路径",
            "",
            MenuAction::ContextCopyRel,
            true,
            false,
            false,
        ));
        entries.push(MenuEntry::item(
            "复制绝对路径",
            "",
            MenuAction::ContextCopyAbs,
            true,
            false,
            false,
        ));
        let remote_applicable = targets
            .iter()
            .filter(|r| !r.remote_loaded || crate::actions::has_remote(r))
            .count();
        let remote_hint = if remote_applicable == 0 {
            "无 remote".to_string()
        } else if remote_applicable < targets.len() {
            format!("{}/{}", remote_applicable, targets.len())
        } else {
            String::new()
        };
        entries.push(MenuEntry::item(
            "复制远端地址",
            &remote_hint,
            MenuAction::ContextCopyRemote,
            remote_applicable > 0,
            false,
            false,
        ));
        entries.extend(self.git_context_entries(targets));
        entries
    }

    fn build_dir_context_entries(&self, dir: &str, repos: &[RepoInfo]) -> Vec<MenuEntry> {
        let mut entries = Vec::new();
        entries.push(MenuEntry::header("目录操作"));
        let collapsed = self.store.is_collapsed(dir);
        let filter_active = self.store.filter_active();
        entries.push(MenuEntry::item(
            if collapsed {
                "展开此目录"
            } else {
                "折叠此目录"
            },
            if filter_active {
                "筛选期间目录自动展开"
            } else {
                ""
            },
            MenuAction::DirToggleCollapse(dir.to_string()),
            !filter_active,
            false,
            false,
        ));
        entries.push(MenuEntry::item(
            "仅看此目录",
            "",
            MenuAction::DirOnly(dir.to_string()),
            true,
            false,
            false,
        ));
        let all_selected = !repos.is_empty()
            && repos
                .iter()
                .all(|r| self.store.selection.contains(&r.abs_path));
        entries.push(MenuEntry::item(
            if all_selected {
                "取消选择此目录"
            } else {
                "全选此目录下仓库"
            },
            if repos.is_empty() {
                "目录下没有仓库"
            } else {
                ""
            },
            MenuAction::DirSelect,
            !repos.is_empty(),
            false,
            false,
        ));
        entries.push(MenuEntry::item(
            "刷新此目录内的目标仓库",
            "r",
            MenuAction::ContextRefresh,
            !repos.is_empty(),
            false,
            false,
        ));
        entries.push(MenuEntry::item(
            "复制目录路径",
            "",
            MenuAction::DirCopy {
                dir: dir.to_string(),
                abs: false,
            },
            true,
            false,
            false,
        ));
        entries.push(MenuEntry::item(
            "复制绝对路径",
            "",
            MenuAction::DirCopy {
                dir: dir.to_string(),
                abs: true,
            },
            true,
            false,
            false,
        ));
        entries.extend(self.git_context_entries(repos));
        entries
    }

    fn build_file_context_entries(&self, file: &ChangedFile) -> Vec<MenuEntry> {
        let untracked = file.xy == "??";
        let staged = file
            .xy
            .chars()
            .next()
            .map(|c| c != '.' && c != '?')
            .unwrap_or(false);
        let unstaged = file
            .xy
            .chars()
            .nth(1)
            .map(|c| c != '.' && c != '?')
            .unwrap_or(false);
        let mut entries = Vec::new();
        entries.push(MenuEntry::header("文件操作"));
        entries.push(MenuEntry::item(
            "查看 Diff",
            "",
            MenuAction::FileOpenDiff,
            true,
            false,
            false,
        ));
        entries.push(MenuEntry::item(
            "暂存此文件",
            if untracked || unstaged {
                ""
            } else {
                "已全部暂存"
            },
            MenuAction::FileAction(ActionId::StageFile),
            untracked || unstaged,
            false,
            false,
        ));
        entries.push(MenuEntry::item(
            "取消暂存此文件",
            if untracked {
                "未跟踪文件"
            } else if !staged {
                "无暂存改动"
            } else {
                ""
            },
            MenuAction::FileAction(ActionId::UnstageFile),
            !untracked && staged,
            false,
            false,
        ));
        if untracked {
            entries.push(MenuEntry::item(
                "删除未跟踪文件…",
                "",
                MenuAction::FileAction(ActionId::CleanFile),
                true,
                true,
                false,
            ));
        } else {
            entries.push(MenuEntry::item(
                "放弃此文件改动…",
                if unstaged { "" } else { "无未暂存改动" },
                MenuAction::FileAction(ActionId::DiscardFile),
                unstaged,
                true,
                false,
            ));
        }
        entries.push(MenuEntry::item(
            "复制相对路径",
            "",
            MenuAction::FileCopy { abs: false },
            true,
            false,
            false,
        ));
        entries.push(MenuEntry::item(
            "复制绝对路径",
            "",
            MenuAction::FileCopy { abs: true },
            true,
            false,
            false,
        ));
        entries
    }

    pub(super) fn refresh_context_menu_entries(&mut self, remotes: &HashMap<String, String>) {
        let Some(ctx) = self.menu.as_mut().and_then(|m| m.ctx.as_mut()) else {
            return;
        };
        // 远端信息异步返回时保留打开菜单那一刻的过滤范围和顺序。
        let targets = match ctx {
            ContextTarget::Repo { targets, .. } | ContextTarget::Dir { repos: targets, .. } => {
                targets
            }
            ContextTarget::File { .. } => return,
        };
        let mut changed = false;
        for repo in targets {
            if let Some(remote) = remotes.get(&repo.abs_path) {
                repo.remote.clone_from(remote);
                repo.remote_loaded = true;
                changed = true;
            }
        }
        if !changed {
            return;
        }
        let entries = match self.menu.as_ref().and_then(|m| m.ctx.as_ref()) {
            Some(ContextTarget::Repo { targets, .. }) => self.build_repo_context_entries(targets),
            Some(ContextTarget::Dir { dir, repos, .. }) => {
                self.build_dir_context_entries(dir, repos)
            }
            _ => return,
        };
        if let Some(menu) = self.menu.as_mut() {
            let prev_selected = menu.selected;
            menu.entries = entries;
            let still_ok = menu
                .entries
                .get(prev_selected)
                .map(|e| e.is_selectable())
                .unwrap_or(false);
            if !still_ok {
                menu.selected = menu
                    .entries
                    .iter()
                    .position(|e| e.is_selectable())
                    .unwrap_or(0);
            }
        }
    }
}
