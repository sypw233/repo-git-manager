use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    Branch,
    Push,
    Commit,
    HistoryRepos,
    History(usize),
    Model,
}

#[derive(Debug, Clone)]
pub struct PickerItem {
    pub label: String,
    pub hint: String,
    pub active: bool,
    pub disabled: bool,
    pub reason: String,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct PickerButton {
    pub id: String,
    pub label: String,
    pub danger: bool,
}

#[derive(Debug, Clone)]
pub struct PickerState {
    pub(super) merges: HashSet<usize>,
    pub(super) push: Option<push::PushPicker>,
    pub(super) branch_lists: Vec<BranchList>,
    pub kind: PickerKind,
    pub title: String,
    pub summary: String,
    pub items: Vec<PickerItem>,
    pub selected: usize,
    pub scroll: usize,
    pub loading: bool,
    pub loading_more: bool,
    pub error: Option<String>,
    pub empty_text: String,
    pub has_more: bool,
    pub action: ActionId,
    pub targets: Vec<RepoInfo>,
    pub primary_path: String,
    pub origin_batch: bool,
    pub skip_unavailable: bool,
    pub seq: u64,
    pub buttons: Vec<PickerButton>,
    pub box_rect: Rect,
    pub list_height: usize,
    pub scroll_max: usize,
}

impl PickerState {
    pub fn reveal_selected(&mut self) -> bool {
        let old = self.scroll;
        self.scroll = old.clamp(
            (self.selected + 1).saturating_sub(self.list_height.max(1)),
            self.selected,
        );
        old != self.scroll
    }

    pub(super) fn set_branches(&mut self, lists: Vec<BranchList>) {
        self.loading = false;
        self.items = branch_items(&lists);
        self.scroll = 0;
        self.selected = self
            .items
            .iter()
            .position(|item| !item.disabled)
            .unwrap_or(0);
        let failed = lists.iter().filter(|list| list.is_err()).count();
        self.summary = format!(
            "{} · {} 个本地分支",
            picker_target_summary(&self.targets),
            self.items.len()
        );
        if failed > 0 {
            self.summary
                .push_str(&format!(" · {failed} 个仓库读取失败"));
            if self.items.is_empty() {
                if let Some(err) = lists.iter().find_map(|list| list.as_ref().err()) {
                    self.empty_text = format!("读取分支失败：{err}（按 i 手动输入）");
                }
            }
        }
        self.branch_lists = lists;
    }
}

fn branch_items(lists: &[BranchList]) -> Vec<PickerItem> {
    let mut counts = HashMap::new();
    let mut ordered = Vec::new();
    for branch in lists.iter().flatten().flatten() {
        let count = counts.entry(&branch.name).or_insert_with(|| {
            ordered.push(branch);
            0usize
        });
        *count += usize::from(!branch.current);
    }
    let total = lists.len();
    ordered
        .into_iter()
        .map(|branch| {
            let available = counts[&branch.name];
            let hint = if total > 1 {
                format!("{available}/{total} 可切换")
            } else if branch.current {
                "当前分支".into()
            } else if !branch.upstream.is_empty() {
                format!("→ {}", branch.upstream)
            } else {
                branch.date.clone()
            };
            PickerItem {
                label: branch.name.clone(),
                value: branch.name.clone(),
                active: total == 1 && branch.current,
                disabled: available == 0,
                reason: if total > 1 {
                    "无可切换仓库"
                } else {
                    "当前分支"
                }
                .into(),
                hint,
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct DiffState {
    pub full: bool,
    pub changes: Vec<usize>,
    pub focus_change: Option<usize>,
    pub history: Option<Box<HistoryDiff>>,
    pub repo: RepoInfo,
    pub files: Arc<[ChangedFile]>,
    pub selected: usize,
    pub file_scroll: usize,
    pub scroll: usize,
    pub diff: Option<Arc<FileDiff>>,
    pub loading: bool,
    pub retried: bool,
    pub error: Option<String>,
    pub seq: u64,
    pub view_h: usize,
    pub max_scroll: usize,
    pub files_view: Rect,
    pub wrapped: Vec<ratatui::text::Line<'static>>,
}

#[derive(Debug, Clone)]
pub struct HistoryDiff {
    pub comparing: bool,
    pub picker: PickerState,
    pub revision: Option<Arc<crate::diff::Revision>>,
}

impl DiffState {
    pub fn max_file_scroll(&self) -> usize {
        self.files
            .len()
            .saturating_sub(self.files_view.height.max(1) as usize)
    }

    pub fn reveal_file(&mut self) {
        let h = self.files_view.height.max(1) as usize;
        self.file_scroll = self
            .file_scroll
            .clamp((self.selected + 1).saturating_sub(h), self.selected)
            .min(self.max_file_scroll());
    }
}

#[derive(Debug, Clone)]
pub struct ResultState {
    pub action: ActionId,
    pub title: String,
    pub results: Vec<BatchResult>,
    pub total: usize,
    pub done: usize,
    pub executing: bool,
    pub counts: (usize, usize, usize),
    pub width: usize,
    pub wrapped: Vec<ratatui::text::Line<'static>>,
}

#[derive(Debug, Clone)]
pub struct ConfirmState {
    pub history: Option<Box<(PickerState, crate::history::Plan)>>,
    pub prechecked: Vec<Option<String>>,
    pub origin: Mode,
    pub scroll: usize,
    pub max_scroll: usize,
    pub view_h: usize,
    pub action: ActionId,
    pub arg: String,
    pub targets: Vec<RepoInfo>,
    pub skip_unavailable: bool,
}

#[derive(Debug, Clone)]
pub struct BatchState {
    pub selected: usize,
    pub scroll: usize,
    pub view_h: usize,
}

impl BatchState {
    pub fn ensure_visible(&mut self, total: usize) {
        let h = self.view_h.max(1);
        self.selected = self.selected.min(total.saturating_sub(1));
        self.scroll = self
            .scroll
            .clamp((self.selected + 1).saturating_sub(h), self.selected)
            .min(total.saturating_sub(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refs::BranchInfo;

    #[test]
    fn first_current_branch_can_be_available_elsewhere() {
        let branch = |name: &str, current| BranchInfo {
            name: name.into(),
            current,
            upstream: String::new(),
            date: String::new(),
        };
        let items = branch_items(&[
            Ok(vec![branch("main", true)]),
            Ok(vec![
                branch("other", true),
                branch("main", false),
                branch("feature", false),
            ]),
            Err("读取失败".into()),
        ]);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].hint, "1/3 可切换");
        assert!(!items[0].disabled && items[1].disabled && !items[2].disabled);
    }
}
