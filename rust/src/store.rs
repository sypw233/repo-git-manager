use std::collections::{HashMap, HashSet};

use crate::discover::DiscoverOptions;
use crate::types::{ListRow, RepoInfo, SortField, SortState, SyncState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncFilter {
    All,
    Different,
    Ahead,
    Behind,
    Diverged,
    Synced,
    NoUpstream,
    Unknown,
}

impl SyncFilter {
    pub const OPTIONS: [(Self, &'static str, &'static str); 8] = [
        (Self::All, "全部", ""),
        (Self::Different, "有差距", "@diff"),
        (Self::Ahead, "领先 ↑", "@ahead"),
        (Self::Behind, "落后 ↓", "@behind"),
        (Self::Diverged, "分叉 ↑↓", "@diverged"),
        (Self::Synced, "已同步", "@synced"),
        (Self::NoUpstream, "无上游", "@noupstream"),
        (Self::Unknown, "无法比较", "@unknown"),
    ];

    pub fn label(self) -> &'static str {
        Self::OPTIONS.iter().find(|o| o.0 == self).unwrap().1
    }

    fn matches(self, state: SyncState) -> bool {
        use SyncState::*;
        match self {
            Self::All => true,
            Self::Different => matches!(state, Ahead | Behind | Diverged),
            Self::Ahead => matches!(state, Ahead | Diverged),
            Self::Behind => matches!(state, Behind | Diverged),
            Self::Diverged => state == Diverged,
            Self::Synced => state == Synced,
            Self::NoUpstream => state == NoUpstream,
            Self::Unknown => state == Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct StoreStats {
    pub total: usize,
    pub dirty: usize,
    pub selected: usize,
    pub shown: usize,
}

fn compare_repos(a: &RepoInfo, b: &RepoInfo, field: SortField, desc: bool) -> std::cmp::Ordering {
    let order = match field {
        SortField::Path => a.path.cmp(&b.path),
        SortField::Status => a.is_dirty_or_error().cmp(&b.is_dirty_or_error())
            .then_with(|| a.change_total().cmp(&b.change_total())),
        SortField::Changes => a.change_total().cmp(&b.change_total()),
        SortField::Behind => (a.behind, a.ahead).cmp(&(b.behind, b.ahead)),
        SortField::Ahead => (a.ahead, a.behind).cmp(&(b.ahead, b.behind)),
        SortField::Recent => a.last_commit_ts.cmp(&b.last_commit_ts),
    };
    (if desc { order.reverse() } else { order }).then_with(|| a.path.cmp(&b.path))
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
    pub sync_filter: SyncFilter,
    previous_sync_filter: SyncFilter,
    collapsed: HashSet<String>,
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
            sync_filter: SyncFilter::All,
            previous_sync_filter: SyncFilter::All,
            collapsed: HashSet::new(),
        }
    }

    pub fn set_repos(&mut self, repos: Vec<RepoInfo>) {
        self.repos = repos;
        let existing: HashSet<String> = self.repos.iter().map(|r| r.abs_path.clone()).collect();
        self.selection.retain(|k| existing.contains(k));
        let valid_dirs = collect_dir_paths(&self.repos);
        self.collapsed.retain(|d| valid_dirs.contains(d));
    }

    pub fn set_filter(&mut self, query: &str) {
        self.filter = query.trim().to_lowercase();
    }

    pub fn has_filter(&self) -> bool {
        !self.filter.is_empty()
    }

    pub fn filter_active(&self) -> bool {
        self.has_filter() || self.dirty_only || self.dir_scope.is_some() || self.sync_filter != SyncFilter::All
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

    pub fn set_sync_filter(&mut self, filter: SyncFilter) {
        if filter == SyncFilter::Different && self.sync_filter != filter {
            self.previous_sync_filter = self.sync_filter;
        }
        self.sync_filter = filter;
    }

    pub fn toggle_different(&mut self) {
        self.set_sync_filter(if self.sync_filter == SyncFilter::Different {
            self.previous_sync_filter
        } else {
            SyncFilter::Different
        });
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

    fn visible_repos(&self) -> impl Iterator<Item = (usize, &RepoInfo)> {
        self.base_matches().filter(|(_, repo)| self.sync_filter.matches(repo.sync_state()))
    }

    pub fn sync_counts(&self) -> [usize; SyncFilter::OPTIONS.len()] {
        let mut counts = [0; SyncFilter::OPTIONS.len()];
        for (_, repo) in self.base_matches() {
            let state = repo.sync_state();
            for (count, (filter, _, _)) in counts.iter_mut().zip(SyncFilter::OPTIONS) {
                *count += usize::from(filter.matches(state));
            }
        }
        counts
    }

    fn base_matches(&self) -> impl Iterator<Item = (usize, &RepoInfo)> {
        let tokens: Vec<&str> = self.filter.split_whitespace().collect();
        self.repos.iter().enumerate().filter(move |(_, repo)| {
            if self.dirty_only && !repo.is_dirty_or_error() {
                return false;
            }
            if let Some(scope) = &self.dir_scope {
                if !repo.path.strip_prefix(scope).is_some_and(|tail| tail.is_empty() || tail.starts_with('/')) {
                    return false;
                }
            }
            let search = std::cell::LazyCell::new(|| format!(
                "{} {} {} {} {} {}",
                repo.path, repo.name, repo.branch, repo.group, repo.upstream, repo.last_commit
            ).to_lowercase());
            for token in &tokens {
                if token.len() > 1 && token.starts_with('-') {
                    if search.contains(&token[1..]) {
                        return false;
                    }
                    continue;
                }
                if token.starts_with('@') {
                    let special = match *token {
                        "@dirty" => Some(repo.is_dirty_or_error()),
                        "@clean" => Some(!repo.is_dirty_or_error()),
                        "@error" => Some(repo.error.is_some()),
                        "@staged" => Some(repo.staged > 0),
                        "@unstaged" => Some(repo.unstaged > 0),
                        "@untracked" => Some(repo.untracked > 0),
                        "@selected" => Some(self.selection.contains(&repo.abs_path)),
                        _ => SyncFilter::OPTIONS.iter().find(|o| o.2 == *token)
                            .map(|o| o.0.matches(repo.sync_state())),
                    };
                    if let Some(ok) = special {
                        if !ok {
                            return false;
                        }
                        continue;
                    }
                }
                if !search.contains(*token) {
                    return false;
                }
            }
            true
        })
    }

    pub fn build_rows(&self) -> Vec<ListRow> {
        #[derive(Default)]
        struct DirNode<'a> {
            dirs: HashMap<&'a str, DirNode<'a>>,
            direct: Vec<usize>,
            members: Vec<usize>,
            dirty: usize,
            metric: i64,
        }
        let mut root = DirNode::default();
        for (idx, repo) in self.visible_repos() {
            let mut node = &mut root;
            if let Some((parent, _)) = repo.path.rsplit_once('/') {
                for part in parent.split('/') {
                    node = node.dirs.entry(part).or_default();
                    node.members.push(idx);
                    node.dirty += usize::from(repo.is_dirty_or_error());
                    node.metric = match self.sort.field {
                        SortField::Path => 0,
                        SortField::Status => node.dirty as i64,
                        SortField::Changes => node.metric + repo.change_total() as i64,
                        SortField::Behind => node.metric.max(repo.behind as i64),
                        SortField::Ahead => node.metric.max(repo.ahead as i64),
                        SortField::Recent => node.metric.max(repo.last_commit_ts),
                    };
                }
            }
            node.direct.push(idx);
        }
        fn emit(
            store: &RepoStore,
            node: DirNode,
            parent: &str,
            depth: usize,
            rows: &mut Vec<ListRow>,
        ) {
            let SortState { field, desc } = store.sort;
            let mut children: Vec<_> = node.dirs.into_iter().collect();
            children.sort_by(|a, b| {
                let order = if field == SortField::Path { a.0.cmp(b.0) } else { a.1.metric.cmp(&b.1.metric) };
                (if desc { order.reverse() } else { order }).then_with(|| a.0.cmp(b.0))
            });
            for (name, mut child) in children {
                let dir = if parent.is_empty() {
                    name.to_owned()
                } else {
                    format!("{}/{}", parent, name)
                };
                let is_collapsed = !store.filter_active() && store.collapsed.contains(&dir);
                rows.push(ListRow::Dir {
                    key: format!("dir:{}", dir),
                    dir: dir.clone(),
                    label: name.to_owned(),
                    depth,
                    collapsed: is_collapsed,
                    repos: std::mem::take(&mut child.members).into(),
                    dirty: child.dirty,
                });
                if !is_collapsed {
                    emit(store, child, &dir, depth + 1, rows);
                }
            }
            let mut repos = node.direct;
            repos.sort_by(|&a, &b| compare_repos(&store.repos[a], &store.repos[b], field, desc));
            for index in repos {
                let repo = &store.repos[index];
                rows.push(ListRow::Repo {
                    key: format!("repo:{}", repo.abs_path),
                    index,
                    path: repo.path.clone(),
                    depth,
                });
            }
        }
        let mut rows = Vec::new();
        emit(self, root, "", 0, &mut rows);
        rows
    }

    pub fn fallback_key(&self, row: &ListRow, rows: &[ListRow]) -> Option<String> {
        let keys: HashSet<&str> = rows.iter().map(|r| r.key()).collect();
        let path = match row {
            ListRow::Dir { dir, .. } => dir.clone(),
            ListRow::Repo { path, .. } => path.clone(),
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

    pub fn toggle_select(&mut self, index: usize) {
        self.toggle_indices(&[index]);
    }

    pub fn toggle_indices(&mut self, indices: &[usize]) {
        Self::toggle_members(&mut self.selection, indices.iter().map(|&i| &self.repos[i]));
    }

    pub fn toggle_group(&mut self, repos: &[RepoInfo]) {
        Self::toggle_members(&mut self.selection, repos.iter());
    }

    fn toggle_members<'a>(selection: &mut HashSet<String>, repos: impl Iterator<Item = &'a RepoInfo> + Clone) {
        let all = repos.clone().all(|r| selection.contains(&r.abs_path));
        for repo in repos {
            if all {
                selection.remove(&repo.abs_path);
            } else {
                selection.insert(repo.abs_path.clone());
            }
        }
    }

    pub fn select_all(&mut self) {
        let paths: Vec<_> = self.visible_repos().map(|(_, repo)| repo.abs_path.clone()).collect();
        self.selection.extend(paths);
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    pub fn target_refs<'a>(&'a self, row: Option<&'a ListRow>) -> Vec<&'a RepoInfo> {
        if !self.selection.is_empty() {
            return self.repos.iter().filter(|r| self.selection.contains(&r.abs_path)).collect();
        }
        match row {
            None => Vec::new(),
            Some(ListRow::Repo { index, .. }) => vec![&self.repos[*index]],
            Some(ListRow::Dir { repos, .. }) => repos.iter().map(|&i| &self.repos[i]).collect(),
        }
    }

    pub fn targets_for(&self, row: Option<&ListRow>) -> Vec<RepoInfo> {
        self.target_refs(row).into_iter().cloned().collect()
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

    pub fn parent_dir_of_path(rel_path: &str) -> Option<String> {
        let idx = rel_path.rfind('/')?;
        if idx == 0 {
            None
        } else {
            Some(rel_path[..idx].to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_all_respects_directory_boundary_and_combined_filters() {
        let mut store = RepoStore::new(String::new(), DiscoverOptions::default());
        for path in ["sdk/lib", "sdk/lib-old", "sdk/lib-clean", "sdk2/lib", "sdk/tool"] {
            store.repos.push(RepoInfo {
                abs_path: path.into(), path: path.into(), dirty: !path.ends_with("clean"),
                ..Default::default()
            });
        }
        store.dir_scope = Some("sdk".into());
        store.set_filter("@dirty LIB -old");
        store.select_all();
        assert_eq!(store.selection, HashSet::from(["sdk/lib".into()]));
        store.set_filter("@selected");
        assert_eq!(store.visible_repos().count(), 1);
    }

    #[test]
    fn collapsed_groups_count_each_descendant_once_and_use_visible_members() {
        let mut store = RepoStore::new(String::new(), DiscoverOptions::default());
        for (path, staged) in [("a/core", 5), ("b/sub/lib", 3), ("b/tool", 3), ("b/sub/clean", 0)] {
            store.repos.push(RepoInfo {
                path: path.into(), abs_path: path.into(), staged, dirty: staged > 0,
                ..Default::default()
            });
        }
        store.set_sort(SortField::Changes, Some(true));
        store.collapse_all();
        let rows = store.build_rows();
        assert_eq!(rows.len(), 2);
        let ListRow::Dir { dir, repos, dirty, .. } = &rows[0] else { panic!() };
        assert_eq!(dir, "b");
        assert_eq!(repos.as_ref(), &[1, 2, 3]);
        assert_eq!(*dirty, 2);
        store.set_filter("@dirty -tool");
        let filtered = store.build_rows();
        assert_eq!(filtered[0].key(), "dir:a");
        for key in ["dir:b", "dir:b/sub"] {
            let row = filtered.iter().find(|row| row.key() == key).unwrap();
            assert_eq!(store.targets_for(Some(row)).len(), 1);
            assert_eq!(store.target_refs(Some(row))[0].path, "b/sub/lib");
        }
    }

    #[test]
    fn path_direction_applies_to_directories_and_repos() {
        let mut store = RepoStore::new(String::new(), DiscoverOptions::default());
        for path in ["a/r", "z/a", "z/b", "alpha", "beta"] {
            store.repos.push(RepoInfo {
                abs_path: path.into(), path: path.into(), ..Default::default()
            });
        }
        let keys = |store: &RepoStore| store.build_rows().iter()
            .map(|row| row.key().to_owned()).collect::<Vec<_>>();
        assert_eq!(keys(&store), ["dir:a", "repo:a/r", "dir:z", "repo:z/a", "repo:z/b", "repo:alpha", "repo:beta"]);
        store.toggle_sort_dir();
        assert_eq!(keys(&store), ["dir:z", "repo:z/b", "repo:z/a", "dir:a", "repo:a/r", "repo:beta", "repo:alpha"]);
    }
}
