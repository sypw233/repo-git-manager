#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub xy: String,
    pub renamed_from: Option<String>,
    pub path: String,
}

#[derive(Debug, Clone, Default)]
pub struct RepoInfo {
    pub abs_path: String,
    pub path: String,
    pub name: String,
    pub group: String,
    pub branch: String,
    pub head: String,
    pub upstream: String,
    pub comparison_known: bool,
    pub ahead: u32,
    pub behind: u32,
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub dirty: bool,
    pub changes: std::sync::Arc<[ChangedFile]>,
    pub changes_truncated: bool,
    pub last_commit: String,
    pub last_commit_author: String,
    pub last_commit_date: String,
    pub last_commit_ts: i64,
    pub remote: String,
    pub remote_loaded: bool,
    pub error: Option<String>,
}

impl RepoInfo {
    pub fn sync_state(&self) -> SyncState {
        if self.error.is_some() || self.branch == "(detached)" {
            SyncState::Unknown
        } else if self.upstream.is_empty() {
            SyncState::NoUpstream
        } else if !self.comparison_known {
            SyncState::Unknown
        } else {
            match (self.ahead, self.behind) {
                (0, 0) => SyncState::Synced,
                (_, 0) => SyncState::Ahead,
                (0, _) => SyncState::Behind,
                _ => SyncState::Diverged,
            }
        }
    }

    pub fn change_total(&self) -> u32 {
        self.staged + self.unstaged + self.untracked
    }
    pub fn is_dirty_or_error(&self) -> bool {
        self.dirty || self.error.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncState {
    Ahead,
    Behind,
    Diverged,
    Synced,
    NoUpstream,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    Path,
    Status,
    Changes,
    Behind,
    Ahead,
    Recent,
}

impl SortField {
    pub const ALL: [SortField; 6] = [
        SortField::Path,
        SortField::Status,
        SortField::Changes,
        SortField::Behind,
        SortField::Ahead,
        SortField::Recent,
    ];
    pub fn label(self) -> &'static str {
        match self {
            SortField::Path => "路径",
            SortField::Status => "状态",
            SortField::Changes => "改动数",
            SortField::Behind => "落后",
            SortField::Ahead => "领先",
            SortField::Recent => "最近提交",
        }
    }
    pub fn default_desc(self) -> bool {
        !matches!(self, SortField::Path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortState {
    pub field: SortField,
    pub desc: bool,
}

impl SortState {
    pub fn label(&self) -> String {
        format!("{}{}", self.field.label(), if self.desc { "↓" } else { "↑" })
    }
}

#[derive(Debug, Clone)]
pub enum ListRow {
    Dir {
        key: String,
        dir: String,
        label: String,
        depth: usize,
        collapsed: bool,
        repos: std::sync::Arc<[usize]>,
        dirty: usize,
    },
    Repo {
        key: String,
        index: usize,
        path: String,
        depth: usize,
    },
}

impl ListRow {
    pub fn key(&self) -> &str {
        match self {
            ListRow::Dir { key, .. } | ListRow::Repo { key, .. } => key,
        }
    }
    pub fn depth(&self) -> usize {
        match self {
            ListRow::Dir { depth, .. } | ListRow::Repo { depth, .. } => *depth,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionId {
    Fetch,
    Pull,
    Push,
    Status,
    Log,
    HistoryWrite,
    Stash,
    StashPop,
    AddAll,
    UnstageAll,
    Commit,
    Discard,
    Checkout,
    Branch,
    ResetHard,
    Clean,
    StageFile,
    UnstageFile,
    DiscardFile,
    CleanFile,
}

#[derive(Debug, Clone)]
pub struct BatchResult {
    pub repo_path: String,
    pub repo_abs: String,
    pub ok: bool,
    pub skipped: bool,
    pub output: String,
    pub duration_ms: u128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Add,
    Del,
    Hunk,
    Meta,
    Context,
    Plain,
}

#[derive(Debug, Clone)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct FileDiff {
    pub file: ChangedFile,
    pub lines: Vec<DiffLine>,
    pub added: usize,
    pub removed: usize,
    pub binary: bool,
    pub truncated: bool,
    pub error: Option<String>,
}
