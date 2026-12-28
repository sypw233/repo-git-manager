use std::collections::{HashMap, HashSet};

use crate::discover::DiscoverOptions;
use crate::git::read_repo_status;
use crate::types::{ListRow, RepoInfo, SortField, SortState};

#[derive(Debug, Clone, Copy, Default)]
pub struct StoreStats {
    pub total: usize,
    pub dirty: usize,
    pub selected: usize,
    pub shown: usize,
}

fn compare_repos(a: &RepoInfo, b: &RepoInfo, field: SortField, desc: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let dir = if desc { Ordering::Greater } else { Ordering::Less };
    let cmp_dir = |c: std::cmp::Ordering| -> std::cmp::Ordering {
        if c == Ordering::Equal {
            Ordering::Equal
        } else if desc {
            c.reverse()
        } else {
            c
        }
    };
    let _ = dir;
    match field {
        SortField::Path => a.path.cmp(&b.path),
        SortField::Status => {
            let da = a.is_dirty_or_error() as i32;
            let db = b.is_dirty_or_error() as i32;
            if da != db {
                return cmp_dir(da.cmp(&db));
            }
            let ca = a.change_total() as i64;
            let cb = b.change_total() as i64;
            if ca != cb {
                return cmp_dir(ca.cmp(&cb));
            }
            a.path.cmp(&b.path)
        }
        SortField::Changes => {
            let ca = a.change_total() as i64;
            let cb = b.change_total() as i64;
            if ca != cb {
                return cmp_dir(ca.cmp(&cb));
            }
            a.path.cmp(&b.path)
        }
        SortField::Behind => {
            if a.behind != b.behind {
                return cmp_dir(a.behind.cmp(&b.behind));
            }
            if a.ahead != b.ahead {
                return cmp_dir(a.ahead.cmp(&b.ahead));
            }
            a.path.cmp(&b.path)
        }
        SortField::Ahead => {
            if a.ahead != b.ahead {
                return cmp_dir(a.ahead.cmp(&b.ahead));
            }
            if a.behind != b.behind {
                return cmp_dir(a.behind.cmp(&b.behind));
            }
            a.path.cmp(&b.path)
        }
        SortField::Recent => {
            if a.last_commit_ts != b.last_commit_ts {
                return cmp_dir(a.last_commit_ts.cmp(&b.last_commit_ts));
            }
            a.path.cmp(&b.path)
        }
    }
}

fn dir_metric(field: SortField, repos: &[RepoInfo]) -> i64 {
    match field {
        SortField::Status => repos.iter().filter(|r| r.is_dirty_or_error()).count() as i64,
        SortField::Changes => repos.iter().map(|r| r.change_total() as i64).sum(),
        SortField::Behind => repos.iter().map(|r| r.behind as i64).max().unwrap_or(0),
        SortField::Ahead => repos.iter().map(|r| r.ahead as i64).max().unwrap_or(0),
        SortField::Recent => repos.iter().map(|r| r.last_commit_ts).max().unwrap_or(0),
        SortField::Path => 0,
    }
}

fn collect_dir_paths(repos: &[RepoInfo]) -> HashSet<String> {
    let mut dirs = HashSet::new();
    for repo in repos {
        let parts: Vec<&str> = repo.path.split('/').collect();
        for i in 1..parts.len() {
            dirs.insert(parts[..i].join("/"));
        }
    }
    dirs
}

pub struct RepoStore {
    pub root: String,
    pub opts: DiscoverOptions,
    pub repos: Vec<RepoInfo>,
    pub filter: String,
    pub dir_scope: Option<String>,
    pub selection: HashSet<String>,
    pub sort: SortState,
    pub dirty_only: bool,
    collapsed: HashSet<String>,
    pub pending_remote: HashSet<String>,
}

impl RepoStore {
    pub fn new(root: String, opts: DiscoverOptions) -> Self {
        RepoStore {
            root,
            opts,
            repos: Vec::new(),
            filter: String::new(),
            dir_scope: None,
            selection: HashSet::new(),
            sort: SortState {
                field: SortField::Path,
                desc: false,
            },
            dirty_only: false,
            collapsed: HashSet::new(),
            pending_remote: HashSet::new(),
        }
    }

    pub fn set_repos(&mut self, repos: Vec<RepoInfo>) {
        self.repos = repos;
        let existing: HashSet<String> = self.repos.iter().map(|r| r.abs_path.clone()).collect();
        self.selection.retain(|k| existing.contains(k));
        let valid_dirs = collect_dir_paths(&self.repos);
        self.collapsed.retain(|d| valid_dirs.contains(d));
    }

    pub fn refresh_targets(&mut self, abs_paths: &[String]) -> usize {
        let root = self.root.clone();
        let mut count = 0;
        for repo in self.repos.iter_mut() {
            if abs_paths.iter().any(|p| p == &repo.abs_path) {
                let fresh = read_repo_status(&root, &repo.abs_path);
                let remote = repo.remote.clone();
                let remote_loaded = repo.remote_loaded;
                *repo = fresh;
                repo.remote = remote;
                repo.remote_loaded = remote_loaded;
                count += 1;
            }
        }
        count
    }

    pub fn set_filter(&mut self, query: &str) {
        self.filter = query.trim().to_lowercase();
    }

    pub fn has_filter(&self) -> bool {
        !self.filter.is_empty()
    }

    pub fn filter_active(&self) -> bool {
        self.has_filter() || self.dirty_only || self.dir_scope.is_some()
    }

    pub fn cycle_sort(&mut self) -> SortState {
        let idx = SortField::ALL
            .iter()
            .position(|f| *f == self.sort.field)
            .unwrap_or(0);
        let next = SortField::ALL[(idx + 1) % SortField::ALL.len()];
        self.sort = SortState {
            field: next,
            desc: next.default_desc(),
        };
        self.sort
    }

    pub fn set_sort(&mut self, field: SortField, desc: Option<bool>) {
        if let Some(d) = desc {
            self.sort = SortState { field, desc: d };
            return;
        }
        if field == self.sort.field {
            return;
        }
        self.sort = SortState {
            field,
            desc: field.default_desc(),
        };
    }

    pub fn toggle_sort_dir(&mut self) -> SortState {
        self.sort.desc = !self.sort.desc;
        self.sort
    }

    pub fn toggle_dirty_only(&mut self) -> bool {
        self.dirty_only = !self.dirty_only;
        self.dirty_only
    }

    pub fn is_collapsed(&self, dir: &str) -> bool {
        if self.filter_active() {
            return false;
        }
        self.collapsed.contains(dir)
    }

    pub fn toggle_collapse(&mut self, dir: &str) -> bool {
        if self.filter_active() {
            return false;
        }
        if self.collapsed.contains(dir) {
            self.collapsed.remove(dir);
            false
        } else {
            self.collapsed.insert(dir.to_string());
            true
        }
    }

    pub fn collapse_all(&mut self) {
        if self.filter_active() {
            return;
        }
        self.collapsed = collect_dir_paths(&self.repos);
    }

    pub fn expand_all(&mut self) {
        self.collapsed.clear();
    }

    pub fn collapsed_count(&self) -> usize {
        if self.filter_active() {
            0
        } else {
            self.collapsed.len()
        }
    }

    pub fn visible_repos(&self) -> Vec<RepoInfo> {
        let tokens: Vec<&str> = self.filter.split_whitespace().collect();
        let mut base: Vec<RepoInfo> = self
            .repos
            .iter()
            .filter(|repo| {
                if self.dirty_only && !repo.is_dirty_or_error() {
                    return false;
                }
                if let Some(scope) = &self.dir_scope {
                    if !(repo.path == *scope || repo.path.starts_with(&format!("{}/", scope))) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();
        if tokens.is_empty() {
            return base;
        }
        base.retain(|repo| {
            let haystack = format!(
                "{} {} {} {} {} {}",
                repo.path, repo.name, repo.branch, repo.group, repo.upstream, repo.last_commit
            )
            .to_lowercase();
            for token in &tokens {
                if token.len() > 1 && token.starts_with('-') {
                    if haystack.contains(&token[1..]) {
                        return false;
                    }
                    continue;
                }
                if token.starts_with('@') {
                    let special = match *token {
                        "@dirty" => Some(repo.is_dirty_or_error()),
                        "@clean" => Some(!repo.is_dirty_or_error()),
                        "@ahead" => Some(repo.ahead > 0),
                        "@behind" => Some(repo.behind > 0),
                        "@error" => Some(repo.error.is_some()),
                        "@staged" => Some(repo.staged > 0),
                        "@unstaged" => Some(repo.unstaged > 0),
                        "@untracked" => Some(repo.untracked > 0),
                        "@selected" => Some(self.selection.contains(&repo.abs_path)),
                        _ => None,
                    };
                    if let Some(ok) = special {
                        if !ok {
                            return false;
                        }
                        continue;
                    }
                }
                if !haystack.contains(*token) {
                    return false;
                }
            }
            true
        });
        base
    }

    pub fn build_rows(&self) -> Vec<ListRow> {
        #[derive(Default)]
        struct DirNode {
            dirs: Vec<(String, DirNode)>,
            repos: Vec<RepoInfo>,
        }
        fn find_or_insert<'a>(node: &'a mut DirNode, name: &str) -> &'a mut DirNode {
            if let Some(pos) = node.dirs.iter().position(|(n, _)| n == name) {
                return &mut node.dirs[pos].1;
            }
            node.dirs.push((name.to_string(), DirNode::default()));
            let last = node.dirs.len() - 1;
            &mut node.dirs[last].1
        }
        let visible = self.visible_repos();
        let filter_active = self.filter_active();
        let mut root = DirNode::default();
        for repo in visible {
            let parts: Vec<&str> = repo.path.split('/').collect();
            let mut node = &mut root;
            for part in parts.iter().take(parts.len().saturating_sub(1)) {
                node = find_or_insert(node, part);
            }
            node.repos.push(repo);
        }
        let field = self.sort.field;
        let desc = self.sort.desc;
        let mut rows: Vec<ListRow> = Vec::new();
        fn gather(node: &DirNode, out: &mut Vec<RepoInfo>) {
            for repo in &node.repos {
                out.push(repo.clone());
            }
            for (_, sub) in &node.dirs {
                gather(sub, out);
            }
        }
        fn emit(
            node: &DirNode,
            parent: &str,
            depth: usize,
            rows: &mut Vec<ListRow>,
            collapsed: &HashSet<String>,
            filter_active: bool,
            field: SortField,
            desc: bool,
        ) {
            let mut children: Vec<(String, Vec<RepoInfo>, &DirNode)> = node
                .dirs
                .iter()
                .map(|(name, child)| {
                    let mut repos = Vec::new();
                    gather(child, &mut repos);
                    (name.clone(), repos, child)
                })
                .collect();
            children.sort_by(|a, b| {
                if field != SortField::Path {
                    let diff = dir_metric(field, &b.1) - dir_metric(field, &a.1);
                    if diff != 0 {
                        return if desc {
                            diff.cmp(&0)
                        } else {
                            (0 - diff).cmp(&0)
                        };
                    }
                }
                a.0.cmp(&b.0)
            });
            for (name, repos, child) in children {
                let dir = if parent.is_empty() {
                    name.clone()
                } else {
                    format!("{}/{}", parent, name)
                };
                let is_collapsed = !filter_active && collapsed.contains(&dir);
                rows.push(ListRow::Dir {
                    key: format!("dir:{}", dir),
                    dir: dir.clone(),
                    label: name,
                    depth,
                    collapsed: is_collapsed,
                    repos,
                });
                if !is_collapsed {
                    emit(
                        child,
                        &dir,
                        depth + 1,
                        rows,
                        collapsed,
                        filter_active,
                        field,
                        desc,
                    );
                }
            }
            let mut repos = node.repos.clone();
            repos.sort_by(|a, b| compare_repos(a, b, field, desc));
            for repo in repos {
                rows.push(ListRow::Repo {
                    key: format!("repo:{}", repo.abs_path),
                    repo,
                    depth,
                });
            }
        }
        emit(
            &root,
            "",
            0,
            &mut rows,
            &self.collapsed,
            filter_active,
            field,
            desc,
        );
        rows
    }

    pub fn fallback_key(&self, row: &ListRow, rows: &[ListRow]) -> Option<String> {
        let keys: HashSet<&str> = rows.iter().map(|r| r.key()).collect();
        let path = match row {
            ListRow::Dir { dir, .. } => dir.clone(),
            ListRow::Repo { repo, .. } => repo.path.clone(),
        };
        let parts: Vec<&str> = path.split('/').collect();
        let mut candidates: Vec<String> = Vec::new();
        if matches!(row, ListRow::Dir { .. }) {
            candidates.push(format!("dir:{}", path));
        }
        for i in (1..=parts.len()).rev() {
            let prefix = parts[..i].join("/");
            let key = format!("dir:{}", prefix);
            if !candidates.contains(&key) {
                candidates.push(key);
            }
        }
        candidates.into_iter().find(|k| keys.contains(k.as_str()))
    }

    pub fn toggle_select(&mut self, abs_path: &str) {
        if self.selection.contains(abs_path) {
            self.selection.remove(abs_path);
        } else {
            self.selection.insert(abs_path.to_string());
        }
    }

    pub fn toggle_group(&mut self, repos: &[RepoInfo]) {
        let all = !repos.is_empty()
            && repos
                .iter()
                .all(|r| self.selection.contains(&r.abs_path));
        for repo in repos {
            if all {
                self.selection.remove(&repo.abs_path);
            } else {
                self.selection.insert(repo.abs_path.clone());
            }
        }
    }

    pub fn select_all(&mut self) {
        for repo in self.visible_repos() {
            self.selection.insert(repo.abs_path);
        }
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    pub fn targets_for(&self, row: Option<&ListRow>) -> Vec<RepoInfo> {
        if !self.selection.is_empty() {
            return self
                .repos
                .iter()
                .filter(|r| self.selection.contains(&r.abs_path))
                .cloned()
                .collect();
        }
        match row {
            None => Vec::new(),
            Some(ListRow::Repo { repo, .. }) => vec![repo.clone()],
            Some(ListRow::Dir { repos, .. }) => repos.clone(),
        }
    }

    pub fn stats(&self, shown: usize) -> StoreStats {
        let dirty = self
            .repos
            .iter()
            .filter(|r| r.is_dirty_or_error())
            .count();
        StoreStats {
            total: self.repos.len(),
            dirty,
            selected: self.selection.len(),
            shown,
        }
    }

    pub fn total_dirs(&self) -> usize {
        collect_dir_paths(&self.repos).len()
    }

    pub fn parent_dir_of_path(rel_path: &str) -> Option<String> {
        let idx = rel_path.rfind('/')?;
        if idx == 0 {
            None
        } else {
            Some(rel_path[..idx].to_string())
        }
    }
}

/// 按仓库路径查找可变的 RepoInfo 引用（用于惰性加载 remote 等）
pub fn find_repo_mut<'a>(repos: &'a mut [RepoInfo], abs_path: &str) -> Option<&'a mut RepoInfo> {
    repos.iter_mut().find(|r| r.abs_path == abs_path)
}

/// 统计每个目录下的仓库数（用于详情）
pub fn dir_repo_map(repos: &[RepoInfo]) -> HashMap<String, Vec<RepoInfo>> {
    let mut map: HashMap<String, Vec<RepoInfo>> = HashMap::new();
    for repo in repos {
        let parts: Vec<&str> = repo.path.split('/').collect();
        for i in 1..parts.len() {
            let dir = parts[..i].join("/");
            map.entry(dir).or_default().push(repo.clone());
        }
    }
    map
}
