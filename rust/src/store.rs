use std::collections::{HashMap, HashSet};

use crate::discover::DiscoverOptions;
use crate::types::{ListRow, RepoInfo, SortField, SortState};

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
    let mut seen = HashSet::new();
    let mut dirs = HashSet::new();
    for repo in repos {
        for (end, _) in repo.path.match_indices('/') {
            let dir = &repo.path[..end];
            if !seen.insert(dir) {
                dirs.insert(dir);
            }
        }
    }
    dirs.into_iter().map(str::to_owned).collect()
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

    fn visible_repos(&self) -> impl Iterator<Item = (usize, &RepoInfo)> {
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
                if let [index] = child.members.as_slice() {
                    rows.push(store.repo_row(*index, depth));
                    continue;
                }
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
                rows.push(store.repo_row(index, depth));
            }
        }
        let mut rows = Vec::new();
        emit(self, root, "", 0, &mut rows);
        rows
    }

    fn repo_row(&self, index: usize, depth: usize) -> ListRow {
        let repo = &self.repos[index];
        ListRow::Repo {
            key: format!("repo:{}", repo.abs_path),
            index,
            path: repo.path.clone(),
            depth,
        }
    }

    pub fn fallback_key(&self, row: &ListRow, rows: &[ListRow]) -> Option<String> {
        if let ListRow::Dir { dir, .. } = row {
            let prefix = format!("{dir}/");
            if let Some(merged) = rows.iter().find(|r| {
                matches!(r, ListRow::Repo { path, depth, .. } if *depth <= row.depth() && path.starts_with(&prefix))
            }) {
                return Some(merged.key().to_owned());
            }
        }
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
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].key(), "repo:a/core");
        assert_eq!(filtered[1].key(), "repo:b/sub/lib");
        assert_eq!(filtered[1].parent_dir(), None);
        assert_eq!(store.fallback_key(&rows[0], &filtered).as_deref(), Some("repo:b/sub/lib"));
        assert_eq!(store.targets_for(Some(&filtered[1])).len(), 1);
        assert_eq!(store.target_refs(Some(&filtered[1]))[0].path, "b/sub/lib");
        store.set_filter("@dirty");
        let nested = store.build_rows();
        let row = nested.iter().find(|row| row.key() == "repo:b/sub/lib").unwrap();
        assert_eq!(row.parent_dir(), Some("b"));
        store.set_filter("");
        assert_eq!(store.collapsed_count(), 2);
        assert_eq!(store.build_rows()[0].key(), "dir:b");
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
        assert_eq!(keys(&store), ["repo:a/r", "dir:z", "repo:z/a", "repo:z/b", "repo:alpha", "repo:beta"]);
        store.toggle_sort_dir();
        assert_eq!(keys(&store), ["dir:z", "repo:z/b", "repo:z/a", "repo:a/r", "repo:beta", "repo:alpha"]);
    }
}
