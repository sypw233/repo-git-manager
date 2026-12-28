#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub xy: String,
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
    pub ahead: u32,
    pub behind: u32,
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub dirty: bool,
    pub changes: Vec<ChangedFile>,
    pub last_commit: String,
    pub last_commit_author: String,
    pub last_commit_date: String,
    pub last_commit_ts: i64,
    pub remote: String,
    pub remote_loaded: bool,
    pub error: Option<String>,
}

impl RepoInfo {
    pub fn change_total(&self) -> u32 {
        self.staged + self.unstaged + self.untracked
    }
    pub fn is_dirty_or_error(&self) -> bool {
        self.dirty || self.error.is_some()
    }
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
        repos: Vec<RepoInfo>,
    },
    Repo {
        key: String,
        repo: RepoInfo,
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

impl ActionId {
    pub fn as_str(self) -> &'static str {
        match self {
            ActionId::Fetch => "fetch",
            ActionId::Pull => "pull",
            ActionId::Push => "push",
            ActionId::Status => "status",
            ActionId::Log => "log",
            ActionId::Stash => "stash",
            ActionId::StashPop => "stash-pop",
            ActionId::AddAll => "add-all",
            ActionId::UnstageAll => "unstage-all",
            ActionId::Commit => "commit",
            ActionId::Discard => "discard",
            ActionId::Checkout => "checkout",
            ActionId::Branch => "branch",
            ActionId::ResetHard => "reset-hard",
            ActionId::Clean => "clean",
            ActionId::StageFile => "stage-file",
            ActionId::UnstageFile => "unstage-file",
            ActionId::DiscardFile => "discard-file",
            ActionId::CleanFile => "clean-file",
        }
    }
}

#[derive(Debug, Clone)]
pub struct BatchResult {
    pub repo_path: String,
    pub repo_abs: String,
    pub action: ActionId,
    pub ok: bool,
    pub skipped: bool,
    pub output: String,
    pub duration_ms: u128,
}

#[derive(Debug, Clone)]
pub struct LoadProgress {
    pub done: usize,
    pub total: usize,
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
