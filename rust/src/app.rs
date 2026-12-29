use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::style::Color;

use crate::actions::{
    action_command, action_steps, actions, file_actions, find_action, find_action_by_key,
    unavailable_reason, validate_action_arg, ActionDef,
};
use crate::acp;
use crate::clipboard::copy_text;
use crate::config::Config;
use crate::diff::load_file_diff;
use crate::discover::{spawn_load_repos, DiscoverOptions, LoadMessage};
use crate::git::{commit_selected, load_remote_for, read_repo_status};
use crate::refs::{list_branches, list_commits};
use crate::store::RepoStore;
use crate::theme;
use crate::types::{
    ActionId, BatchResult, ChangedFile, FileDiff, ListRow, RepoInfo, SortField,
};
use unicode_width::UnicodeWidthChar;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    List,
    Batch,
    Diff,
    Help,
    Result,
    Confirm,
    Picker,
    Commit,
    Settings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitId {
    Toolbar(String),
    MenuItem(usize),
    InputConfirm,
    InputCancel,
    ListRow(usize),
    ListSel(usize),
    ListFold(usize),
    DetailFile(usize),
    DetailCheck(usize),
    DetailAction(&'static str),
    DiffFile(usize),
    DiffCheck(usize),
    DiffBtn(&'static str),
    BatchBack,
    BatchItem(usize),
    ConfirmYes,
    ConfirmNo,
    PickerItem(usize),
    PickerBtn(String),
    ResultBtn(&'static str),
    HelpBtn(&'static str),
    Toast,
    ScrollBar(ScrollArea),
    CommitCheck(usize),
    CommitAll,
    CommitNone,
    CommitAi,
    CommitSubmit,
    CommitCancel,
    CommitInput,
    SettingsRow(usize),
    SettingsRefreshModels,
    SettingsClose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollArea {
    List,
    Diff,
    Result,
    Help,
    Batch,
    Picker,
    Menu,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingField {
    AcpCommand,
    AcpTimeout,
    AcpModel,
    Concurrency,
    DefaultSort,
    DefaultSortDesc,
    DefaultDirtyOnly,
    AutoRemote,
}

impl SettingField {
    pub const ALL: [SettingField; 8] = [
        SettingField::AcpCommand,
        SettingField::AcpTimeout,
        SettingField::AcpModel,
        SettingField::Concurrency,
        SettingField::DefaultSort,
        SettingField::DefaultSortDesc,
        SettingField::DefaultDirtyOnly,
        SettingField::AutoRemote,
    ];
    pub fn label(self) -> &'static str {
        match self {
            SettingField::AcpCommand => "ACP 命令",
            SettingField::AcpTimeout => "ACP 超时（秒）",
            SettingField::AcpModel => "AI 模型",
            SettingField::Concurrency => "扫描并发数",
            SettingField::DefaultSort => "默认排序",
            SettingField::DefaultSortDesc => "默认排序方向",
            SettingField::DefaultDirtyOnly => "启动仅看改动",
            SettingField::AutoRemote => "自动获取远端",
        }
    }
    pub fn is_text(self) -> bool {
        matches!(
            self,
            SettingField::AcpCommand
                | SettingField::AcpTimeout
                | SettingField::AcpModel
                | SettingField::Concurrency
        )
    }
}

#[derive(Debug, Clone)]
pub struct SettingsState {
    pub selected: usize,
    pub scroll: usize,
    pub view_h: usize,
    pub max_scroll: usize,
    pub box_rect: Rect,
}

#[derive(Debug, Clone)]
pub struct HitRegion {
    pub rect: Rect,
    pub id: HitId,
}

#[derive(Debug, Clone)]
pub struct ToastState {
    pub message: String,
    pub color: Color,
    pub expires_at: Instant,
}

#[derive(Debug, Clone)]
pub enum InputPurpose {
    Filter,
    OpenRoot,
    Prompt {
        action: ActionId,
        targets: Vec<RepoInfo>,
        skip_unavailable: bool,
        return_mode: Mode,
    },
    SettingText {
        field: SettingField,
    },
}

#[derive(Debug, Clone)]
pub struct InputState {
    pub purpose: InputPurpose,
    pub label: String,
    pub placeholder: String,
    pub value: String,
    pub cursor: usize,
    pub error: Option<String>,
    pub validate: Option<fn(&str) -> Option<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKind {
    Sort,
    Overflow,
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    Item,
    Header(String),
    Separator,
}

#[derive(Debug, Clone)]
pub enum MenuAction {
    None,
    Toolbar(String),
    SortField(SortField),
    SortDir(bool),
    ContextGit(ActionId),
    ContextOpenDiff,
    ContextRefresh,
    ContextCopyRel,
    ContextCopyAbs,
    ContextCopyRemote,
    DirToggleCollapse(String),
    DirOnly(String),
    DirSelect { dir: String, select: bool },
    DirCopy { dir: String, abs: bool },
    FileOpenDiff,
    FileAction(ActionId),
    FileCopy { abs: bool },
    DetailCopySelection,
    DetailCopyAll,
    DetailSelectAll,
    DetailClearSelection,
    PaneCopySelection(TextPane),
    PaneCopyAll(TextPane),
    PaneSelectAll(TextPane),
    PaneClearSelection(TextPane),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextPane {
    Diff,
    Result,
    Help,
}

#[derive(Debug, Clone)]
pub struct MenuEntry {
    pub kind: EntryKind,
    pub label: String,
    pub hint: String,
    pub action: MenuAction,
    pub enabled: bool,
    pub danger: bool,
    pub active: bool,
}

impl MenuEntry {
    pub fn header(label: &str) -> Self {
        MenuEntry {
            kind: EntryKind::Header(label.to_string()),
            label: label.to_string(),
            hint: String::new(),
            action: MenuAction::None,
            enabled: false,
            danger: false,
            active: false,
        }
    }
    pub fn separator() -> Self {
        MenuEntry {
            kind: EntryKind::Separator,
            label: String::new(),
            hint: String::new(),
            action: MenuAction::None,
            enabled: false,
            danger: false,
            active: false,
        }
    }
    pub fn item(
        label: &str,
        hint: &str,
        action: MenuAction,
        enabled: bool,
        danger: bool,
        active: bool,
    ) -> Self {
        MenuEntry {
            kind: EntryKind::Item,
            label: label.to_string(),
            hint: hint.to_string(),
            action,
            enabled,
            danger,
            active,
        }
    }
    pub fn is_selectable(&self) -> bool {
        matches!(self.kind, EntryKind::Item) && self.enabled
    }
}

#[derive(Debug, Clone)]
pub enum ContextTarget {
    Repo {
        targets: Vec<RepoInfo>,
        summary: String,
        single: bool,
    },
    Dir {
        dir: String,
        repos: Vec<RepoInfo>,
        summary: String,
    },
    File {
        repo_path: String,
        repo_abs: String,
        repo: RepoInfo,
        file: ChangedFile,
        display_path: String,
        from_diff: bool,
    },
}

impl ContextTarget {
    pub fn targets(&self) -> Vec<RepoInfo> {
        match self {
            ContextTarget::Repo { targets, .. } => targets.clone(),
            ContextTarget::Dir { repos, .. } => repos.clone(),
            ContextTarget::File { repo, .. } => vec![repo.clone()],
        }
    }
    pub fn summary(&self) -> String {
        match self {
            ContextTarget::Repo { summary, .. } => summary.clone(),
            ContextTarget::Dir { summary, .. } => summary.clone(),
            ContextTarget::File { display_path, .. } => format!("目标：{}", display_path),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MenuState {
    pub kind: MenuKind,
    pub title: String,
    pub summary: String,
    pub entries: Vec<MenuEntry>,
    pub selected: usize,
    pub scroll: usize,
    pub x: u16,
    pub y: u16,
    pub box_rect: Rect,
    pub visible_rows: usize,
    pub ctx: Option<ContextTarget>,
    pub pointer_x: u16,
    pub pointer_y: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    Branch,
    Commit,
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

#[derive(Debug, Clone)]
pub struct DiffState {
    pub repo: RepoInfo,
    pub files: Vec<ChangedFile>,
    pub selected: usize,
    pub file_scroll: usize,
    pub scroll: usize,
    pub diff: Option<FileDiff>,
    pub loading: bool,
    pub error: Option<String>,
    pub seq: u64,
    pub view_h: usize,
    pub max_scroll: usize,
    pub files_view_h: usize,
}

#[derive(Debug, Clone)]
pub struct ResultState {
    pub action: ActionId,
    pub title: String,
    pub results: Vec<BatchResult>,
    pub total: usize,
    pub done: usize,
    pub executing: bool,
    pub scroll: usize,
    pub view_h: usize,
    pub max_scroll: usize,
}

#[derive(Debug, Clone)]
pub struct ConfirmState {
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

#[derive(Debug)]
pub enum AppEvent {
    Load { seq: u64, msg: LoadMessage },
    BatchProgress { done: usize, total: usize },
    BatchDone { results: Vec<BatchResult> },
    RepoRefreshed(RepoInfo),
    RefreshComplete { count: usize },
    RemoteLoaded { abs_path: String, remote: String },
    Branches { seq: u64, repo_abs: String, result: Result<Vec<crate::refs::BranchInfo>, String> },
    Commits { seq: u64, skip: usize, result: Result<(Vec<crate::refs::CommitInfo>, bool), String> },
    DiffLoaded { seq: u64, result: FileDiff },
    CommitDone { repo_abs: String, result: Result<String, String> },
    CommitAi { seq: u64, result: Result<String, String> },
    Models { seq: u64, result: Result<acp::AcpModels, String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetailSelection {
    pub anchor_line: usize,
    pub anchor_col: usize,
    pub focus_line: usize,
    pub focus_col: usize,
}

#[derive(Clone)]
pub struct CommitModal {
    pub repo_abs: String,
    pub repo_path: String,
    pub files: Vec<ChangedFile>,
    pub message: String,
    pub cursor: usize,
    pub error: Option<String>,
    pub submitting: bool,
    pub generating: bool,
    pub gen_started: Option<Instant>,
    pub gen_seq: u64,
    pub gen_cancel: Option<Arc<AtomicBool>>,
    pub return_mode: Mode,
    pub box_rect: Rect,
    pub msg_rect: Rect,
    pub file_scroll: usize,
    pub file_view_h: usize,
}

pub struct App {
    pub store: RepoStore,
    pub root: String,
    pub opts: DiscoverOptions,
    pub concurrency: usize,
    pub config: Config,
    pub settings: SettingsState,
    pub mode: Mode,
    pub rows: Vec<ListRow>,
    pub cursor: usize,
    pub cursor_key: Option<String>,
    pub list_scroll: usize,
    pub list_view_h: usize,
    pub list_max_scroll: usize,
    pub diff_scroll: usize,
    pub diff_view_h: usize,
    pub diff_max_scroll: usize,
    pub detail_files: Vec<ChangedFile>,
    pub detail_repo_abs: Option<String>,
    pub detail_view: Option<Rect>,
    pub detail_lines: Vec<String>,
    pub detail_sel: Option<DetailSelection>,
    pub detail_dragging: bool,
    pub detail_drag_moved: bool,
    pub detail_pending_click: Option<HitId>,
    pub commit_selection: HashMap<String, BTreeSet<String>>,
    pub commit_modal: Option<CommitModal>,
    pub diff_lines: Vec<String>,
    pub diff_view: Option<Rect>,
    pub diff_sel: Option<DetailSelection>,
    pub result_lines: Vec<String>,
    pub result_view: Option<Rect>,
    pub result_sel: Option<DetailSelection>,
    pub help_lines: Vec<String>,
    pub help_view: Option<Rect>,
    pub help_sel: Option<DetailSelection>,
    pub pane_drag: Option<(TextPane, bool)>,
    pub help_scroll: usize,
    pub help_view_h: usize,
    pub help_max_scroll: usize,
    pub help_wrapped: Vec<HelpLine>,
    pub result_scroll: usize,
    pub result_view_h: usize,
    pub result_max_scroll: usize,
    pub loading: bool,
    pub scanning: bool,
    pub load_done: usize,
    pub load_total: usize,
    pub load_seq: u64,
    pub busy: bool,
    pub status: (String, Color),
    pub toast: Option<ToastState>,
    pub input: Option<InputState>,
    pub menu: Option<MenuState>,
    pub picker: Option<PickerState>,
    pub diff: Option<DiffState>,
    pub result: Option<ResultState>,
    pub confirm: Option<ConfirmState>,
    pub batch: BatchState,
    pub tx: Sender<AppEvent>,
    pub rx: Receiver<AppEvent>,
    pub hit_regions: Vec<HitRegion>,
    pub hover: Option<HitId>,
    pub last_click: Option<(Instant, HitId)>,
    pub pending_remote: HashSet<String>,
    pub pending_refresh: usize,
    pub refresh_toast: Option<(String, Color)>,
    pub term_size: (u16, u16),
    pub diff_seq: u64,
    pub picker_seq: u64,
    pub quit: bool,
    pub toolbar_hidden: Vec<(String, String)>,
    pub sort_button_x: u16,
    pub more_button_x: u16,
    pub toolbar_buttons: Vec<(String, String, Rect)>,
    pub input_cursor_pos: Option<(u16, u16)>,
    pub detail_repo_loaded_for: Option<String>,
    pub scroll_drag: Option<ScrollArea>,
    pub batch_selected: usize,
    pub toolbar_hidden_prefix: String,
}

pub struct HelpLine {
    pub kind: HelpLineKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpLineKind {
    Normal,
    Section,
    Title,
    Key,
}

pub fn help_content() -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    vec![
        (
            "导航与选择",
            vec![
                ("↑ / ↓ 或 k / j", "移动光标（列表自动滚动）"),
                ("PgUp / PgDn", "翻页移动 10 行"),
                ("g / G 或 Home / End", "跳到顶部 / 底部"),
                ("Space 或 v", "勾选当前仓库 / 当前目录整组"),
                ("鼠标左键点击", "移动光标；点击 [ ] 勾选；双击快速勾选"),
                ("鼠标右键仓库/目录行", "打开上下文菜单（不改变勾选/折叠，目录行作用于其下全部仓库）"),
                ("Menu / Shift+F10 / m", "键盘打开当前行上下文菜单；菜单内 ↑↓/j/k、PgUp/PgDn、g/G、Enter、Esc"),
                ("右键详情/Diff 变更文件", "文件级菜单：查看 Diff、暂存、取消暂存、放弃改动、复制路径"),
                ("a / u", "全选当前可见仓库 / 清空选择"),
                ("鼠标滚轮 / 拖动滚动条", "滚动列表（不移动光标）"),
                ("工具栏按钮", "列表顶部单行自适应按钮；窄屏自动收进 [更多 ▾] 下拉菜单，排序按钮点击弹出下拉选择"),
                ("D 或工具栏 [仅改动]", "切换仅显示有改动/错误的仓库（过滤、仅看目录时自动展开）"),
                ("工具栏折叠切换按钮", "一键全折叠 / 全展开；z 折叠当前目录，键盘 Z / X 仍可用"),
                ("输入框按钮", "输入框右侧 [确认 Enter] [取消/清除 Esc] 可点击提交或取消"),
                ("详情文本选择", "在详情面板按住鼠标左键拖动选择文本，选区高亮显示；Esc 清除选区"),
                ("复制详情文本", "Ctrl+C 复制选中文本；右键详情文本可复制选中/全部详情、全选或清除选择"),
                ("Diff / 帮助 / 结果文本选择", "在内容区按住鼠标左键拖动选择文本，选区高亮；Ctrl+C 复制选中，Ctrl+A 全选，Esc 先清除选区；右键菜单复制选中/全部/全选/清除"),
            ],
        ),
        (
            "目录树与折叠",
            vec![
                ("← 或 h", "折叠当前目录 / 跳到父目录"),
                ("→ 或 l", "展开当前目录 / 进入子项"),
                ("z", "切换当前目录折叠状态"),
                ("Z / X", "全部折叠 / 全部展开"),
                ("点击 ▸/▾ 或双击目录", "切换折叠；过滤/仅改动/仅看目录时自动展开"),
            ],
        ),
        (
            "过滤（支持组合语法）",
            vec![
                ("/", "打开过滤输入框，输入实时生效"),
                ("空格分隔多词", "多个关键词 AND 匹配（路径/分支/upstream/最近提交）"),
                ("-关键词", "排除包含该关键词的仓库"),
                ("@dirty / @clean", "有改动或错误 / 干净仓库"),
                ("@ahead / @behind / @error", "领先 / 落后 / 读取失败"),
                ("@staged / @unstaged / @untracked", "有暂存 / 未暂存 / 未跟踪改动"),
                ("@selected", "只显示已勾选仓库"),
                ("Esc", "清除过滤（过滤时目录自动展开）"),
            ],
        ),
        (
            "排序",
            vec![
                ("s", "路径 → 状态 → 改动数 → 落后 → 领先 → 最近提交 循环切换"),
                ("S", "切换升序 / 降序"),
                ("点击 [排序] 按钮", "弹出下拉菜单（↑↓ + Enter / 数字键 1-8 / 鼠标点击）"),
                ("排序指示", "列表标题如 [改动数↓]"),
            ],
        ),
        (
            "打开 / 切换目录",
            vec![
                ("o 或工具栏 [打开 o]", "在应用内切换扫描根目录，无需退出重开"),
                ("输入路径", "支持绝对路径、相对当前根目录路径、~/ 开头路径；Tab 补全目录名，Ctrl+U 清空输入"),
                ("Enter 或 [打开 Enter]", "验证并切换目录，自动清空过滤/仅改动/仅看目录/选择并重新扫描"),
                ("Esc 或 [取消 Esc]", "取消切换，保持当前目录"),
            ],
        ),
        (
            "查看 Diff",
            vec![
                ("d", "打开当前仓库 Diff；目录行打开首个有改动仓库"),
                ("点击详情中的变更文件", "直接打开该文件 Diff"),
                ("↑ / ↓ 或 k / j", "切换文件"),
                ("PgUp / PgDn", "滚动 diff 内容"),
                ("g / G", "滚动到顶部 / 底部"),
                ("鼠标点击 / 滚轮 / 拖动", "点击文件切换；滚轮/拖动滚动 diff；右键文件菜单"),
                ("Diff 工具栏", "← 返回、文件↑↓、上页/下页、顶部/底部，窄屏收进 [更多 ▾]"),
                ("Space / a", "勾选当前文件 / 全选或取消全选文件（用于提交）"),
                ("c", "打开提交弹窗，提交 Diff 中勾选的文件"),
                ("Esc / d / q", "清除选区（如有）或返回列表"),
            ],
        ),
        (
            "设置",
            vec![
                (", 或工具栏 [设置]", "打开设置弹窗：AI 模型、ACP 命令、ACP 超时、并发数、默认排序字段/方向、启动仅看改动、自动获取远端"),
                ("AI 模型", "设置中选中「AI 模型」按 Enter 或点击行，通过 ACP 获取 Agent 模型列表后选择；r 刷新，i 手动输入模型 ID"),
                ("ACP 命令 / 超时 / 并发", "Enter 编辑后保存；模型和 ACP 配置在下一次 AI 生成提交信息时生效，默认排序/仅改动立即应用"),
                ("配置文件", "保存至 ~/.config/repo-git-manager/config.json（RGM_CONFIG 可覆盖路径）；RGM_ACP_COMMAND / RGM_ACP_TIMEOUT / RGM_CONCURRENCY 环境变量优先"),
                ("设置弹窗操作", "↑↓ 选择 · Enter 编辑/切换 · Space 切换开关 · r 刷新模型列表 · Esc 关闭；支持鼠标点击、滚轮和按钮"),
            ],
        ),
        (
            "批量操作与刷新",
            vec![
                ("Enter", "打开批量操作菜单"),
                ("右键菜单 / 批量操作", "支持 Fetch/Pull/Push/Status/Log/Add/Unstage/Commit/Stash/Discard/Clean/Checkout/Branch/Reset…"),
                ("详情勾选文件 / c", "在详情或 Diff 中勾选要提交的文件（默认全选），按 c 打开提交弹窗"),
                ("提交弹窗", "↑↓ 选择文件，Space 勾选，a 全选，Enter 进入提交信息，Ctrl+S 提交，Ctrl+G 调用 ACP AI 生成提交信息，Esc 取消"),
                ("AI 生成提交信息", "默认命令 opencode acp，可在设置中配置命令/模型/超时；只读权限自动允许，写/执行权限自动拒绝；生成中再按 Ctrl+G 取消"),
                ("切换分支 / 重置提交", "c / r 弹出选择器（本地分支或最近 10 条提交，可 [加载更多]/[刷新]/[手动输入]）"),
                ("右键菜单操作", "目录行作用于目录下全部仓库；多选时右键已勾选行作用于全部已勾选仓库"),
                ("f", "重新扫描全部仓库"),
                ("r", "刷新当前仓库或目录下所有仓库的状态"),
                ("?", "打开/关闭帮助"),
                ("q 或 Ctrl+C", "退出（也可点工具栏 [退出]）"),
                ("结果 / 帮助视图", "顶部自适应按钮：翻页/顶部/底部/返回，窄屏收进 [更多 ▾]"),
            ],
        ),
    ]
}

impl App {
    pub fn new(root: String, opts: DiscoverOptions) -> Self {
        let (tx, rx) = mpsc::channel();
        let config = Config::load();
        let concurrency = config.effective_concurrency();
        let mut store = RepoStore::new(root.clone(), opts.clone());
        store.set_sort(config.default_sort, Some(config.default_sort_desc));
        store.dirty_only = config.default_dirty_only;
        let mut app = App {
            store,
            root,
            opts,
            concurrency,
            config,
            settings: SettingsState {
                selected: 0,
                scroll: 0,
                view_h: 8,
                max_scroll: 0,
                box_rect: Rect::default(),
            },
            mode: Mode::List,
            rows: Vec::new(),
            cursor: 0,
            cursor_key: None,
            list_scroll: 0,
            list_view_h: 10,
            list_max_scroll: 0,
            diff_scroll: 0,
            diff_view_h: 10,
            diff_max_scroll: 0,
            detail_files: Vec::new(),
            detail_repo_abs: None,
            detail_view: None,
            detail_lines: Vec::new(),
            detail_sel: None,
            detail_dragging: false,
            detail_drag_moved: false,
            detail_pending_click: None,
            commit_selection: HashMap::new(),
            commit_modal: None,
            diff_lines: Vec::new(),
            diff_view: None,
            diff_sel: None,
            result_lines: Vec::new(),
            result_view: None,
            result_sel: None,
            help_lines: Vec::new(),
            help_view: None,
            help_sel: None,
            pane_drag: None,
            help_scroll: 0,
            help_view_h: 10,
            help_max_scroll: 0,
            help_wrapped: Vec::new(),
            result_scroll: 0,
            result_view_h: 10,
            result_max_scroll: 0,
            loading: true,
            scanning: true,
            load_done: 0,
            load_total: 0,
            load_seq: 0,
            busy: false,
            status: (String::new(), theme::MUTED),
            toast: None,
            input: None,
            menu: None,
            picker: None,
            diff: None,
            result: None,
            confirm: None,
            batch: BatchState {
                selected: 0,
                scroll: 0,
                view_h: 10,
            },
            tx,
            rx,
            hit_regions: Vec::new(),
            hover: None,
            last_click: None,
            pending_remote: HashSet::new(),
            pending_refresh: 0,
            refresh_toast: None,
            term_size: (120, 36),
            diff_seq: 0,
            picker_seq: 0,
            quit: false,
            toolbar_hidden: Vec::new(),
            sort_button_x: 0,
            more_button_x: 0,
            toolbar_buttons: Vec::new(),
            input_cursor_pos: None,
            detail_repo_loaded_for: None,
            scroll_drag: None,
            batch_selected: 0,
            toolbar_hidden_prefix: "toolbar".to_string(),
        };
        app.start_load(true);
        app
    }

    pub fn start_load(&mut self, reset: bool) {
        if reset {
            let saved_selection = self.store.selection.clone();
            self.store.set_repos(Vec::new());
            self.store.selection = saved_selection;
            self.cursor = 0;
            self.cursor_key = None;
            self.list_scroll = 0;
            self.clear_detail_selection();
            self.rebuild_rows();
        }
        self.scanning = true;
        self.loading = true;
        self.load_done = 0;
        self.load_total = 0;
        self.load_seq += 1;
        let seq = self.load_seq;
        self.set_status("正在扫描仓库…", theme::YELLOW);
        let root = self.root.clone();
        let opts = self.opts.clone();
        let concurrency = self.concurrency;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let (ltx, lrx) = mpsc::channel();
            let _handle = spawn_load_repos(root, opts, concurrency, ltx);
            while let Ok(msg) = lrx.recv() {
                if tx.send(AppEvent::Load { seq, msg }).is_err() {
                    break;
                }
            }
        });
    }

    pub fn set_status(&mut self, msg: &str, color: Color) {
        self.status = (msg.to_string(), color);
    }

    pub fn show_toast(&mut self, msg: &str, color: Color) {
        self.status = (msg.to_string(), color);
        self.toast = Some(ToastState {
            message: msg.to_string(),
            color,
            expires_at: Instant::now() + Duration::from_millis(2400),
        });
    }

    pub fn current_row(&self) -> Option<ListRow> {
        self.rows.get(self.cursor).cloned()
    }

    pub fn rebuild_rows(&mut self) {
        let prev_key = self
            .cursor_key
            .clone()
            .or_else(|| self.rows.get(self.cursor).map(|r| r.key().to_string()));
        let prev_row = self.rows.get(self.cursor).cloned();
        self.rows = self.store.build_rows();
        if self.rows.is_empty() {
            self.cursor = 0;
            self.cursor_key = None;
            self.list_scroll = 0;
            self.clear_detail_selection();
            return;
        }
        let mut new_cursor = None;
        if let Some(key) = &prev_key {
            if let Some(pos) = self.rows.iter().position(|r| r.key() == key) {
                new_cursor = Some(pos);
            }
        }
        if new_cursor.is_none() {
            if let Some(prev) = &prev_row {
                if let Some(key) = self.store.fallback_key(prev, &self.rows) {
                    new_cursor = self.rows.iter().position(|r| r.key() == key);
                }
            }
        }
        self.cursor = new_cursor.unwrap_or_else(|| self.cursor.min(self.rows.len() - 1));
        let next_key = self.rows.get(self.cursor).map(|r| r.key().to_string());
        if next_key != self.cursor_key {
            self.clear_detail_selection();
        }
        self.cursor_key = next_key;
        self.ensure_cursor_visible();
    }

    pub fn ensure_cursor_visible(&mut self) {
        let h = self.list_view_h.max(1);
        if self.cursor < self.list_scroll {
            self.list_scroll = self.cursor;
        } else if self.cursor >= self.list_scroll + h {
            self.list_scroll = self.cursor + 1 - h;
        }
        let max_scroll = self.rows.len().saturating_sub(h);
        if self.list_scroll > max_scroll {
            self.list_scroll = max_scroll;
        }
    }

    pub fn move_cursor_to(&mut self, idx: usize) {
        if self.rows.is_empty() {
            return;
        }
        let next = idx.min(self.rows.len() - 1);
        let next_key = self.rows.get(next).map(|r| r.key().to_string());
        if next != self.cursor || next_key != self.cursor_key {
            self.clear_detail_selection();
        }
        self.cursor = next;
        self.cursor_key = next_key;
        self.ensure_cursor_visible();
    }

    pub fn move_cursor_by(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let next = (self.cursor as isize + delta).max(0) as usize;
        self.move_cursor_to(next.min(self.rows.len() - 1));
    }

    fn toggle_collapse_dir(&mut self, dir: &str) {
        if self.store.filter_active() {
            self.show_toast("过滤/仅改动/仅看目录模式下自动展开", theme::MUTED);
            return;
        }
        self.store.toggle_collapse(dir);
        self.rebuild_rows();
    }

    fn toggle_collapse_current(&mut self) {
        let Some(row) = self.current_row() else { return };
        match row {
            ListRow::Dir { dir, .. } => self.toggle_collapse_dir(&dir),
            ListRow::Repo { repo, .. } => {
                if let Some(parent) = RepoStore::parent_dir_of_path(&repo.path) {
                    self.toggle_collapse_dir(&parent);
                }
            }
        }
    }

    fn collapse_or_parent(&mut self) {
        let Some(row) = self.current_row() else { return };
        match &row {
            ListRow::Dir { dir, collapsed, .. } => {
                if !*collapsed {
                    self.toggle_collapse_dir(&dir.clone());
                } else if let Some(parent) = RepoStore::parent_dir_of_path(dir) {
                    self.move_to_dir(&parent);
                }
            }
            ListRow::Repo { repo, .. } => {
                if let Some(parent) = RepoStore::parent_dir_of_path(&repo.path) {
                    self.move_to_dir(&parent);
                }
            }
        }
    }

    fn move_to_dir(&mut self, dir: &str) {
        let key = format!("dir:{}", dir);
        if let Some(pos) = self.rows.iter().position(|r| r.key() == key) {
            self.move_cursor_to(pos);
        }
    }

    fn expand_or_enter(&mut self) {
        let Some(row) = self.current_row() else { return };
        match row {
            ListRow::Dir { dir, collapsed, .. } => {
                if collapsed {
                    self.toggle_collapse_dir(&dir);
                } else if self
                    .rows
                    .get(self.cursor + 1)
                    .map(|r| r.depth() > 0)
                    .unwrap_or(false)
                {
                    self.move_cursor_by(1);
                }
            }
            ListRow::Repo { .. } => {}
        }
    }

    fn toggle_selection_current(&mut self) {
        let Some(row) = self.current_row() else { return };
        match row {
            ListRow::Repo { repo, .. } => {
                self.store.toggle_select(&repo.abs_path);
            }
            ListRow::Dir { repos, .. } => {
                self.store.toggle_group(&repos);
            }
        }
        self.rebuild_rows();
    }

    fn clear_filter_or_selection(&mut self) {
        if self.store.dir_scope.is_some() {
            self.store.dir_scope = None;
            self.rebuild_rows();
            self.show_toast("已清除仅看目录", theme::MUTED);
        } else if self.store.has_filter() {
            self.store.set_filter("");
            self.rebuild_rows();
            self.show_toast("已清除过滤", theme::MUTED);
        } else if !self.store.selection.is_empty() {
            self.store.clear_selection();
            self.rebuild_rows();
            self.show_toast("已清空选择", theme::MUTED);
        }
    }

    fn cycle_sort(&mut self) {
        let sort = self.store.cycle_sort();
        self.rebuild_rows();
        self.set_status(&format!("排序：{}", sort.label()), theme::ACCENT);
    }

    fn toggle_sort_dir(&mut self) {
        let sort = self.store.toggle_sort_dir();
        self.rebuild_rows();
        self.set_status(&format!("排序：{}", sort.label()), theme::ACCENT);
    }

    fn toggle_dirty_only(&mut self) {
        let on = self.store.toggle_dirty_only();
        self.rebuild_rows();
        self.show_toast(
            if on { "仅显示有改动/错误的仓库" } else { "已显示全部仓库" },
            theme::ACCENT,
        );
    }

    fn toggle_collapse_all(&mut self) {
        if self.store.filter_active() {
            self.show_toast("过滤/仅改动/仅看目录模式下自动展开", theme::MUTED);
            return;
        }
        if self.store.collapsed_count() > 0 {
            self.store.expand_all();
            self.rebuild_rows();
            self.set_status("已全部展开", theme::MUTED);
        } else {
            self.store.collapse_all();
            self.rebuild_rows();
            self.set_status("已全部折叠", theme::MUTED);
        }
    }

    pub fn toolbar_buttons_list(&self) -> Vec<(String, String, bool, bool)> {
        let mut list = vec![
            ("filter".to_string(), "过滤 /".to_string(), false, false),
            (
                "sort".to_string(),
                format!("排序 {} ▾", self.store.sort.label()),
                self.menu.as_ref().map(|m| m.kind == MenuKind::Sort).unwrap_or(false),
                false,
            ),
            (
                "dirty".to_string(),
                "仅改动 D".to_string(),
                self.store.dirty_only,
                false,
            ),
            ("select_all".to_string(), "全选 a".to_string(), false, false),
            (
                "clear".to_string(),
                if self.store.has_filter() || self.store.dir_scope.is_some() {
                    "清过滤 Esc".to_string()
                } else if !self.store.selection.is_empty() {
                    "清选择 Esc".to_string()
                } else {
                    "清除 Esc".to_string()
                },
                false,
                false,
            ),
            ("refresh".to_string(), "刷新 r".to_string(), false, false),
            ("rescan".to_string(), "重扫 f".to_string(), false, false),
            ("open_dir".to_string(), "打开 o".to_string(), false, false),
            (
                "fold_all".to_string(),
                if self.store.collapsed_count() > 0 {
                    "全展开 X".to_string()
                } else {
                    "全折叠 Z".to_string()
                },
                false,
                false,
            ),
            ("diff".to_string(), "Diff d".to_string(), false, false),
            ("batch".to_string(), "批量 Enter".to_string(), false, false),
            ("settings".to_string(), "设置 ,".to_string(), false, false),
            ("help".to_string(), "帮助 ?".to_string(), false, false),
        ];
        list.retain(|_| true);
        list
    }

    pub fn dispatch_toolbar(&mut self, key: &str) {
        if self.busy {
            return;
        }
        match key {
            "filter" => self.open_filter_input(),
            "sort" => self.open_sort_popup(),
            "dirty" => self.toggle_dirty_only(),
            "select_all" => {
                self.store.select_all();
                self.rebuild_rows();
                let n = self.store.selection.len();
                self.set_status(&format!("已全选 {} 个可见仓库", n), theme::ACCENT);
            }
            "clear" => self.clear_filter_or_selection(),
            "refresh" => self.refresh_current_row(),
            "rescan" => self.start_load(true),
            "open_dir" => self.open_root_input(),
            "fold_all" => self.toggle_collapse_all(),
            "diff" => self.enter_diff(None),
            "batch" => self.open_batch_menu(),
            "settings" => self.open_settings(),
            "help" => self.open_help(),
            "quit" => self.quit = true,
            "sort_dir" => self.toggle_sort_dir(),
            _ => {}
        }
    }

    // ---------- 设置 ----------

    pub fn open_settings(&mut self) {
        if self.busy {
            return;
        }
        self.mode = Mode::Settings;
        self.input = None;
        self.menu = None;
        self.picker = None;
        self.hover = None;
        self.toast = None;
        self.settings.selected = 0;
        self.settings.scroll = 0;
        self.clear_detail_selection();
    }

    fn close_settings(&mut self) {
        self.mode = Mode::List;
        self.hover = None;
        self.maybe_load_cursor_remote();
    }

    pub fn setting_value(&self, field: SettingField) -> String {
        match field {
            SettingField::AcpCommand => self.config.acp_command.clone(),
            SettingField::AcpTimeout => self.config.acp_timeout.to_string(),
            SettingField::AcpModel => {
                if self.config.acp_model.trim().is_empty() {
                    "Agent 默认".to_string()
                } else {
                    self.config.acp_model.clone()
                }
            }
            SettingField::Concurrency => self.config.concurrency.to_string(),
            SettingField::DefaultSort => self.config.default_sort.label().to_string(),
            SettingField::DefaultSortDesc => {
                if self.config.default_sort_desc {
                    "降序 ↓".to_string()
                } else {
                    "升序 ↑".to_string()
                }
            }
            SettingField::DefaultDirtyOnly => {
                if self.config.default_dirty_only { "开".to_string() } else { "关".to_string() }
            }
            SettingField::AutoRemote => {
                if self.config.auto_remote { "开".to_string() } else { "关".to_string() }
            }
        }
    }

    pub fn setting_hint(&self, field: SettingField) -> String {
        let env_override = match field {
            SettingField::AcpCommand => std::env::var("RGM_ACP_COMMAND").ok().filter(|s| !s.trim().is_empty()).map(|_| "RGM_ACP_COMMAND"),
            SettingField::AcpTimeout => std::env::var("RGM_ACP_TIMEOUT").ok().filter(|s| !s.trim().is_empty()).map(|_| "RGM_ACP_TIMEOUT"),
            SettingField::Concurrency => std::env::var("RGM_CONCURRENCY").ok().filter(|s| !s.trim().is_empty()).map(|_| "RGM_CONCURRENCY"),
            _ => None,
        };
        let base = match field {
            SettingField::AcpModel => "Enter 获取并选择模型",
            SettingField::DefaultSort => "Enter 切换字段",
            SettingField::DefaultSortDesc => "Enter 切换方向",
            SettingField::DefaultDirtyOnly | SettingField::AutoRemote => "Enter 切换开关",
            _ => "Enter 编辑",
        };
        match env_override {
            Some(var) => format!("{} · 环境变量 {} 覆盖", base, var),
            None => base.to_string(),
        }
    }

    fn open_setting_input(&mut self, field: SettingField) {
        let value = match field {
            SettingField::AcpCommand => self.config.acp_command.clone(),
            SettingField::AcpTimeout => self.config.acp_timeout.to_string(),
            SettingField::AcpModel => self.config.acp_model.clone(),
            SettingField::Concurrency => self.config.concurrency.to_string(),
            _ => String::new(),
        };
        let placeholder = match field {
            SettingField::AcpCommand => "如 opencode acp 或 my-agent --acp",
            SettingField::AcpTimeout => "5 - 600，默认 90",
            SettingField::AcpModel => "留空使用 Agent 默认，或输入模型 ID",
            SettingField::Concurrency => "1 - 32，默认 8",
            _ => "",
        };
        self.input = Some(InputState {
            purpose: InputPurpose::SettingText { field },
            label: field.label().to_string(),
            placeholder: placeholder.to_string(),
            value: value.clone(),
            cursor: value.chars().count(),
            error: None,
            validate: None,
        });
        self.toast = None;
        self.hover = None;
    }

    fn persist_config(&mut self, msg: &str) {
        match self.config.save() {
            Ok(()) => self.show_toast(msg, theme::GREEN),
            Err(e) => self.show_toast(&format!("保存设置失败：{}", e), theme::RED),
        }
    }

    fn activate_setting_row(&mut self) {
        let Some(&field) = SettingField::ALL.get(self.settings.selected) else {
            return;
        };
        match field {
            SettingField::AcpModel => self.open_model_picker(),
            SettingField::DefaultSort => {
                let idx = SortField::ALL
                    .iter()
                    .position(|f| *f == self.config.default_sort)
                    .unwrap_or(0);
                let next = SortField::ALL[(idx + 1) % SortField::ALL.len()];
                self.config.default_sort = next;
                self.store.set_sort(next, Some(self.config.default_sort_desc));
                self.rebuild_rows();
                self.persist_config(&format!("默认排序：{}", next.label()));
            }
            SettingField::DefaultSortDesc => {
                self.config.default_sort_desc = !self.config.default_sort_desc;
                self.store.set_sort(self.store.sort.field, Some(self.config.default_sort_desc));
                self.rebuild_rows();
                let msg = format!(
                    "默认排序方向：{}",
                    if self.config.default_sort_desc { "降序 ↓" } else { "升序 ↑" }
                );
                self.persist_config(&msg);
            }
            SettingField::DefaultDirtyOnly => {
                self.config.default_dirty_only = !self.config.default_dirty_only;
                self.store.dirty_only = self.config.default_dirty_only;
                self.rebuild_rows();
                let msg = format!(
                    "启动仅看改动：{}",
                    if self.config.default_dirty_only { "开" } else { "关" }
                );
                self.persist_config(&msg);
            }
            SettingField::AutoRemote => {
                self.config.auto_remote = !self.config.auto_remote;
                let msg = format!(
                    "自动获取远端：{}",
                    if self.config.auto_remote { "开" } else { "关" }
                );
                self.persist_config(&msg);
            }
            _ => self.open_setting_input(field),
        }
    }

    fn settings_move(&mut self, delta: isize) {
        let len = SettingField::ALL.len() as isize;
        let next = (self.settings.selected as isize + delta).clamp(0, len - 1) as usize;
        self.settings.selected = next;
        self.ensure_settings_visible();
    }

    fn settings_edge(&mut self, last: bool) {
        self.settings.selected = if last {
            SettingField::ALL.len().saturating_sub(1)
        } else {
            0
        };
        self.ensure_settings_visible();
    }

    fn ensure_settings_visible(&mut self) {
        let h = self.settings.view_h.max(1);
        if self.settings.selected < self.settings.scroll {
            self.settings.scroll = self.settings.selected;
        } else if self.settings.selected >= self.settings.scroll + h {
            self.settings.scroll = self.settings.selected + 1 - h;
        }
        let max_scroll = SettingField::ALL.len().saturating_sub(h);
        if self.settings.scroll > max_scroll {
            self.settings.scroll = max_scroll;
        }
        self.settings.max_scroll = max_scroll;
    }

    fn handle_settings_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.close_settings(),
            KeyCode::Up | KeyCode::Char('k') => self.settings_move(-1),
            KeyCode::Down | KeyCode::Char('j') => self.settings_move(1),
            KeyCode::PageUp => self.settings_move(-5),
            KeyCode::PageDown => self.settings_move(5),
            KeyCode::Home | KeyCode::Char('g') => self.settings_edge(false),
            KeyCode::End | KeyCode::Char('G') => self.settings_edge(true),
            KeyCode::Enter | KeyCode::Char('\n') | KeyCode::Char(' ') => {
                self.activate_setting_row();
            }
            KeyCode::Char('r') => self.open_model_picker(),
            _ => {}
        }
    }

    fn open_model_picker(&mut self) {
        self.picker_seq += 1;
        let seq = self.picker_seq;
        self.picker = Some(PickerState {
            kind: PickerKind::Model,
            title: "选择 AI 模型".to_string(),
            summary: "正在连接 Agent 获取模型列表…".to_string(),
            items: Vec::new(),
            selected: 0,
            scroll: 0,
            loading: true,
            loading_more: false,
            error: None,
            empty_text: "正在连接 Agent…".to_string(),
            has_more: false,
            action: ActionId::Status,
            targets: Vec::new(),
            primary_path: self.root.clone(),
            origin_batch: false,
            skip_unavailable: false,
            seq,
            buttons: vec![
                PickerButton { id: "refresh".into(), label: "刷新 r".into(), danger: false },
                PickerButton { id: "manual".into(), label: "手动输入 i".into(), danger: false },
                PickerButton { id: "cancel".into(), label: "取消 Esc".into(), danger: true },
            ],
            box_rect: Rect::default(),
            list_height: 10,
            scroll_max: 0,
        });
        self.mode = Mode::Settings;
        self.hover = None;
        let tx = self.tx.clone();
        let command = self.config.effective_acp_command();
        let timeout = self.config.effective_acp_timeout();
        let cwd = PathBuf::from(&self.root);
        std::thread::spawn(move || {
            let result = acp::fetch_models(&cwd, &command, timeout);
            let _ = tx.send(AppEvent::Models { seq, result });
        });
    }

    fn open_filter_input(&mut self) {
        self.input = Some(InputState {
            purpose: InputPurpose::Filter,
            label: "过滤".to_string(),
            placeholder: "多词 AND · -词排除 · @dirty/@behind/@selected 等".to_string(),
            value: self.store.filter.clone(),
            cursor: self.store.filter.chars().count(),
            error: None,
            validate: None,
        });
        self.toast = None;
        self.hover = None;
    }

    fn open_root_input(&mut self) {
        self.input = Some(InputState {
            purpose: InputPurpose::OpenRoot,
            label: "打开目录".to_string(),
            placeholder: "输入目录路径（相对当前根目录，支持 ~/，Tab 补全，Ctrl+U 清空）".to_string(),
            value: self.root.clone(),
            cursor: self.root.chars().count(),
            error: None,
            validate: None,
        });
        self.toast = None;
        self.hover = None;
    }

    fn complete_root_input(&mut self) {
        let Some(input) = self.input.as_ref() else { return };
        let cur = input.value.clone();
        let root = self.root.clone();
        if let Some(done) = complete_dir_input(&root, &cur) {
            if done != cur {
                let n = done.chars().count();
                if let Some(input) = self.input.as_mut() {
                    input.value = done;
                    input.cursor = n;
                    input.error = None;
                }
            }
        }
    }

    fn switch_root(&mut self, new_root: String) {
        self.root = new_root.clone();
        self.store.root = new_root.clone();
        self.store.opts = self.opts.clone();
        self.store.filter.clear();
        self.store.dir_scope = None;
        self.store.dirty_only = false;
        self.store.selection.clear();
        self.store.pending_remote.clear();
        self.pending_remote.clear();
        self.mode = Mode::List;
        self.menu = None;
        self.picker = None;
        self.diff = None;
        self.result = None;
        self.confirm = None;
        self.batch.selected = 0;
        self.batch.scroll = 0;
        self.detail_files.clear();
        self.detail_repo_abs = None;
        self.detail_repo_loaded_for = None;
        self.clear_detail_selection();
        self.hover = None;
        self.toast = None;
        self.scroll_drag = None;
        self.diff_seq += 1;
        self.picker_seq += 1;
        self.start_load(true);
        self.show_toast(&format!("已打开目录：{}", new_root), theme::ACCENT);
    }

    fn open_prompt(
        &mut self,
        action_id: ActionId,
        targets: Vec<RepoInfo>,
        skip_unavailable: bool,
        return_mode: Mode,
    ) {
        let Some(def) = find_action(action_id) else { return };
        let Some(spec) = def.prompt else { return };
        self.input = Some(InputState {
            purpose: InputPurpose::Prompt {
                action: action_id,
                targets,
                skip_unavailable,
                return_mode,
            },
            label: spec.label.to_string(),
            placeholder: spec.placeholder.to_string(),
            value: String::new(),
            cursor: 0,
            error: None,
            validate: Some(spec.validate),
        });
        self.toast = None;
        self.hover = None;
    }

    fn submit_input(&mut self) {
        let Some(input) = self.input.clone() else { return };
        match &input.purpose {
            InputPurpose::OpenRoot => {
                let raw = input.value.trim().to_string();
                match resolve_dir_input(&self.root, &raw) {
                    Err(e) => {
                        self.set_input_error(&format!("{}（Esc 取消）", e));
                        return;
                    }
                    Ok(path) => {
                        let new_root = path.to_string_lossy().into_owned();
                        self.input = None;
                        if new_root == self.root {
                            self.show_toast("已在该目录", theme::MUTED);
                            return;
                        }
                        self.switch_root(new_root);
                    }
                }
            }
            InputPurpose::Filter => {
                self.input = None;
                self.store.set_filter(&input.value);
                self.rebuild_rows();
                let n = self.rows.iter().filter(|r| matches!(r, ListRow::Repo { .. })).count();
                if input.value.trim().is_empty() {
                    self.set_status("已清除过滤", theme::MUTED);
                } else {
                    self.set_status(&format!("过滤: {} → {} 个仓库", input.value.trim(), n), theme::ACCENT);
                }
            }
            InputPurpose::Prompt {
                action,
                targets,
                skip_unavailable,
                return_mode,
            } => {
                let action = *action;
                let targets = targets.clone();
                let skip = *skip_unavailable;
                let return_mode = *return_mode;
                let raw = input.value.trim().to_string();
                let arg = if action == ActionId::ResetHard && raw.is_empty() {
                    "HEAD".to_string()
                } else {
                    raw.clone()
                };
                if raw.is_empty() && action != ActionId::ResetHard {
                    self.set_input_error("请输入内容（Esc 取消）");
                    return;
                }
                if let Some(validate) = input.validate {
                    if let Some(err) = validate(&raw) {
                        self.set_input_error(&format!("{}（Esc 取消）", err));
                        return;
                    }
                }
                if let Some(err) = validate_action_arg(action, &arg) {
                    self.set_input_error(&format!("{}（Esc 取消）", err));
                    return;
                }
                self.input = None;
                if let Some(def) = find_action(action) {
                    if def.destructive {
                        self.open_confirm(action, arg, targets, skip);
                    } else {
                        self.mode = return_mode;
                        self.execute_batch(action, &arg, targets, skip);
                    }
                }
            }
            InputPurpose::SettingText { field } => {
                let field = *field;
                let raw = input.value.trim().to_string();
                match field {
                    SettingField::AcpCommand => {
                        if raw.is_empty() {
                            self.set_input_error("ACP 命令不能为空（Esc 取消）");
                            return;
                        }
                        self.config.acp_command = raw;
                    }
                    SettingField::AcpTimeout => {
                        let Ok(n) = raw.parse::<u64>() else {
                            self.set_input_error("请输入 5 - 600 之间的整数（Esc 取消）");
                            return;
                        };
                        if !(5..=600).contains(&n) {
                            self.set_input_error("超时范围应为 5 - 600 秒（Esc 取消）");
                            return;
                        }
                        self.config.acp_timeout = n;
                    }
                    SettingField::AcpModel => {
                        self.config.acp_model = raw;
                    }
                    SettingField::Concurrency => {
                        let Ok(n) = raw.parse::<usize>() else {
                            self.set_input_error("请输入 1 - 32 之间的整数（Esc 取消）");
                            return;
                        };
                        if !(1..=32).contains(&n) {
                            self.set_input_error("并发数范围应为 1 - 32（Esc 取消）");
                            return;
                        }
                        self.config.concurrency = n;
                        self.concurrency = self.config.effective_concurrency();
                    }
                    _ => {}
                }
                self.input = None;
                self.persist_config("设置已保存");
            }
        }
    }

    fn set_input_error(&mut self, err: &str) {
        if let Some(input) = self.input.as_mut() {
            input.error = Some(err.to_string());
        }
        self.set_status(err, theme::RED);
    }

    fn cancel_input(&mut self) {
        let Some(input) = self.input.take() else { return };
        match input.purpose {
            InputPurpose::OpenRoot => {
                self.show_toast("已取消", theme::MUTED);
            }
            InputPurpose::Filter => {
                self.store.set_filter("");
                self.rebuild_rows();
                self.set_status("已清除过滤", theme::MUTED);
            }
            InputPurpose::Prompt { return_mode, .. } => {
                self.mode = return_mode;
                self.show_toast("已取消", theme::MUTED);
            }
            InputPurpose::SettingText { .. } => {
                self.show_toast("已取消", theme::MUTED);
            }
        }
    }

    fn open_sort_popup(&mut self) {
        let mut entries = Vec::new();
        let fields = SortField::ALL;
        for (i, field) in fields.iter().enumerate() {
            let active = *field == self.store.sort.field;
            entries.push(MenuEntry::item(
                &format!("{}. {}", i + 1, field.label()),
                if active { "当前字段" } else { "" },
                MenuAction::SortField(*field),
                true,
                false,
                active,
            ));
        }
        entries.push(MenuEntry::item(
            "7. 升序 ↑",
            if !self.store.sort.desc { "当前" } else { "" },
            MenuAction::SortDir(false),
            true,
            false,
            !self.store.sort.desc,
        ));
        entries.push(MenuEntry::item(
            "8. 降序 ↓",
            if self.store.sort.desc { "当前" } else { "" },
            MenuAction::SortDir(true),
            true,
            false,
            self.store.sort.desc,
        ));
        let selected = fields
            .iter()
            .position(|f| *f == self.store.sort.field)
            .unwrap_or(0);
        let x = self.sort_button_x;
        self.menu = Some(MenuState {
            kind: MenuKind::Sort,
            title: "排序方式".to_string(),
            summary: String::new(),
            entries,
            selected,
            scroll: 0,
            x,
            y: 2,
            box_rect: Rect::default(),
            visible_rows: 8,
            ctx: None,
            pointer_x: x,
            pointer_y: 2,
        });
    }

    fn open_overflow_popup(&mut self) {
        let hidden = self.toolbar_hidden.clone();
        if hidden.is_empty() {
            return;
        }
        let prefix = self.toolbar_hidden_prefix.clone();
        let title = match prefix.as_str() {
            "diff" => "Diff 操作",
            "result" => "结果操作",
            "help" => "帮助操作",
            _ => "更多操作",
        };
        let entries: Vec<MenuEntry> = hidden
            .iter()
            .map(|(key, label)| {
                let full = if prefix == "toolbar" {
                    format!("toolbar:{}", key)
                } else {
                    format!("{}:{}", prefix, key)
                };
                MenuEntry::item(
                    label,
                    "",
                    MenuAction::Toolbar(full),
                    true,
                    key == "quit",
                    false,
                )
            })
            .collect();
        let x = self.more_button_x;
        self.menu = Some(MenuState {
            kind: MenuKind::Overflow,
            title: title.to_string(),
            summary: String::new(),
            entries,
            selected: 0,
            scroll: 0,
            x,
            y: 2,
            box_rect: Rect::default(),
            visible_rows: 8,
            ctx: None,
            pointer_x: x,
            pointer_y: 2,
        });
    }

    fn menu_move(&mut self, delta: isize) {
        let Some(menu) = self.menu.as_mut() else { return };
        let selectable: Vec<usize> = menu
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.is_selectable())
            .map(|(i, _)| i)
            .collect();
        if selectable.is_empty() {
            return;
        }
        let cur_pos = selectable
            .iter()
            .position(|i| *i == menu.selected)
            .unwrap_or(0) as isize;
        let next = (cur_pos + delta).clamp(0, selectable.len() as isize - 1) as usize;
        menu.selected = selectable[next];
        let visible = menu.visible_rows.max(1);
        if menu.selected < menu.scroll {
            menu.scroll = menu.selected;
        } else if menu.selected >= menu.scroll + visible {
            menu.scroll = menu.selected + 1 - visible;
        }
    }

    fn menu_edge(&mut self, last: bool) {
        let Some(menu) = self.menu.as_mut() else { return };
        let selectable: Vec<usize> = menu
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.is_selectable())
            .map(|(i, _)| i)
            .collect();
        if let Some(i) = if last { selectable.last() } else { selectable.first() } {
            menu.selected = *i;
            let visible = menu.visible_rows.max(1);
            if menu.selected < menu.scroll {
                menu.scroll = menu.selected;
            } else if menu.selected >= menu.scroll + visible {
                menu.scroll = menu.selected + 1 - visible;
            }
        }
    }

    fn menu_confirm(&mut self) {
        let Some(menu) = self.menu.as_ref() else { return };
        let Some(entry) = menu.entries.get(menu.selected).cloned() else { return };
        if !entry.enabled || !matches!(entry.kind, EntryKind::Item) {
            return;
        }
        let action = entry.action.clone();
        let kind = menu.kind;
        let ctx = menu.ctx.clone();
        if kind == MenuKind::Context {
            // 右键菜单执行后关闭
            self.menu = None;
        } else {
            self.menu = None;
        }
        self.execute_menu_action(action, ctx);
    }

    fn execute_menu_action(&mut self, action: MenuAction, ctx: Option<ContextTarget>) {
        match action {
            MenuAction::None => {}
            MenuAction::PaneCopySelection(pane) => {
                self.copy_pane_selection(pane);
            }
            MenuAction::PaneCopyAll(pane) => {
                self.copy_pane_all(pane);
            }
            MenuAction::PaneSelectAll(pane) => {
                self.select_all_pane(pane);
            }
            MenuAction::PaneClearSelection(pane) => {
                self.clear_pane_selection(pane);
            }
            MenuAction::Toolbar(key) => {
                if let Some(rest) = key.strip_prefix("diff:") {
                    self.dispatch_diff_button(rest);
                } else if let Some(rest) = key.strip_prefix("result:") {
                    self.dispatch_result_button(rest);
                } else if let Some(rest) = key.strip_prefix("help:") {
                    self.dispatch_help_button(rest);
                } else if let Some(rest) = key.strip_prefix("toolbar:") {
                    self.dispatch_toolbar(rest);
                } else {
                    self.dispatch_toolbar(&key);
                }
            }
            MenuAction::SortField(field) => {
                self.store.set_sort(field, None);
                self.rebuild_rows();
                self.set_status(&format!("排序：{}", self.store.sort.label()), theme::ACCENT);
            }
            MenuAction::SortDir(desc) => {
                self.store.set_sort(self.store.sort.field, Some(desc));
                self.rebuild_rows();
                self.set_status(&format!("排序：{}", self.store.sort.label()), theme::ACCENT);
            }
            MenuAction::ContextGit(action_id) => {
                if let Some(ctx) = ctx {
                    let targets = ctx.targets();
                    self.execute_action_flow(action_id, targets, true);
                }
            }
            MenuAction::ContextOpenDiff => {
                if let Some(ctx) = ctx {
                    match ctx {
                        ContextTarget::Repo { targets, .. } => {
                            if let Some(repo) = targets
                                .iter()
                                .find(|r| !r.changes.is_empty())
                                .cloned()
                            {
                                self.enter_diff_for(&repo.abs_path, None);
                            } else if let Some(repo) = targets.first() {
                                self.enter_diff_for(&repo.abs_path, None);
                            }
                        }
                        ContextTarget::Dir { repos, .. } => {
                            if let Some(repo) = repos.iter().find(|r| !r.changes.is_empty()).cloned() {
                                self.enter_diff_for(&repo.abs_path, None);
                            } else if let Some(repo) = repos.first() {
                                self.enter_diff_for(&repo.abs_path, None);
                            }
                        }
                        _ => {}
                    }
                }
            }
            MenuAction::ContextRefresh => {
                if let Some(ctx) = ctx {
                    self.refresh_targets(ctx.targets());
                }
            }
            MenuAction::ContextCopyRel => {
                if let Some(ctx) = ctx {
                    let text = match &ctx {
                        ContextTarget::Repo { targets, .. } => targets
                            .iter()
                            .map(|r| r.path.clone())
                            .collect::<Vec<_>>()
                            .join("\n"),
                        ContextTarget::Dir { dir, .. } => dir.clone(),
                        ContextTarget::File { file, .. } => file.path.clone(),
                    };
                    self.copy_with_toast(&text, "相对路径");
                }
            }
            MenuAction::ContextCopyAbs => {
                if let Some(ctx) = ctx {
                    let text = match &ctx {
                        ContextTarget::Repo { targets, .. } => targets
                            .iter()
                            .map(|r| r.abs_path.clone())
                            .collect::<Vec<_>>()
                            .join("\n"),
                        ContextTarget::Dir { dir, .. } => format!("{}/{}", self.root, dir),
                        ContextTarget::File { repo_abs, file, .. } => {
                            format!("{}/{}", repo_abs, file.path)
                        }
                    };
                    self.copy_with_toast(&text, "绝对路径");
                }
            }
            MenuAction::ContextCopyRemote => {
                if let Some(ctx) = ctx {
                    let targets = ctx.targets();
                    let urls: Vec<String> = targets
                        .iter()
                        .filter_map(|r| {
                            let r2 = crate::actions::has_remote(r);
                            if r.remote_loaded && r2 {
                                Some(r.remote.clone())
                            } else {
                                None
                            }
                        })
                        .collect();
                    if urls.is_empty() {
                        self.show_toast("没有可复制的远端地址", theme::MUTED);
                    } else {
                        self.copy_with_toast(&urls.join("\n"), "远端地址");
                    }
                }
            }
            MenuAction::DirToggleCollapse(dir) => {
                self.toggle_collapse_dir(&dir);
            }
            MenuAction::DirOnly(dir) => {
                self.store.dir_scope = Some(dir.clone());
                self.rebuild_rows();
                self.show_toast(&format!("仅看目录：{}", dir), theme::ACCENT);
            }
            MenuAction::DirSelect { dir, select } => {
                let repos: Vec<RepoInfo> = self
                    .store
                    .repos
                    .iter()
                    .filter(|r| r.path == dir || r.path.starts_with(&format!("{}/", dir)))
                    .cloned()
                    .collect();
                for repo in repos {
                    if select {
                        self.store.selection.insert(repo.abs_path);
                    } else {
                        self.store.selection.remove(&repo.abs_path);
                    }
                }
                self.rebuild_rows();
                self.set_status(
                    if select { "已全选目录下仓库" } else { "已取消选择目录" },
                    theme::ACCENT,
                );
            }
            MenuAction::DirCopy { dir, abs } => {
                let text = if abs {
                    format!("{}/{}", self.root, dir)
                } else {
                    dir.clone()
                };
                self.copy_with_toast(&text, "目录路径");
            }
            MenuAction::FileOpenDiff => {
                if let Some(ContextTarget::File {
                    repo_path,
                    repo_abs,
                    file,
                    from_diff,
                    ..
                }) = ctx
                {
                    let _ = repo_path;
                    if from_diff && self.mode == Mode::Diff {
                        self.select_diff_file_by_path(&file.path);
                    } else {
                        self.enter_diff_for(&repo_abs, Some(&file.path));
                    }
                }
            }
            MenuAction::FileAction(action_id) => {
                if let Some(ContextTarget::File {
                    repo, file, ..
                }) = ctx
                {
                    let Some(def) = find_action(action_id) else { return };
                    if def.destructive {
                        self.open_confirm(action_id, file.path.clone(), vec![repo], false);
                    } else {
                        self.execute_batch(action_id, &file.path, vec![repo], false);
                    }
                }
            }
            MenuAction::FileCopy { abs } => {
                if let Some(ContextTarget::File {
                    repo_abs, file, ..
                }) = ctx
                {
                    let text = if abs {
                        format!("{}/{}", repo_abs, file.path)
                    } else {
                        file.path.clone()
                    };
                    self.copy_with_toast(&text, if abs { "绝对路径" } else { "相对路径" });
                }
            }
            MenuAction::DetailCopySelection => {
                if !self.copy_detail_selection() {
                    self.show_toast("没有可复制的选中文本", theme::MUTED);
                }
            }
            MenuAction::DetailCopyAll => self.copy_detail_all(),
            MenuAction::DetailSelectAll => self.select_all_detail(),
            MenuAction::DetailClearSelection => {
                self.clear_detail_selection();
                self.show_toast("已清除文本选区", theme::MUTED);
            }
        }
    }

    fn copy_with_toast(&mut self, text: &str, label: &str) {
        match copy_text(text) {
            Ok(method) => {
                let msg = format!("已复制{}（{}）", label, method);
                self.show_toast(&msg, theme::GREEN);
            }
            Err(e) => self.show_toast(&format!("复制失败：{}", e), theme::RED),
        }
    }

    // ---------- 详情文本选择与复制 ----------

    pub fn clear_detail_selection(&mut self) {
        self.detail_sel = None;
        self.detail_dragging = false;
        self.detail_drag_moved = false;
        self.detail_pending_click = None;
    }

    pub fn detail_selection_range(&self) -> Option<(usize, usize, usize, usize)> {
        let sel = self.detail_sel?;
        let mut a = (sel.anchor_line, sel.anchor_col);
        let mut b = (sel.focus_line, sel.focus_col);
        if a > b {
            std::mem::swap(&mut a, &mut b);
        }
        if a == b {
            return None;
        }
        Some((a.0, a.1, b.0, b.1))
    }

    pub fn detail_selected_cols(&self, line_idx: usize, width: usize) -> Option<(usize, usize)> {
        let (sl, sc, el, ec) = self.detail_selection_range()?;
        if line_idx < sl || line_idx > el || width == 0 {
            return None;
        }
        let start = if line_idx == sl { sc } else { 0 };
        let end = if line_idx == el { ec + 1 } else { width };
        let start = start.min(width);
        let end = end.min(width);
        if start < end {
            Some((start, end))
        } else {
            None
        }
    }

    pub fn detail_selected_text(&self) -> Option<String> {
        let (sl, sc, el, ec) = self.detail_selection_range()?;
        if self.detail_lines.is_empty() {
            return None;
        }
        let last = el.min(self.detail_lines.len() - 1);
        if sl > last {
            return None;
        }
        let mut out: Vec<String> = Vec::new();
        for i in sl..=last {
            let line = &self.detail_lines[i];
            let start = if i == sl { sc } else { 0 };
            let end = if i == el { ec + 1 } else { usize::MAX };
            let mut col = 0usize;
            let mut piece = String::new();
            for ch in line.chars() {
                let w = UnicodeWidthChar::width(ch).unwrap_or(0);
                if w == 0 {
                    if col > start && col <= end {
                        piece.push(ch);
                    }
                } else if col + w > start && col < end {
                    piece.push(ch);
                }
                col += w;
                if col >= end {
                    break;
                }
            }
            out.push(piece.trim_end().to_string());
        }
        let text = out.join("\n");
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    pub fn detail_all_text(&self) -> String {
        self.detail_lines
            .iter()
            .map(|l| l.trim_end())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn copy_detail_selection(&mut self) -> bool {
        if let Some(text) = self.detail_selected_text() {
            let chars = text.chars().count();
            self.copy_with_toast(&text, &format!("选中文本（{} 字）", chars));
            true
        } else {
            false
        }
    }

    fn copy_detail_all(&mut self) {
        let text = self.detail_all_text();
        if text.trim().is_empty() {
            self.show_toast("没有可复制的详情文本", theme::MUTED);
        } else {
            self.copy_with_toast(&text, "详情文本");
        }
    }

    fn select_all_detail(&mut self) {
        if self.detail_lines.is_empty() {
            return;
        }
        let last_line = self.detail_lines.len() - 1;
        let width = self
            .detail_view
            .map(|r| r.width as usize)
            .unwrap_or(1)
            .max(1);
        self.detail_sel = Some(DetailSelection {
            anchor_line: 0,
            anchor_col: 0,
            focus_line: last_line,
            focus_col: width - 1,
        });
        self.detail_dragging = false;
        self.detail_drag_moved = false;
        self.detail_pending_click = None;
    }

    fn open_detail_text_context(&mut self, x: u16, y: u16) {
        let has_sel = self.detail_selected_text().is_some();
        let has_lines = !self.detail_lines.is_empty();
        let entries = vec![
            MenuEntry::header("详情文本"),
            MenuEntry::item(
                "复制选中文本",
                "Ctrl+C",
                MenuAction::DetailCopySelection,
                has_sel,
                false,
                false,
            ),
            MenuEntry::item(
                "复制全部详情",
                "",
                MenuAction::DetailCopyAll,
                has_lines,
                false,
                false,
            ),
            MenuEntry::item(
                "全选详情文本",
                "",
                MenuAction::DetailSelectAll,
                has_lines,
                false,
                false,
            ),
            MenuEntry::separator(),
            MenuEntry::item(
                "清除选择",
                "Esc",
                MenuAction::DetailClearSelection,
                has_sel,
                false,
                false,
            ),
        ];
        let selected = entries.iter().position(|e| e.is_selectable()).unwrap_or(0);
        self.menu = Some(MenuState {
            kind: MenuKind::Context,
            title: "详情文本".to_string(),
            summary: if has_sel {
                "目标：已选中的详情文本".to_string()
            } else {
                "目标：详情面板".to_string()
            },
            entries,
            selected,
            scroll: 0,
            x,
            y,
            box_rect: Rect::default(),
            visible_rows: 8,
            ctx: None,
            pointer_x: x,
            pointer_y: y,
        });
        self.hover = None;
    }

    fn detail_pos_from_mouse(&self, x: u16, y: u16) -> Option<(usize, usize)> {
        let rect = self.detail_view?;
        if rect.width == 0 || rect.height == 0 || self.detail_lines.is_empty() {
            return None;
        }
        let col = (x.saturating_sub(rect.x) as usize).min(rect.width as usize - 1);
        let line = (y.saturating_sub(rect.y) as usize).min(self.detail_lines.len() - 1);
        Some((line, col))
    }

    fn try_start_detail_drag(&mut self, x: u16, y: u16) -> bool {
        if self.mode != Mode::List || self.busy || self.input.is_some() || self.menu.is_some() || self.picker.is_some() {
            return false;
        }
        let Some(rect) = self.detail_view else { return false };
        if !rect_contains(rect, x, y) || self.detail_lines.is_empty() {
            return false;
        }
        let hit = self.hit_at(x, y);
        if matches!(hit, Some(HitId::DetailCheck(_)) | Some(HitId::DetailAction(_))) {
            return false;
        }
        let Some((line, col)) = self.detail_pos_from_mouse(x, y) else { return false };
        self.detail_pending_click = match hit {
            Some(HitId::DetailFile(_)) => hit,
            _ => None,
        };
        self.detail_sel = Some(DetailSelection {
            anchor_line: line,
            anchor_col: col,
            focus_line: line,
            focus_col: col,
        });
        self.detail_dragging = true;
        self.detail_drag_moved = false;
        self.hover = None;
        true
    }

    fn update_detail_drag(&mut self, x: u16, y: u16) {
        if !self.detail_dragging {
            return;
        }
        let Some((line, col)) = self.detail_pos_from_mouse(x, y) else { return };
        if let Some(sel) = self.detail_sel.as_mut() {
            sel.focus_line = line;
            sel.focus_col = col;
        }
        self.detail_drag_moved = true;
    }

    fn finish_detail_drag(&mut self) {
        if !self.detail_dragging {
            return;
        }
        self.detail_dragging = false;
        self.detail_drag_moved = false;
        let pending = self.detail_pending_click.take();
        if self.detail_selection_range().is_none() {
            self.detail_sel = None;
            if let Some(HitId::DetailFile(idx)) = pending {
                if let Some(ListRow::Repo { repo, .. }) = self.current_row() {
                    if let Some(file) = repo.changes.get(idx) {
                        self.enter_diff_for(&repo.abs_path, Some(&file.path));
                    }
                }
            }
        }
    }

    fn open_batch_menu(&mut self) {
        if self.rows.is_empty() {
            self.show_toast("没有可操作的仓库", theme::MUTED);
            return;
        }
        self.mode = Mode::Batch;
        self.batch.selected = 0;
        self.batch.scroll = 0;
        self.hover = None;
    }

    fn open_help(&mut self) {
        self.mode = Mode::Help;
        self.help_scroll = 0;
        self.help_view_h = 10;
        self.help_sel = None;
        self.pane_drag = None;
        self.hover = None;
    }

    fn open_confirm(&mut self, action: ActionId, arg: String, targets: Vec<RepoInfo>, skip_unavailable: bool) {
        self.confirm = Some(ConfirmState {
            action,
            arg,
            targets,
            skip_unavailable,
        });
        self.mode = Mode::Confirm;
        self.hover = None;
    }

    fn confirm_yes(&mut self) {
        let Some(confirm) = self.confirm.take() else { return };
        self.mode = Mode::List;
        self.execute_batch(confirm.action, &confirm.arg, confirm.targets, confirm.skip_unavailable);
    }

    fn confirm_no(&mut self) {
        self.confirm = None;
        self.mode = Mode::List;
        self.show_toast("已取消", theme::MUTED);
    }

    fn execute_action_flow(&mut self, action_id: ActionId, targets: Vec<RepoInfo>, skip_unavailable: bool) {
        if targets.is_empty() {
            self.show_toast("没有可操作的仓库", theme::MUTED);
            return;
        }
        match action_id {
            ActionId::Checkout => self.open_picker(PickerKind::Branch, action_id, targets, skip_unavailable),
            ActionId::ResetHard => self.open_picker(PickerKind::Commit, action_id, targets, skip_unavailable),
            ActionId::Commit | ActionId::Branch => {
                let return_mode = if self.mode == Mode::Batch { Mode::Batch } else { Mode::List };
                self.open_prompt(action_id, targets, skip_unavailable, return_mode);
            }
            ActionId::Discard | ActionId::Clean => {
                self.open_confirm(action_id, String::new(), targets, skip_unavailable);
            }
            _ => self.execute_batch(action_id, "", targets, skip_unavailable),
        }
    }

    fn trigger_batch_action(&mut self, def: ActionDef) {
        let targets = self.store.targets_for(self.current_row().as_ref());
        if targets.is_empty() {
            self.show_toast("没有可操作的仓库", theme::MUTED);
            return;
        }
        let applicable = targets
            .iter()
            .filter(|r| unavailable_reason(def.id, r).is_none())
            .count();
        if applicable == 0 {
            let reason = unavailable_reason(def.id, &targets[0])
                .unwrap_or_else(|| "无适用仓库".to_string());
            let msg = format!("{} 不可用：{}", def.title, reason);
            self.show_toast(&msg, theme::MUTED);
            return;
        }
        self.execute_action_flow(def.id, targets, true);
    }

    fn execute_batch(&mut self, action_id: ActionId, arg: &str, targets: Vec<RepoInfo>, skip_unavailable: bool) {
        let Some(def) = find_action(action_id) else { return };
        let total = targets.len();
        if total == 0 {
            return;
        }
        let title = if arg.is_empty() {
            def.title.to_string()
        } else {
            format!("{} {}", def.title, arg)
        };
        self.result = Some(ResultState {
            action: action_id,
            title: title.clone(),
            results: Vec::new(),
            total,
            done: 0,
            executing: true,
            scroll: 0,
            view_h: 10,
            max_scroll: 0,
        });
        self.mode = Mode::Result;
        self.busy = true;
        self.result_scroll = 0;
        self.result_sel = None;
        self.result_lines.clear();
        self.result_view = None;
        self.pane_drag = None;
        self.hover = None;
        self.set_status(&format!("正在执行 {}（0/{}）…", def.title, total), theme::YELLOW);
        let tx = self.tx.clone();
        let arg_owned = arg.to_string();
        std::thread::spawn(move || {
            let skip_fn = |repo: &RepoInfo| -> Option<String> {
                if skip_unavailable {
                    unavailable_reason(action_id, repo)
                } else {
                    None
                }
            };
            let progress_tx = tx.clone();
            let progress = move |done: usize, total: usize| {
                let _ = progress_tx.send(AppEvent::BatchProgress { done, total });
            };
            let results = crate::actions::run_batch(
                &targets,
                &def,
                &arg_owned,
                if skip_unavailable { Some(&skip_fn) } else { None },
                Some(&progress),
            );
            let _ = tx.send(AppEvent::BatchDone { results });
        });
    }

    fn spawn_refresh(&mut self, targets: Vec<RepoInfo>, toast: Option<(String, Color)>) {
        if targets.is_empty() {
            return;
        }
        let root = self.root.clone();
        let tx = self.tx.clone();
        let count = targets.len();
        self.pending_refresh += 1;
        if let Some(t) = toast {
            self.refresh_toast = Some(t);
        }
        std::thread::spawn(move || {
            for repo in targets {
                let fresh = read_repo_status(&root, &repo.abs_path);
                let _ = tx.send(AppEvent::RepoRefreshed(fresh));
            }
            let _ = tx.send(AppEvent::RefreshComplete { count });
        });
    }

    fn refresh_targets(&mut self, targets: Vec<RepoInfo>) {
        if targets.is_empty() {
            self.show_toast("没有可刷新的仓库", theme::MUTED);
            return;
        }
        self.set_status(&format!("正在刷新 {} 个仓库…", targets.len()), theme::YELLOW);
        let n = targets.len();
        self.spawn_refresh(
            targets,
            Some((format!("已刷新 {} 个仓库", n), theme::GREEN)),
        );
    }

    fn refresh_current_row(&mut self) {
        let targets = self.store.targets_for(self.current_row().as_ref());
        self.refresh_targets(targets);
    }

    // ---------- 右键菜单 ----------

    fn open_repo_context(&mut self, row_idx: usize, x: u16, y: u16) {
        let Some(ListRow::Repo { repo, .. }) = self.rows.get(row_idx).cloned() else { return };
        let targets = if self.store.selection.len() > 1
            && self.store.selection.contains(&repo.abs_path)
        {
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
            format!("目标：{}", repo.path)
        };
        let ctx = ContextTarget::Repo {
            targets: targets.clone(),
            summary: summary.clone(),
            single: targets.len() == 1,
        };
        let entries = self.build_repo_context_entries(&targets);
        self.open_context_menu(ctx, entries, "仓库操作", x, y);
    }

    fn open_dir_context(&mut self, row_idx: usize, x: u16, y: u16) {
        let Some(ListRow::Dir {
            dir, repos, label, ..
        }) = self.rows.get(row_idx).cloned()
        else {
            return;
        };
        let _ = label;
        self.ensure_remotes_for(&repos);
        let dirty = repos.iter().filter(|r| r.is_dirty_or_error()).count();
        let summary = format!("目录 {}（{} 个仓库，{} 个有改动）", dir, repos.len(), dirty);
        let ctx = ContextTarget::Dir {
            dir: dir.clone(),
            repos: repos.clone(),
            summary: summary.clone(),
        };
        let entries = self.build_dir_context_entries(&dir, &repos);
        self.open_context_menu(ctx, entries, "目录操作", x, y);
    }

    fn open_file_context(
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
            repo_path: repo.path.clone(),
            repo_abs: repo.abs_path.clone(),
            repo: repo.clone(),
            file: file.clone(),
            display_path: display_path.clone(),
            from_diff,
        };
        let entries = self.build_file_context_entries(&file);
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
        let selected = entries
            .iter()
            .position(|e| e.is_selectable())
            .unwrap_or(0);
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
            pointer_x: x,
            pointer_y: y,
        });
        self.hover = None;
    }

    fn ensure_remotes_for(&mut self, targets: &[RepoInfo]) {
        for repo in targets {
            if repo.remote_loaded || self.pending_remote.contains(&repo.abs_path) {
                continue;
            }
            self.pending_remote.insert(repo.abs_path.clone());
            let abs = repo.abs_path.clone();
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let remote = load_remote_for(&abs);
                let _ = tx.send(AppEvent::RemoteLoaded {
                    abs_path: abs,
                    remote,
                });
            });
        }
    }

    fn action_availability(&self, action: ActionId, targets: &[RepoInfo]) -> (bool, String, String) {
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
                &[
                    ActionId::Checkout,
                    ActionId::Branch,
                    ActionId::ResetHard,
                ],
            ),
        ];
        for (group, ids) in groups {
            entries.push(MenuEntry::header(group));
            for id in ids {
                let Some(def) = find_action(*id) else { continue };
                let (enabled, reason, hint) = self.action_availability(*id, targets);
                let label = match id {
                    ActionId::Fetch => "获取 Fetch".to_string(),
                    ActionId::Pull => "拉取 Pull".to_string(),
                    ActionId::Push => "推送 Push".to_string(),
                    ActionId::Status => "查看状态 Status".to_string(),
                    ActionId::Log => "查看最近提交 Log".to_string(),
                    ActionId::AddAll => "暂存全部 Add -A".to_string(),
                    ActionId::UnstageAll => "取消暂存 Unstage".to_string(),
                    ActionId::Commit => "提交… Commit".to_string(),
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
            if collapsed { "展开此目录" } else { "折叠此目录" },
            if filter_active {
                "过滤/仅改动/仅看目录模式下自动展开"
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
            if repos.is_empty() { "目录下没有仓库" } else { "" },
            MenuAction::DirSelect {
                dir: dir.to_string(),
                select: !all_selected,
            },
            !repos.is_empty(),
            false,
            false,
        ));
        entries.push(MenuEntry::item(
            "刷新目录下所有仓库",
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
        let staged = file.xy.chars().next().map(|c| c != '.' && c != '?').unwrap_or(false);
        let unstaged = file.xy.chars().nth(1).map(|c| c != '.' && c != '?').unwrap_or(false);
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
            if untracked || unstaged { "" } else { "已全部暂存" },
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

    fn refresh_context_menu_entries(&mut self) {
        let Some(menu) = self.menu.as_ref() else { return };
        if menu.kind != MenuKind::Context {
            return;
        }
        let Some(ctx) = menu.ctx.clone() else { return };
        let entries = match &ctx {
            ContextTarget::Repo { targets, .. } => {
                let targets: Vec<RepoInfo> = targets
                    .iter()
                    .filter_map(|t| self.store.repos.iter().find(|r| r.abs_path == t.abs_path).cloned())
                    .collect();
                if targets.is_empty() {
                    return;
                }
                let ctx2 = ContextTarget::Repo {
                    targets: targets.clone(),
                    summary: ctx.summary(),
                    single: targets.len() == 1,
                };
                let entries = self.build_repo_context_entries(&targets);
                if let Some(m) = self.menu.as_mut() {
                    m.ctx = Some(ctx2);
                }
                entries
            }
            ContextTarget::Dir { dir, repos, .. } => {
                let fresh: Vec<RepoInfo> = self
                    .store
                    .repos
                    .iter()
                    .filter(|r| r.path == *dir || r.path.starts_with(&format!("{}/", dir)))
                    .cloned()
                    .collect();
                let _ = repos;
                let dirty = fresh.iter().filter(|r| r.is_dirty_or_error()).count();
                let ctx2 = ContextTarget::Dir {
                    dir: dir.clone(),
                    repos: fresh.clone(),
                    summary: format!("目录 {}（{} 个仓库，{} 个有改动）", dir, fresh.len(), dirty),
                };
                let entries = self.build_dir_context_entries(dir, &fresh);
                if let Some(m) = self.menu.as_mut() {
                    m.summary = ctx2.summary();
                    m.ctx = Some(ctx2);
                }
                entries
            }
            ContextTarget::File { .. } => return,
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

    // ---------- Picker ----------

    fn open_picker(&mut self, kind: PickerKind, action: ActionId, targets: Vec<RepoInfo>, skip_unavailable: bool) {
        if kind == PickerKind::Model {
            self.open_model_picker();
            return;
        }
        let Some(primary) = targets.first().cloned() else { return };
        let origin_batch = self.mode == Mode::Batch;
        self.picker_seq += 1;
        let seq = self.picker_seq;
        let title = match kind {
            PickerKind::Branch => "切换分支",
            PickerKind::Commit => "重置到提交",
            PickerKind::Model => "选择 AI 模型",
        };
        let summary = match kind {
            PickerKind::Branch => format!(
                "目标：{} · 正在读取 {} 的分支…",
                picker_target_summary(&targets),
                primary.path
            ),
            PickerKind::Commit => format!(
                "目标：{} · 正在读取 {} 的提交…",
                picker_target_summary(&targets),
                primary.path
            ),
            PickerKind::Model => String::new(),
        };
        let buttons = match kind {
            PickerKind::Branch => vec![
                PickerButton { id: "refresh".into(), label: "刷新 r".into(), danger: false },
                PickerButton { id: "manual".into(), label: "手动输入 i".into(), danger: false },
                PickerButton { id: "cancel".into(), label: "取消 Esc".into(), danger: true },
            ],
            PickerKind::Commit => vec![
                PickerButton { id: "more".into(), label: "加载更多 +".into(), danger: false },
                PickerButton { id: "refresh".into(), label: "刷新 r".into(), danger: false },
                PickerButton { id: "manual".into(), label: "手动输入 i".into(), danger: false },
                PickerButton { id: "cancel".into(), label: "取消 Esc".into(), danger: true },
            ],
            PickerKind::Model => Vec::new(),
        };
        self.picker = Some(PickerState {
            kind,
            title: title.to_string(),
            summary,
            items: Vec::new(),
            selected: 0,
            scroll: 0,
            loading: true,
            loading_more: false,
            error: None,
            empty_text: match kind {
                PickerKind::Branch => "没有本地分支（按 i 手动输入）".to_string(),
                PickerKind::Commit => "没有提交（按 i 手动输入 ref）".to_string(),
                PickerKind::Model => String::new(),
            },
            has_more: false,
            action,
            targets: targets.clone(),
            primary_path: primary.path.clone(),
            origin_batch,
            skip_unavailable,
            seq,
            buttons,
            box_rect: Rect::default(),
            list_height: 10,
            scroll_max: 0,
        });
        self.mode = Mode::Picker;
        self.hover = None;
        let tx = self.tx.clone();
        let repo_abs = primary.abs_path.clone();
        match kind {
            PickerKind::Branch => {
                std::thread::spawn(move || {
                    let result = list_branches(&repo_abs);
                    let _ = tx.send(AppEvent::Branches {
                        seq,
                        repo_abs,
                        result,
                    });
                });
            }
            PickerKind::Commit => {
                let repo_abs2 = repo_abs.clone();
                std::thread::spawn(move || {
                    let result = list_commits(&repo_abs2, 0, 10);
                    let _ = tx.send(AppEvent::Commits {
                        seq,
                        skip: 0,
                        result,
                    });
                });
            }
            PickerKind::Model => {}
        }
    }

    fn picker_move(&mut self, delta: isize) {
        let Some(p) = self.picker.as_mut() else { return };
        if p.items.is_empty() {
            return;
        }
        let mut idx = p.selected as isize;
        let len = p.items.len() as isize;
        loop {
            idx += delta;
            if idx < 0 || idx >= len {
                return;
            }
            if !p.items[idx as usize].disabled {
                p.selected = idx as usize;
                break;
            }
        }
        let h = p.list_height.max(1);
        if p.selected < p.scroll {
            p.scroll = p.selected;
        } else if p.selected >= p.scroll + h {
            p.scroll = p.selected + 1 - h;
        }
    }

    fn picker_edge(&mut self, last: bool) {
        let Some(p) = self.picker.as_mut() else { return };
        let target = if last {
            p.items.iter().rposition(|it| !it.disabled)
        } else {
            p.items.iter().position(|it| !it.disabled)
        };
        if let Some(i) = target {
            p.selected = i;
            let h = p.list_height.max(1);
            if p.selected < p.scroll {
                p.scroll = p.selected;
            } else if p.selected >= p.scroll + h {
                p.scroll = p.selected + 1 - h;
            }
        }
    }

    fn picker_confirm(&mut self) {
        let Some(p) = self.picker.as_ref() else { return };
        let Some(item) = p.items.get(p.selected) else { return };
        if item.disabled {
            return;
        }
        let value = item.value.clone();
        let kind = p.kind;
        let action = p.action;
        let targets = p.targets.clone();
        let skip = p.skip_unavailable;
        match kind {
            PickerKind::Branch => {
                self.picker = None;
                self.mode = Mode::List;
                self.execute_batch(action, &value, targets, skip);
            }
            PickerKind::Commit => {
                self.picker = None;
                self.mode = Mode::List;
                self.open_confirm(action, value, targets, skip);
            }
            PickerKind::Model => {
                self.config.acp_model = value;
                self.picker = None;
                self.mode = Mode::Settings;
                self.persist_config("AI 模型已保存");
            }
        }
    }

    fn picker_cancel(&mut self) {
        let Some(p) = self.picker.take() else { return };
        if p.kind == PickerKind::Model {
            self.mode = Mode::Settings;
            self.show_toast("已取消", theme::MUTED);
            return;
        }
        let title = match p.kind {
            PickerKind::Branch => "已取消切换分支",
            PickerKind::Commit => "已取消重置",
            PickerKind::Model => "已取消",
        };
        self.mode = if p.origin_batch { Mode::Batch } else { Mode::List };
        self.show_toast(title, theme::MUTED);
    }

    fn picker_refresh(&mut self) {
        let Some(p) = self.picker.as_ref() else { return };
        let kind = p.kind;
        if kind == PickerKind::Model {
            self.open_model_picker();
            return;
        }
        let action = p.action;
        let targets = p.targets.clone();
        let skip = p.skip_unavailable;
        let origin_batch = p.origin_batch;
        let _ = origin_batch;
        if self.mode == Mode::Batch {
            // 理论上 picker 覆盖了 mode；保留原 origin
            self.mode = if p.origin_batch { Mode::Batch } else { Mode::List };
        }
        self.open_picker(kind, action, targets, skip);
    }

    fn picker_manual_input(&mut self) {
        let Some(p) = self.picker.take() else { return };
        if p.kind == PickerKind::Model {
            self.mode = Mode::Settings;
            self.open_setting_input(SettingField::AcpModel);
            return;
        }
        let return_mode = if p.origin_batch { Mode::Batch } else { Mode::List };
        self.mode = return_mode;
        self.open_prompt(p.action, p.targets, p.skip_unavailable, return_mode);
    }

    fn picker_load_more(&mut self) {
        let Some(p) = self.picker.as_mut() else { return };
        if p.kind != PickerKind::Commit {
            return;
        }
        if p.loading_more || p.loading {
            return;
        }
        if !p.has_more {
            self.show_toast("没有更多提交了", theme::MUTED);
            return;
        }
        p.loading_more = true;
        p.summary = format!("目标：{} · 正在加载更多提交…", picker_target_summary(&p.targets));
        let seq = p.seq;
        let skip = p.items.len();
        let repo_abs = p.primary_path.clone();
        // 需要 abs 路径
        let abs = self
            .store
            .repos
            .iter()
            .find(|r| r.path == repo_abs)
            .map(|r| r.abs_path.clone())
            .unwrap_or_else(|| format!("{}/{}", self.root, repo_abs));
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = list_commits(&abs, skip, 10);
            let _ = tx.send(AppEvent::Commits { seq, skip, result });
        });
    }

    // ---------- Diff ----------

    fn enter_diff(&mut self, select_file: Option<&str>) {
        let Some(row) = self.current_row() else { return };
        let repo_abs = match row {
            ListRow::Repo { repo, .. } => Some(repo.abs_path.clone()),
            ListRow::Dir { repos, .. } => repos
                .iter()
                .find(|r| r.dirty && !r.changes.is_empty())
                .or_else(|| repos.iter().find(|r| !r.changes.is_empty()))
                .map(|r| r.abs_path.clone()),
        };
        let Some(abs) = repo_abs else {
            self.show_toast("没有可查看的改动", theme::YELLOW);
            return;
        };
        self.enter_diff_for(&abs, select_file);
    }

    fn enter_diff_for(&mut self, repo_abs: &str, select_file: Option<&str>) {
        let fresh = read_repo_status(&self.root, repo_abs);
        // 更新 store 中对应仓库
        if let Some(slot) = self.store.repos.iter_mut().find(|r| r.abs_path == repo_abs) {
            let remote = slot.remote.clone();
            let remote_loaded = slot.remote_loaded;
            *slot = fresh.clone();
            slot.remote = remote;
            slot.remote_loaded = remote_loaded;
        }
        self.rebuild_rows();
        if let Some(err) = &fresh.error {
            self.show_toast(&format!("读取仓库失败：{}", err), theme::RED);
            return;
        }
        if fresh.changes.is_empty() {
            self.show_toast("没有可查看的改动", theme::YELLOW);
            return;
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
            files_view_h: 10,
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

    fn load_selected_diff(&mut self) {
        let Some(diff) = self.diff.as_ref() else { return };
        let Some(file) = diff.files.get(diff.selected).cloned() else { return };
        self.diff_seq += 1;
        let seq = self.diff_seq;
        let repo_abs = diff.repo.abs_path.clone();
        if let Some(d) = self.diff.as_mut() {
            d.seq = seq;
            d.loading = true;
            d.diff = None;
            d.error = None;
            d.scroll = 0;
        }
        self.diff_scroll = 0;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = load_file_diff(&repo_abs, file);
            let _ = tx.send(AppEvent::DiffLoaded { seq, result });
        });
    }

    fn diff_move_file(&mut self, delta: isize) {
        let Some(diff) = self.diff.as_mut() else { return };
        if diff.files.is_empty() {
            return;
        }
        let next = (diff.selected as isize + delta).clamp(0, diff.files.len() as isize - 1) as usize;
        if next == diff.selected {
            return;
        }
        diff.selected = next;
        let h = diff.files_view_h.max(1);
        if diff.selected < diff.file_scroll {
            diff.file_scroll = diff.selected;
        } else if diff.selected >= diff.file_scroll + h {
            diff.file_scroll = diff.selected + 1 - h;
        }
        self.load_selected_diff();
    }

    fn select_diff_file_by_path(&mut self, path: &str) {
        let Some(diff) = self.diff.as_mut() else { return };
        if let Some(pos) = diff.files.iter().position(|f| f.path == path) {
            diff.selected = pos;
            let h = diff.files_view_h.max(1);
            if diff.selected < diff.file_scroll {
                diff.file_scroll = diff.selected;
            } else if diff.selected >= diff.file_scroll + h {
                diff.file_scroll = diff.selected + 1 - h;
            }
            self.load_selected_diff();
        }
    }

    fn diff_scroll_by(&mut self, delta: isize) {
        let Some(diff) = self.diff.as_ref() else { return };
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

    // ---------- 事件处理 ----------

    pub fn tick(&mut self) -> bool {
        let mut changed = false;
        if let Some(toast) = &self.toast {
            if Instant::now() >= toast.expires_at {
                self.toast = None;
                changed = true;
            }
        }
        while let Ok(ev) = self.rx.try_recv() {
            self.handle_app_event(ev);
            changed = true;
        }
        changed
    }

    fn handle_app_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::Load { seq, msg } => {
                if seq != self.load_seq {
                    return;
                }
                match msg {
                LoadMessage::Discovered { total } => {
                    self.load_total = total;
                    self.load_done = 0;
                    self.set_status(&format!("正在加载仓库状态… 0/{}", total), theme::YELLOW);
                }
                LoadMessage::Progress { done, total } => {
                    self.load_done = done;
                    self.load_total = total;
                    self.set_status(&format!("正在加载仓库状态… {}/{}", done, total), theme::YELLOW);
                }
                LoadMessage::Done { repos, .. } => {
                    self.loading = false;
                    self.scanning = false;
                    let n = repos.len();
                    self.store.set_repos(repos);
                    self.prune_commit_selections();
                    self.rebuild_rows();
                    self.set_status(&format!("已加载 {} 个仓库", n), theme::GREEN);
                    self.maybe_load_cursor_remote();
                }
                }
            }
            AppEvent::BatchProgress { done, total } => {
                if let Some(result) = self.result.as_mut() {
                    result.done = done;
                    result.total = total;
                }
                if let Some(result) = self.result.as_ref() {
                    self.set_status(
                        &format!("正在执行 {}（{}/{}）…", result.title, done, total),
                        theme::YELLOW,
                    );
                }
            }
            AppEvent::BatchDone { results } => {
                self.busy = false;
                let action_id = self.result.as_ref().map(|r| r.action).unwrap_or(ActionId::Status);
                let title = self.result.as_ref().map(|r| r.title.clone()).unwrap_or_default();
                let ok = results.iter().filter(|r| r.ok).count();
                let fail = results.iter().filter(|r| !r.ok && !r.skipped).count();
                let skipped = results.iter().filter(|r| r.skipped).count();
                let affected: Vec<String> = results
                    .iter()
                    .filter(|r| !r.skipped)
                    .map(|r| r.repo_abs.clone())
                    .collect();
                if let Some(result) = self.result.as_mut() {
                    result.results = results;
                    result.executing = false;
                    result.total = ok + fail + skipped;
                }
                let mut parts = vec![format!("成功 {}", ok), format!("失败 {}", fail)];
                if skipped > 0 {
                    parts.push(format!("跳过 {}", skipped));
                }
                let color = if fail > 0 { theme::RED } else { theme::GREEN };
                let msg = format!("{}: {}（状态已刷新）", title, parts.join(" · "));
                let targets: Vec<RepoInfo> = self
                    .store
                    .repos
                    .iter()
                    .filter(|r| affected.contains(&r.abs_path))
                    .cloned()
                    .collect();
                let _ = action_id;
                if targets.is_empty() {
                    self.show_toast(&msg, color);
                } else {
                    self.set_status(&format!("{}: {}（刷新状态中…）", title, parts.join(" · ")), color);
                    self.spawn_refresh(targets, Some((msg, color)));
                }
            }
            AppEvent::RepoRefreshed(fresh) => {
                if let Some(slot) = self.store.repos.iter_mut().find(|r| r.abs_path == fresh.abs_path) {
                    let remote = slot.remote.clone();
                    let remote_loaded = slot.remote_loaded;
                    *slot = fresh;
                    slot.remote = remote;
                    slot.remote_loaded = remote_loaded;
                }
                self.prune_commit_selections();
            }
            AppEvent::RefreshComplete { count } => {
                self.pending_refresh = self.pending_refresh.saturating_sub(1);
                self.prune_commit_selections();
                self.rebuild_rows();
                if self.pending_refresh == 0 {
                    if let Some((msg, color)) = self.refresh_toast.take() {
                        self.show_toast(&msg, color);
                    } else if count > 0 {
                        self.show_toast(&format!("已刷新 {} 个仓库", count), theme::GREEN);
                    }
                }
                if self.mode == Mode::Diff {
                    // 刷新 diff 仓库文件列表
                    if let Some(diff) = self.diff.as_ref() {
                        if let Some(fresh) = self.store.repos.iter().find(|r| r.abs_path == diff.repo.abs_path).cloned() {
                            let files = fresh.changes.clone();
                            if let Some(d) = self.diff.as_mut() {
                                d.repo = fresh;
                                d.files = files;
                                if d.selected >= d.files.len() {
                                    d.selected = d.files.len().saturating_sub(1);
                                }
                            }
                        }
                    }
                }
                self.maybe_load_cursor_remote();
            }
            AppEvent::RemoteLoaded { abs_path, remote } => {
                self.pending_remote.remove(&abs_path);
                if let Some(slot) = self.store.repos.iter_mut().find(|r| r.abs_path == abs_path) {
                    slot.remote = remote;
                    slot.remote_loaded = true;
                }
                self.rebuild_rows();
                self.refresh_context_menu_entries();
            }
            AppEvent::Branches { seq, repo_abs, result } => {
                let Some(p) = self.picker.as_mut() else { return };
                if p.seq != seq || p.kind != PickerKind::Branch {
                    return;
                }
                p.loading = false;
                let path = self
                    .store
                    .repos
                    .iter()
                    .find(|r| r.abs_path == repo_abs)
                    .map(|r| r.path.clone())
                    .unwrap_or(repo_abs);
                match result {
                    Ok(branches) => {
                        p.items = branches
                            .iter()
                            .map(|b| PickerItem {
                                label: b.name.clone(),
                                hint: if b.current {
                                    "当前分支".to_string()
                                } else if !b.upstream.is_empty() {
                                    format!("→ {}", b.upstream)
                                } else {
                                    b.date.clone()
                                },
                                active: b.current,
                                disabled: b.current,
                                reason: "当前分支".to_string(),
                                value: b.name.clone(),
                            })
                            .collect();
                        p.summary = format!(
                            "目标：{} · 分支来自 {}（共 {} 个本地分支）",
                            picker_target_summary(&p.targets),
                            path,
                            p.items.len()
                        );
                        p.selected = p
                            .items
                            .iter()
                            .position(|it| !it.disabled)
                            .unwrap_or(0);
                        p.scroll = 0;
                    }
                    Err(e) => {
                        p.items.clear();
                        p.error = Some(e.clone());
                        p.summary = format!(
                            "目标：{} · 读取 {} 的分支失败：{}",
                            picker_target_summary(&p.targets),
                            path,
                            e
                        );
                        p.empty_text = format!("读取分支失败：{}（按 i 手动输入）", e);
                    }
                }
            }
            AppEvent::Commits { seq, skip, result } => {
                let Some(p) = self.picker.as_mut() else { return };
                if p.seq != seq || p.kind != PickerKind::Commit {
                    return;
                }
                p.loading = false;
                p.loading_more = false;
                let path = p.primary_path.clone();
                match result {
                    Ok((commits, has_more)) => {
                        if skip == 0 {
                            p.items.clear();
                        }
                        for c in commits {
                            p.items.push(PickerItem {
                                label: format!("{} {}", c.short, c.subject),
                                hint: format!("{} · {}", c.author, c.date),
                                active: false,
                                disabled: false,
                                reason: String::new(),
                                value: c.short,
                            });
                        }
                        p.has_more = has_more;
                        p.error = None;
                        p.summary = format!(
                            "目标：{} · 列表来自 {}（已加载 {} 条，{}）",
                            picker_target_summary(&p.targets),
                            path,
                            p.items.len(),
                            if has_more { "可加载更多" } else { "已全部加载" }
                        );
                        if p.selected >= p.items.len() {
                            p.selected = p.items.len().saturating_sub(1);
                        }
                    }
                    Err(e) => {
                        if skip == 0 {
                            p.items.clear();
                            p.error = Some(e.clone());
                            p.summary = format!(
                                "目标：{} · 读取 {} 的提交失败：{}",
                                picker_target_summary(&p.targets),
                                path,
                                e
                            );
                            p.empty_text = format!("读取提交失败：{}（按 i 手动输入 ref）", e);
                        } else {
                            p.has_more = true;
                            p.summary = format!(
                                "目标：{} · 加载更多失败：{}",
                                picker_target_summary(&p.targets),
                                e
                            );
                            self.show_toast(&format!("加载更多失败：{}", e), theme::RED);
                        }
                    }
                }
            }
            AppEvent::Models { seq, result } => {
                let saved = self.config.acp_model.clone();
                let Some(p) = self.picker.as_mut() else { return };
                if p.seq != seq || p.kind != PickerKind::Model {
                    return;
                }
                p.loading = false;
                match result {
                    Ok(models) => {
                        let count = models.options.len();
                        let mut items = Vec::new();
                        items.push(PickerItem {
                            label: "使用 Agent 默认模型".to_string(),
                            hint: if saved.is_empty() { "当前".to_string() } else { String::new() },
                            active: saved.is_empty(),
                            disabled: false,
                            reason: String::new(),
                            value: String::new(),
                        });
                        let mut found_saved = saved.is_empty();
                        for opt in models.options {
                            let active = opt.value == saved;
                            if active {
                                found_saved = true;
                            }
                            items.push(PickerItem {
                                label: opt.name.clone(),
                                hint: opt.value.clone(),
                                active,
                                disabled: false,
                                reason: String::new(),
                                value: opt.value,
                            });
                        }
                        if !found_saved {
                            items.insert(
                                1,
                                PickerItem {
                                    label: format!("{}（当前配置）", saved),
                                    hint: "未在 Agent 列表中找到".to_string(),
                                    active: true,
                                    disabled: false,
                                    reason: String::new(),
                                    value: saved.clone(),
                                },
                            );
                        }
                        p.selected = items.iter().position(|it| it.active).unwrap_or(0);
                        p.items = items;
                        p.error = None;
                        p.summary = format!(
                            "Agent 返回 {} 个模型 · 当前：{}",
                            count,
                            if saved.is_empty() { "Agent 默认" } else { saved.as_str() }
                        );
                        p.scroll = 0;
                    }
                    Err(e) => {
                        p.items.clear();
                        p.error = Some(e.clone());
                        p.summary = format!("连接 Agent 获取模型失败：{}", e);
                        p.empty_text = format!("连接失败：{}（按 i 手动输入，r 重试）", e);
                    }
                }
            }
            AppEvent::DiffLoaded { seq, result } => {
                let Some(diff) = self.diff.as_mut() else { return };
                if diff.seq != seq || self.mode != Mode::Diff {
                    return;
                }
                diff.loading = false;
                if let Some(err) = &result.error {
                    diff.error = Some(err.clone());
                }
                diff.diff = Some(result);
                diff.scroll = 0;
                self.diff_scroll = 0;
            }
            AppEvent::CommitDone { repo_abs, result } => {
                if let Some(modal) = self.commit_modal.as_mut() {
                    modal.submitting = false;
                    match &result {
                        Ok(msg) => {
                            modal.message = String::new();
                            modal.cursor = 0;
                            modal.error = None;
                            self.toast = Some(ToastState {
                                message: format!("提交成功：{}", msg.lines().next().unwrap_or("")),
                                color: theme::GREEN,
                                expires_at: Instant::now() + Duration::from_secs(3),
                            });
                            self.commit_selection.remove(&repo_abs);
                            self.close_commit_modal();
                        }
                        Err(e) => {
                            modal.error = Some(e.clone());
                        }
                    }
                }
                if let Ok(msg) = &result {
                    if let Some(repo) = self.repo_by_abs(&repo_abs) {
                        self.set_status("正在刷新提交后的仓库…", theme::YELLOW);
                        self.spawn_refresh(
                            vec![repo],
                            Some((
                                format!("提交成功：{}", msg.lines().next().unwrap_or("")),
                                theme::GREEN,
                            )),
                        );
                    }
                }
            }
            AppEvent::CommitAi { seq, result } => {
                let matches_seq = self.commit_modal.as_ref().map(|m| m.gen_seq == seq).unwrap_or(false);
                if !matches_seq {
                    return;
                }
                if let Some(modal) = self.commit_modal.as_mut() {
                    modal.generating = false;
                    modal.gen_cancel = None;
                    modal.gen_started = None;
                    match result {
                        Ok(msg) => {
                            modal.message = msg;
                            modal.cursor = modal.message.chars().count();
                            modal.error = None;
                        }
                        Err(e) => {
                            modal.error = Some(e);
                        }
                    }
                }
            }
        }
    }

    pub fn maybe_load_cursor_remote(&mut self) {
        if self.mode != Mode::List || !self.config.auto_remote {
            return;
        }
        let Some(ListRow::Repo { repo, .. }) = self.current_row() else {
            self.detail_repo_loaded_for = None;
            return;
        };
        if repo.remote_loaded || self.pending_remote.contains(&repo.abs_path) {
            return;
        }
        self.pending_remote.insert(repo.abs_path.clone());
        let abs = repo.abs_path.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let remote = load_remote_for(&abs);
            let _ = tx.send(AppEvent::RemoteLoaded {
                abs_path: abs,
                remote,
            });
        });
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind != crossterm::event::KeyEventKind::Press
            && key.kind != crossterm::event::KeyEventKind::Repeat
        {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
        {
            if self.input.is_none() && self.menu.is_none() && self.picker.is_none() {
                if let Some(pane) = self.current_pane() {
                    if self.pane_selected_text(pane).is_some() {
                        self.copy_pane_selection(pane);
                        return;
                    }
                }
                if self.mode == Mode::List && self.detail_sel.is_some() {
                    if !self.copy_detail_selection() {
                        self.show_toast("没有可复制的选中文本", theme::MUTED);
                    }
                    return;
                }
            }
            self.quit = true;
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('a') | KeyCode::Char('A'))
            && self.input.is_none()
            && self.menu.is_none()
            && self.picker.is_none()
        {
            if let Some(pane) = self.current_pane() {
                self.select_all_pane(pane);
                return;
            }
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('d') | KeyCode::Char('D'))
        {
            self.quit = true;
            return;
        }
        // 1. 菜单（排序/更多/右键）
        if self.menu.is_some() {
            self.handle_menu_key(key);
            return;
        }
        // 2. Picker
        if self.picker.is_some() {
            self.handle_picker_key(key);
            return;
        }
        // 3. 输入框
        if self.input.is_some() {
            self.handle_input_key(key);
            return;
        }
        if self.busy {
            return;
        }
        match self.mode {
            Mode::List => self.handle_list_key(key),
            Mode::Batch => self.handle_batch_key(key),
            Mode::Diff => self.handle_diff_key(key),
            Mode::Help => self.handle_help_key(key),
            Mode::Result => self.handle_result_key(key),
            Mode::Confirm => self.handle_confirm_key(key),
            Mode::Commit => self.handle_commit_key(key),
            Mode::Settings => self.handle_settings_key(key),
            Mode::Picker => {}
        }
    }

    fn handle_menu_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.menu = None;
            }
            KeyCode::Up | KeyCode::Char('k') => self.menu_move(-1),
            KeyCode::Down | KeyCode::Char('j') => self.menu_move(1),
            KeyCode::PageUp => {
                for _ in 0..5 {
                    self.menu_move(-1);
                }
            }
            KeyCode::PageDown => {
                for _ in 0..5 {
                    self.menu_move(1);
                }
            }
            KeyCode::Home => self.menu_edge(false),
            KeyCode::End => self.menu_edge(true),
            KeyCode::Char('g') => self.menu_edge(false),
            KeyCode::Char('G') => self.menu_edge(true),
            KeyCode::Enter | KeyCode::Char('\n') => self.menu_confirm(),
            KeyCode::Char(c) if c.is_ascii_digit() => {
                if let Some(menu) = self.menu.as_ref() {
                    if menu.kind != MenuKind::Context {
                        let idx = (c as u8 - b'1') as usize;
                        if idx < menu.entries.len() && menu.entries[idx].is_selectable() {
                            if let Some(m) = self.menu.as_mut() {
                                m.selected = idx;
                            }
                            self.menu_confirm();
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_picker_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.picker_cancel(),
            KeyCode::Up | KeyCode::Char('k') => self.picker_move(-1),
            KeyCode::Down | KeyCode::Char('j') => self.picker_move(1),
            KeyCode::PageUp => {
                for _ in 0..8 {
                    self.picker_move(-1);
                }
            }
            KeyCode::PageDown => {
                for _ in 0..8 {
                    self.picker_move(1);
                }
            }
            KeyCode::Home | KeyCode::Char('g') => self.picker_edge(false),
            KeyCode::End | KeyCode::Char('G') => self.picker_edge(true),
            KeyCode::Enter | KeyCode::Char('\n') => self.picker_confirm(),
            KeyCode::Char('r') => self.picker_refresh(),
            KeyCode::Char('i') => self.picker_manual_input(),
            KeyCode::Char('+') => self.picker_load_more(),
            _ => {}
        }
    }

    fn handle_input_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.cancel_input(),
            KeyCode::Enter | KeyCode::Char('\n') => self.submit_input(),
            KeyCode::Tab => {
                if matches!(
                    self.input.as_ref().map(|i| &i.purpose),
                    Some(InputPurpose::OpenRoot)
                ) {
                    self.complete_root_input();
                }
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(input) = self.input.as_mut() {
                    input.value.clear();
                    input.cursor = 0;
                    input.error = None;
                    self.on_input_changed();
                }
            }
            KeyCode::Backspace => {
                if let Some(input) = self.input.as_mut() {
                    if input.cursor > 0 {
                        let byte_idx = char_to_byte(&input.value, input.cursor - 1);
                        let ch_len = input.value[byte_idx..].chars().next().map(|c| c.len_utf8()).unwrap_or(0);
                        input.value.replace_range(byte_idx..byte_idx + ch_len, "");
                        input.cursor -= 1;
                        input.error = None;
                        self.on_input_changed();
                    }
                }
            }
            KeyCode::Delete => {
                if let Some(input) = self.input.as_mut() {
                    let count = input.value.chars().count();
                    if input.cursor < count {
                        let byte_idx = char_to_byte(&input.value, input.cursor);
                        let ch_len = input.value[byte_idx..].chars().next().map(|c| c.len_utf8()).unwrap_or(0);
                        input.value.replace_range(byte_idx..byte_idx + ch_len, "");
                        input.error = None;
                        self.on_input_changed();
                    }
                }
            }
            KeyCode::Left => {
                if let Some(input) = self.input.as_mut() {
                    input.cursor = input.cursor.saturating_sub(1);
                }
            }
            KeyCode::Right => {
                if let Some(input) = self.input.as_mut() {
                    let count = input.value.chars().count();
                    if input.cursor < count {
                        input.cursor += 1;
                    }
                }
            }
            KeyCode::Home => {
                if let Some(input) = self.input.as_mut() {
                    input.cursor = 0;
                }
            }
            KeyCode::End => {
                if let Some(input) = self.input.as_mut() {
                    input.cursor = input.value.chars().count();
                }
            }
            KeyCode::Char(c) => {
                if key.modifiers.contains(KeyModifiers::CONTROL) {
                    return;
                }
                if let Some(input) = self.input.as_mut() {
                    let byte_idx = char_to_byte(&input.value, input.cursor);
                    input.value.insert(byte_idx, c);
                    input.cursor += 1;
                    input.error = None;
                    self.on_input_changed();
                }
            }
            _ => {}
        }
    }

    fn on_input_changed(&mut self) {
        let filter_value = match self.input.as_ref() {
            Some(InputState {
                purpose: InputPurpose::Filter,
                value,
                ..
            }) => Some(value.clone()),
            _ => None,
        };
        if let Some(value) = filter_value {
            self.store.set_filter(&value);
            self.rebuild_rows();
        }
    }

    fn handle_list_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('?') => self.open_help(),
            KeyCode::Char(',') => self.open_settings(),
            KeyCode::Char('/') => self.open_filter_input(),
            KeyCode::Char('D') => self.toggle_dirty_only(),
            KeyCode::Char('s') => self.cycle_sort(),
            KeyCode::Char('S') => self.toggle_sort_dir(),
            KeyCode::Char('Z') => {
                if self.store.filter_active() {
                    self.show_toast("过滤/仅改动/仅看目录模式下自动展开", theme::MUTED);
                } else {
                    self.store.collapse_all();
                    self.rebuild_rows();
                    self.set_status("已全部折叠", theme::MUTED);
                }
            }
            KeyCode::Char('X') => {
                self.store.expand_all();
                self.rebuild_rows();
                self.set_status("已全部展开", theme::MUTED);
            }
            KeyCode::Char('z') => self.toggle_collapse_current(),
            KeyCode::Char('a') => {
                self.store.select_all();
                self.rebuild_rows();
                let n = self.store.selection.len();
                self.set_status(&format!("已全选 {} 个可见仓库", n), theme::ACCENT);
            }
            KeyCode::Char('u') => {
                self.store.clear_selection();
                self.rebuild_rows();
                self.set_status("已清空选择", theme::MUTED);
            }
            KeyCode::Char('f') => self.start_load(true),
            KeyCode::Char('o') => self.open_root_input(),
            KeyCode::Char('r') => self.refresh_current_row(),
            KeyCode::Char('d') => self.enter_diff(None),
            KeyCode::Char('c') => self.open_commit_modal_current(),
            KeyCode::Char('m') | KeyCode::F(10) => self.open_context_for_cursor(None),
            KeyCode::Up | KeyCode::Char('k') => {
                self.move_cursor_by(-1);
                self.maybe_load_cursor_remote();
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_cursor_by(1);
                self.maybe_load_cursor_remote();
            }
            KeyCode::PageUp => {
                self.move_cursor_by(-10);
                self.maybe_load_cursor_remote();
            }
            KeyCode::PageDown => {
                self.move_cursor_by(10);
                self.maybe_load_cursor_remote();
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.move_cursor_to(0);
                self.maybe_load_cursor_remote();
            }
            KeyCode::End | KeyCode::Char('G') => {
                if !self.rows.is_empty() {
                    self.move_cursor_to(self.rows.len() - 1);
                }
                self.maybe_load_cursor_remote();
            }
            KeyCode::Left | KeyCode::Char('h') => self.collapse_or_parent(),
            KeyCode::Right | KeyCode::Char('l') => self.expand_or_enter(),
            KeyCode::Enter | KeyCode::Char('\n') => self.open_batch_menu(),
            KeyCode::Esc => {
                if self.detail_sel.is_some() {
                    self.clear_detail_selection();
                    self.show_toast("已清除文本选区", theme::MUTED);
                } else {
                    self.clear_filter_or_selection();
                }
            }
            KeyCode::Char(' ') | KeyCode::Char('v') => self.toggle_selection_current(),
            _ => {}
        }
    }

    fn open_context_for_cursor(&mut self, pointer: Option<(u16, u16)>) {
        let Some(row) = self.current_row() else { return };
        let (x, y) = pointer.unwrap_or((self.term_size.0 / 3, (self.cursor as u16) + 4));
        match row {
            ListRow::Repo { .. } => self.open_repo_context(self.cursor, x, y),
            ListRow::Dir { .. } => self.open_dir_context(self.cursor, x, y),
        }
    }

    fn handle_batch_key(&mut self, key: KeyEvent) {
        let action_list = actions();
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::List;
                self.show_toast("已取消", theme::MUTED);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if self.batch.selected > 0 {
                    self.batch.selected -= 1;
                }
                self.ensure_batch_visible(action_list.len());
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.batch.selected + 1 < action_list.len() {
                    self.batch.selected += 1;
                }
                self.ensure_batch_visible(action_list.len());
            }
            KeyCode::Enter | KeyCode::Char('\n') => {
                if let Some(def) = action_list.get(self.batch.selected).cloned() {
                    self.trigger_batch_action(def);
                }
            }
            KeyCode::Char(c) => {
                if let Some(def) = find_action_by_key(&c.to_string()) {
                    self.trigger_batch_action(def);
                }
            }
            _ => {}
        }
    }

    fn ensure_batch_visible(&mut self, total: usize) {
        let h = self.batch.view_h.max(1);
        if self.batch.selected < self.batch.scroll {
            self.batch.scroll = self.batch.selected;
        } else if self.batch.selected >= self.batch.scroll + h {
            self.batch.scroll = self.batch.selected + 1 - h;
        }
        let max_scroll = total.saturating_sub(h);
        if self.batch.scroll > max_scroll {
            self.batch.scroll = max_scroll;
        }
    }

    fn handle_diff_key(&mut self, key: KeyEvent) {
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
            KeyCode::PageUp => self.diff_scroll_by(-((self.diff_view_h as isize * 85) / 100).max(1)),
            KeyCode::PageDown => self.diff_scroll_by(((self.diff_view_h as isize * 85) / 100).max(1)),
            KeyCode::Home | KeyCode::Char('g') => self.diff_scroll_by(-(self.diff_max_scroll as isize)),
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
        let Some(diff) = self.diff.as_ref() else { return };
        let Some(file) = diff.files.get(diff.selected).cloned() else { return };
        let (x, y) = pointer.unwrap_or((self.term_size.0 / 2, self.term_size.1 / 2));
        let repo = diff.repo.clone();
        self.open_file_context(repo, file, true, x, y);
    }

    fn handle_help_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') => {
                if self.help_sel.is_some() {
                    self.clear_pane_selection(TextPane::Help);
                    self.show_toast("已清除文本选区", theme::MUTED);
                    return;
                }
                self.mode = Mode::List;
                self.help_scroll = 0;
                self.help_sel = None;
                self.help_lines.clear();
                self.help_view = None;
            }
            KeyCode::Up | KeyCode::Char('k') => self.help_scroll_by(-1),
            KeyCode::Down | KeyCode::Char('j') => self.help_scroll_by(1),
            KeyCode::PageUp => self.help_scroll_by(-12),
            KeyCode::PageDown => self.help_scroll_by(12),
            KeyCode::Home | KeyCode::Char('g') => self.help_scroll_by(-(self.help_max_scroll as isize)),
            KeyCode::End | KeyCode::Char('G') => self.help_scroll_by(self.help_max_scroll as isize),
            _ => {}
        }
    }

    fn help_scroll_by(&mut self, delta: isize) {
        let next = (self.help_scroll as isize + delta).clamp(0, self.help_max_scroll as isize) as usize;
        self.help_scroll = next;
    }

    fn handle_result_key(&mut self, key: KeyEvent) {
        if self.busy {
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                if self.result_sel.is_some() {
                    self.clear_pane_selection(TextPane::Result);
                    self.show_toast("已清除文本选区", theme::MUTED);
                    return;
                }
                self.mode = Mode::List;
                self.result_sel = None;
                self.result_lines.clear();
                self.result_view = None;
                self.hover = None;
            }
            KeyCode::Up | KeyCode::Char('k') => self.result_scroll_by(-1),
            KeyCode::Down | KeyCode::Char('j') => self.result_scroll_by(1),
            KeyCode::PageUp => self.result_scroll_by(-15),
            KeyCode::PageDown => self.result_scroll_by(15),
            KeyCode::Home | KeyCode::Char('g') => self.result_scroll_by(-(self.result_max_scroll as isize)),
            KeyCode::End | KeyCode::Char('G') => self.result_scroll_by(self.result_max_scroll as isize),
            _ => {}
        }
    }

    fn result_scroll_by(&mut self, delta: isize) {
        let next = (self.result_scroll as isize + delta).clamp(0, self.result_max_scroll as isize) as usize;
        self.result_scroll = next;
    }

    fn handle_confirm_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => self.confirm_yes(),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => self.confirm_no(),
            _ => {}
        }
    }

    // ---------- 鼠标 ----------

    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        let x = mouse.column;
        let y = mouse.row;
        match mouse.kind {
            MouseEventKind::Moved => self.handle_mouse_move(x, y),
            MouseEventKind::Down(MouseButton::Left) => self.handle_left_down(x, y),
            MouseEventKind::Down(MouseButton::Right) => self.handle_right_down(x, y),
            MouseEventKind::Up(_) => {
                self.scroll_drag = None;
                self.finish_detail_drag();
                self.finish_pane_drag();
            }
            MouseEventKind::Drag(_) => {
                if let Some(area) = self.scroll_drag {
                    self.drag_scroll(area, y);
                } else if self.detail_dragging {
                    self.update_detail_drag(x, y);
                } else if self.pane_drag.is_some() {
                    self.update_pane_drag(x, y);
                }
            }
            MouseEventKind::ScrollUp => self.handle_scroll(x, y, -3),
            MouseEventKind::ScrollDown => self.handle_scroll(x, y, 3),
            _ => {}
        }
    }

    fn hit_at(&self, x: u16, y: u16) -> Option<HitId> {
        for region in self.hit_regions.iter().rev() {
            let r = region.rect;
            if x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height {
                return Some(region.id.clone());
            }
        }
        None
    }

    fn handle_mouse_move(&mut self, x: u16, y: u16) {
        if self.detail_dragging {
            return;
        }
        let hit = self.hit_at(x, y);
        if let Some(menu) = self.menu.as_mut() {
            if let Some(HitId::MenuItem(idx)) = &hit {
                if let Some(e) = menu.entries.get(*idx) {
                    if e.is_selectable() {
                        menu.selected = *idx;
                        let visible = menu.visible_rows.max(1);
                        if menu.selected < menu.scroll {
                            menu.scroll = menu.selected;
                        } else if menu.selected >= menu.scroll + visible {
                            menu.scroll = menu.selected + 1 - visible;
                        }
                    }
                }
            }
        }
        if let Some(p) = self.picker.as_mut() {
            if let Some(HitId::PickerItem(idx)) = &hit {
                if let Some(item) = p.items.get(*idx) {
                    if !item.disabled {
                        p.selected = *idx;
                        let h = p.list_height.max(1);
                        if p.selected < p.scroll {
                            p.scroll = p.selected;
                        } else if p.selected >= p.scroll + h {
                            p.scroll = p.selected + 1 - h;
                        }
                    }
                }
            }
        }
        // 列表行 hover（区分 checkbox / fold 区域）
        let new_hover = match &hit {
            Some(HitId::ListRow(idx)) => {
                if let Some(ListRow::Repo { .. }) | Some(ListRow::Dir { .. }) = self.rows.get(*idx) {
                    // 根据 x 判断是否在 [ ] 或箭头区域
                    let row_rect = self
                        .hit_regions
                        .iter()
                        .find(|r| r.id == HitId::ListRow(*idx))
                        .map(|r| r.rect);
                    if let Some(rect) = row_rect {
                        let rel = x.saturating_sub(rect.x);
                        if rel < 4 {
                            Some(HitId::ListSel(*idx))
                        } else if let Some(ListRow::Dir { depth, .. }) = self.rows.get(*idx) {
                            let fold_start = 4 + (*depth as u16) * 2;
                            if rel >= fold_start && rel < fold_start + 2 {
                                Some(HitId::ListFold(*idx))
                            } else {
                                Some(HitId::ListRow(*idx))
                            }
                        } else {
                            Some(HitId::ListRow(*idx))
                        }
                    } else {
                        Some(HitId::ListRow(*idx))
                    }
                } else {
                    None
                }
            }
            Some(HitId::DetailFile(idx)) => Some(HitId::DetailFile(*idx)),
            Some(HitId::DetailCheck(idx)) => Some(HitId::DetailCheck(*idx)),
            Some(HitId::DetailAction(k)) => Some(HitId::DetailAction(k)),
            Some(HitId::DiffFile(idx)) => Some(HitId::DiffFile(*idx)),
            Some(HitId::DiffCheck(idx)) => Some(HitId::DiffCheck(*idx)),
            Some(HitId::CommitCheck(idx)) => Some(HitId::CommitCheck(*idx)),
            Some(HitId::CommitAll) => Some(HitId::CommitAll),
            Some(HitId::CommitNone) => Some(HitId::CommitNone),
            Some(HitId::CommitAi) => Some(HitId::CommitAi),
            Some(HitId::CommitSubmit) => Some(HitId::CommitSubmit),
            Some(HitId::CommitCancel) => Some(HitId::CommitCancel),
            Some(HitId::CommitInput) => Some(HitId::CommitInput),
            Some(HitId::Toolbar(k)) => Some(HitId::Toolbar(k.clone())),
            Some(HitId::DiffBtn(k)) => Some(HitId::DiffBtn(k)),
            Some(HitId::ResultBtn(k)) => Some(HitId::ResultBtn(k)),
            Some(HitId::HelpBtn(k)) => Some(HitId::HelpBtn(k)),
            Some(HitId::PickerBtn(k)) => Some(HitId::PickerBtn(k.clone())),
            Some(HitId::SettingsRow(i)) => Some(HitId::SettingsRow(*i)),
            Some(HitId::SettingsRefreshModels) => Some(HitId::SettingsRefreshModels),
            Some(HitId::SettingsClose) => Some(HitId::SettingsClose),
            Some(HitId::InputConfirm) => Some(HitId::InputConfirm),
            Some(HitId::InputCancel) => Some(HitId::InputCancel),
            Some(HitId::BatchBack) => Some(HitId::BatchBack),
            Some(HitId::BatchItem(i)) => Some(HitId::BatchItem(*i)),
            Some(HitId::ConfirmYes) => Some(HitId::ConfirmYes),
            Some(HitId::ConfirmNo) => Some(HitId::ConfirmNo),
            Some(HitId::PickerItem(i)) => Some(HitId::PickerItem(*i)),
            Some(HitId::MenuItem(i)) => Some(HitId::MenuItem(*i)),
            Some(HitId::Toast) => Some(HitId::Toast),
            _ => None,
        };
        self.hover = new_hover;
    }

    fn handle_left_down(&mut self, x: u16, y: u16) {
        // Toast 点击隐藏
        if let Some(HitId::Toast) = self.hit_at(x, y) {
            self.toast = None;
            return;
        }
        if self.mode == Mode::Commit {
            let hit = self.hit_at(x, y);
            match hit {
                Some(HitId::CommitCheck(idx)) => {
                    if let Some(modal) = self.commit_modal.as_ref() {
                        if let Some(file) = modal.files.get(idx) {
                            let abs = modal.repo_abs.clone();
                            let path = file.path.clone();
                            self.toggle_commit_file(&abs, &path);
                        }
                    }
                }
                Some(HitId::CommitAll) => {
                    if let Some(abs) = self.commit_modal.as_ref().map(|m| m.repo_abs.clone()) {
                        self.set_commit_all(&abs, true);
                    }
                }
                Some(HitId::CommitNone) => {
                    if let Some(abs) = self.commit_modal.as_ref().map(|m| m.repo_abs.clone()) {
                        self.set_commit_all(&abs, false);
                    }
                }
                Some(HitId::CommitAi) => self.start_ai_commit(),
                Some(HitId::CommitSubmit) => self.submit_commit_modal(),
                Some(HitId::CommitCancel) => self.close_commit_modal(),
                Some(HitId::CommitInput) => {}
                _ => {}
            }
            return;
        }
        // 菜单优先
        if self.menu.is_some() {
            let hit = self.hit_at(x, y);
            let in_menu_box = self
                .menu
                .as_ref()
                .map(|m| rect_contains(m.box_rect, x, y))
                .unwrap_or(false);
            if in_menu_box {
                if let Some(HitId::MenuItem(idx)) = hit {
                    if let Some(menu) = self.menu.as_mut() {
                        if let Some(e) = menu.entries.get(idx) {
                            if e.is_selectable() {
                                menu.selected = idx;
                            } else {
                                return;
                            }
                        }
                    }
                    self.menu_confirm();
                }
                return;
            }
            let kind = self.menu.as_ref().map(|m| m.kind);
            if kind == Some(MenuKind::Context) {
                // 右键菜单外点击：如果是列表行/详情文件/Diff 文件则关闭并打开对应菜单；否则关闭
                self.menu = None;
                if self.try_start_detail_drag(x, y) {
                    return;
                }
                match hit {
                    Some(HitId::ListRow(idx)) | Some(HitId::ListSel(idx)) | Some(HitId::ListFold(idx)) => {
                        self.move_cursor_to(idx);
                        self.maybe_load_cursor_remote();
                        match self.current_row() {
                            Some(ListRow::Repo { .. }) => self.open_repo_context(idx, x, y),
                            Some(ListRow::Dir { .. }) => self.open_dir_context(idx, x, y),
                            _ => {}
                        }
                    }
                    Some(HitId::DetailFile(idx)) => self.open_detail_file_context(idx, x, y),
                    Some(HitId::DiffFile(idx)) => self.open_diff_file_context(idx, x, y),
                    _ => {}
                }
            } else {
                self.menu = None;
            }
            return;
        }
        // Picker 优先
        if self.picker.is_some() {
            let hit = self.hit_at(x, y);
            let in_box = self
                .picker
                .as_ref()
                .map(|p| rect_contains(p.box_rect, x, y))
                .unwrap_or(false);
            if !in_box {
                self.picker_cancel();
                return;
            }
            match hit {
                Some(HitId::PickerItem(idx)) => {
                    let enabled = self
                        .picker
                        .as_ref()
                        .and_then(|p| p.items.get(idx))
                        .map(|it| !it.disabled)
                        .unwrap_or(false);
                    if enabled {
                        if let Some(p) = self.picker.as_mut() {
                            p.selected = idx;
                        }
                        self.picker_confirm();
                    }
                }
                Some(HitId::PickerBtn(id)) => self.handle_picker_button(&id),
                _ => {}
            }
            return;
        }
        // 输入框按钮
        if self.input.is_some() {
            match self.hit_at(x, y) {
                Some(HitId::InputConfirm) => {
                    self.submit_input();
                }
                Some(HitId::InputCancel) => {
                    self.cancel_input();
                }
                _ => {}
            }
            return;
        }
        if self.busy {
            return;
        }
        if self.mode == Mode::Settings {
            let hit = self.hit_at(x, y);
            let in_box = rect_contains(self.settings.box_rect, x, y);
            match hit {
                Some(HitId::SettingsRow(idx)) => {
                    self.settings.selected = idx;
                    self.ensure_settings_visible();
                    self.activate_setting_row();
                }
                Some(HitId::SettingsRefreshModels) => self.open_model_picker(),
                Some(HitId::SettingsClose) => self.close_settings(),
                _ => {
                    if !in_box {
                        self.close_settings();
                    }
                }
            }
            return;
        }
        // Diff/Result/Help 文本选择
        if self.try_start_pane_drag(x, y) {
            return;
        }
        // 详情文本选择（点击变更文件在鼠标抬起且未拖动时触发）
        if self.try_start_detail_drag(x, y) {
            return;
        }
        // 滚动条拖拽
        if let Some(HitId::ScrollBar(area)) = self.hit_at(x, y) {
            self.scroll_drag = Some(area);
            self.drag_scroll(area, y);
            return;
        }
        let hit = self.hit_at(x, y);
        match hit {
            Some(HitId::Toolbar(key)) => {
                if key == "more" {
                    self.open_overflow_popup();
                } else {
                    self.dispatch_toolbar(&key);
                }
            }
            Some(HitId::ListRow(idx)) => self.handle_list_row_click(idx, x, y, false),
            Some(HitId::ListSel(idx)) => {
                self.move_cursor_to(idx);
                self.toggle_selection_current();
                self.maybe_load_cursor_remote();
            }
            Some(HitId::ListFold(idx)) => {
                self.move_cursor_to(idx);
                if let Some(ListRow::Dir { dir, .. }) = self.current_row() {
                    self.toggle_collapse_dir(&dir);
                }
                self.maybe_load_cursor_remote();
            }
            Some(HitId::DetailFile(idx)) => {
                let Some(ListRow::Repo { repo, .. }) = self.current_row() else { return };
                if let Some(file) = repo.changes.get(idx) {
                    self.enter_diff_for(&repo.abs_path, Some(&file.path));
                }
            }
            Some(HitId::DetailCheck(idx)) => {
                let Some(ListRow::Repo { repo, .. }) = self.current_row() else { return };
                if let Some(file) = repo.changes.get(idx) {
                    let abs = repo.abs_path.clone();
                    let path = file.path.clone();
                    self.toggle_commit_file(&abs, &path);
                }
            }
            Some(HitId::DetailAction(key)) => {
                let Some(ListRow::Repo { repo, .. }) = self.current_row() else { return };
                match key {
                    "commit" => self.open_commit_modal_for(&repo, Mode::List),
                    "all" => {
                        let all = self.commit_all_selected_for(&repo.abs_path, &repo.changes);
                        self.set_commit_all(&repo.abs_path, !all);
                    }
                    _ => {}
                }
            }
            Some(HitId::DiffCheck(idx)) => {
                self.toggle_diff_file_check(idx);
            }
            Some(HitId::DiffFile(idx)) => {
                if let Some(diff) = self.diff.as_mut() {
                    if idx < diff.files.len() {
                        diff.selected = idx;
                    }
                }
                self.load_selected_diff();
            }
            Some(HitId::DiffBtn(key)) => self.dispatch_diff_button(key),
            Some(HitId::BatchBack) => {
                self.mode = Mode::List;
                self.show_toast("已取消", theme::MUTED);
            }
            Some(HitId::BatchItem(idx)) => {
                if let Some(def) = actions().get(idx).cloned() {
                    self.batch.selected = idx;
                    self.trigger_batch_action(def);
                }
            }
            Some(HitId::ConfirmYes) => self.confirm_yes(),
            Some(HitId::ConfirmNo) => self.confirm_no(),
            Some(HitId::ResultBtn(key)) => self.dispatch_result_button(key),
            Some(HitId::HelpBtn(key)) => self.dispatch_help_button(key),
            Some(HitId::PickerBtn(id)) => self.handle_picker_button(&id),
            Some(HitId::PickerItem(idx)) => {
                let enabled = self
                    .picker
                    .as_ref()
                    .and_then(|p| p.items.get(idx))
                    .map(|it| !it.disabled)
                    .unwrap_or(false);
                if enabled {
                    if let Some(p) = self.picker.as_mut() {
                        p.selected = idx;
                    }
                    self.picker_confirm();
                }
            }
            Some(HitId::MenuItem(_)) => {}
            Some(HitId::Toast) => self.toast = None,
            _ => {}
        }
    }

    fn handle_list_row_click(&mut self, idx: usize, x: u16, y: u16, right: bool) {
        let _ = (x, y);
        if right {
            return;
        }
        let is_double = matches!(
            &self.last_click,
            Some((t, id)) if id == &HitId::ListRow(idx) && t.elapsed() < Duration::from_millis(400)
        );
        self.last_click = Some((Instant::now(), HitId::ListRow(idx)));
        self.move_cursor_to(idx);
        self.maybe_load_cursor_remote();
        if is_double {
            match self.current_row() {
                Some(ListRow::Dir { dir, .. }) => {
                    self.toggle_collapse_dir(&dir);
                }
                Some(ListRow::Repo { .. }) => {
                    self.toggle_selection_current();
                }
                None => {}
            }
        }
    }

    fn open_detail_file_context(&mut self, idx: usize, x: u16, y: u16) {
        let Some(ListRow::Repo { repo, .. }) = self.current_row() else { return };
        let Some(file) = repo.changes.get(idx).cloned() else { return };
        self.open_file_context(repo, file, false, x, y);
    }

    fn open_diff_file_context(&mut self, idx: usize, x: u16, y: u16) {
        let Some(diff) = self.diff.as_ref() else { return };
        let Some(file) = diff.files.get(idx).cloned() else { return };
        let repo = diff.repo.clone();
        self.open_file_context(repo, file, true, x, y);
    }

    fn handle_right_down(&mut self, x: u16, y: u16) {
        if self.mode == Mode::Commit {
            return;
        }
        if self.mode == Mode::Settings && self.menu.is_none() && self.picker.is_none() && self.input.is_none() {
            return;
        }
        if self.menu.is_some() {
            let in_box = self
                .menu
                .as_ref()
                .map(|m| rect_contains(m.box_rect, x, y))
                .unwrap_or(false);
            if in_box {
                // 菜单内右键：跟随指针重新定位
                if let Some(menu) = self.menu.as_mut() {
                    menu.x = x;
                    menu.y = y;
                }
                return;
            }
            let hit = self.hit_at(x, y);
            let kind = self.menu.as_ref().map(|m| m.kind);
            if kind == Some(MenuKind::Context) {
                self.menu = None;
                if self.mode == Mode::List {
                    if let Some(rect) = self.detail_view {
                        if rect_contains(rect, x, y) {
                            let sel_active = self.detail_selection_range().is_some();
                            if sel_active || !matches!(hit, Some(HitId::DetailFile(_))) {
                                self.open_detail_text_context(x, y);
                                return;
                            }
                        }
                    }
                } else if let Some(pane) = self.current_pane() {
                    if let Some(rect) = self.pane_view(pane) {
                        if rect_contains(rect, x, y) {
                            self.open_pane_text_context(pane, x, y);
                            return;
                        }
                    }
                }
                match hit {
                    Some(HitId::ListRow(idx)) | Some(HitId::ListSel(idx)) | Some(HitId::ListFold(idx)) => {
                        self.move_cursor_to(idx);
                        self.maybe_load_cursor_remote();
                        match self.current_row() {
                            Some(ListRow::Repo { .. }) => self.open_repo_context(idx, x, y),
                            Some(ListRow::Dir { .. }) => self.open_dir_context(idx, x, y),
                            _ => {}
                        }
                    }
                    Some(HitId::DetailFile(idx)) => self.open_detail_file_context(idx, x, y),
                    Some(HitId::DiffFile(idx)) => self.open_diff_file_context(idx, x, y),
                    _ => {}
                }
            } else {
                self.menu = None;
            }
            return;
        }
        if self.input.is_some() || self.busy {
            return;
        }
        if self.picker.is_some() {
            return;
        }
        let hit = self.hit_at(x, y);
        if let Some(pane) = self.current_pane() {
            if let Some(rect) = self.pane_view(pane) {
                if rect_contains(rect, x, y) {
                    self.open_pane_text_context(pane, x, y);
                    return;
                }
            }
        }
        if self.mode == Mode::List {
            if let Some(rect) = self.detail_view {
                if rect_contains(rect, x, y) {
                    let sel_active = self.detail_selection_range().is_some();
                    if sel_active || !matches!(hit, Some(HitId::DetailFile(_))) {
                        self.open_detail_text_context(x, y);
                        return;
                    }
                }
            }
        }
        match hit {
            Some(HitId::ListRow(idx)) | Some(HitId::ListSel(idx)) | Some(HitId::ListFold(idx)) => {
                if self.mode != Mode::List {
                    return;
                }
                self.move_cursor_to(idx);
                self.maybe_load_cursor_remote();
                match self.current_row() {
                    Some(ListRow::Repo { .. }) => self.open_repo_context(idx, x, y),
                    Some(ListRow::Dir { .. }) => self.open_dir_context(idx, x, y),
                    _ => {}
                }
            }
            Some(HitId::DetailFile(idx)) => {
                if self.mode == Mode::List {
                    self.open_detail_file_context(idx, x, y);
                }
            }
            Some(HitId::DiffFile(idx)) => {
                if self.mode == Mode::Diff {
                    self.open_diff_file_context(idx, x, y);
                }
            }
            _ => {}
        }
    }

    fn handle_scroll(&mut self, _x: u16, _y: u16, delta: isize) {
        if self.menu.is_some() {
            let dir = if delta < 0 { -1 } else { 1 };
            self.menu_move(dir);
            return;
        }
        if self.picker.is_some() {
            let dir = if delta < 0 { -1 } else { 1 };
            self.picker_move(dir);
            return;
        }
        if self.input.is_some() {
            return;
        }
        match self.mode {
            Mode::List => {
                if self.rows.is_empty() {
                    return;
                }
                let max = self.rows.len().saturating_sub(self.list_view_h.max(1));
                let next = (self.list_scroll as isize + delta).clamp(0, max as isize) as usize;
                self.list_scroll = next;
            }
            Mode::Diff => self.diff_scroll_by(delta),
            Mode::Result => self.result_scroll_by(delta),
            Mode::Help => self.help_scroll_by(delta),
            Mode::Commit => {
                if let Some(modal) = self.commit_modal.as_mut() {
                    let max = modal.files.len().saturating_sub(5);
                    let next = (modal.file_scroll as isize + delta).clamp(0, max as isize) as usize;
                    modal.file_scroll = next;
                }
            }
            Mode::Batch => {
                let total = actions().len();
                if delta < 0 && self.batch.selected > 0 {
                    self.batch.selected -= 1;
                } else if delta > 0 && self.batch.selected + 1 < total {
                    self.batch.selected += 1;
                }
                self.ensure_batch_visible(total);
            }
            Mode::Settings => {
                let len = SettingField::ALL.len() as isize;
                let h = self.settings.view_h.max(1) as isize;
                let max = (len - h).max(0);
                let next = (self.settings.scroll as isize + delta).clamp(0, max) as usize;
                self.settings.scroll = next;
                if self.settings.selected < next {
                    self.settings.selected = next;
                }
                let bottom = next + self.settings.view_h.max(1) - 1;
                if self.settings.selected > bottom {
                    self.settings.selected = bottom;
                }
            }
            _ => {}
        }
    }

    fn drag_scroll(&mut self, area: ScrollArea, y: u16) {
        let track = self
            .hit_regions
            .iter()
            .find(|r| r.id == HitId::ScrollBar(area))
            .map(|r| r.rect);
        let Some(track) = track else { return };
        if track.height <= 1 {
            return;
        }
        let rel = y.saturating_sub(track.y).min(track.height - 1) as f32;
        let ratio = rel / (track.height - 1) as f32;
        match area {
            ScrollArea::List => {
                self.list_scroll = (ratio * self.list_max_scroll as f32).round() as usize;
            }
            ScrollArea::Diff => {
                let next = (ratio * self.diff_max_scroll as f32).round() as usize;
                if let Some(d) = self.diff.as_mut() {
                    d.scroll = next;
                }
                self.diff_scroll = next;
            }
            ScrollArea::Result => {
                self.result_scroll = (ratio * self.result_max_scroll as f32).round() as usize;
            }
            ScrollArea::Help => {
                self.help_scroll = (ratio * self.help_max_scroll as f32).round() as usize;
            }
            ScrollArea::Batch => {
                let total = actions().len();
                let h = self.batch.view_h.max(1);
                let max = total.saturating_sub(h);
                self.batch.selected = (ratio * (total.saturating_sub(1)) as f32).round() as usize;
                self.batch.scroll = (ratio * max as f32).round() as usize;
            }
            ScrollArea::Picker => {
                if let Some(p) = self.picker.as_mut() {
                    let max_scroll = p.scroll_max;
                    p.scroll = (ratio * max_scroll as f32).round() as usize;
                }
            }
            ScrollArea::Menu => {
                if let Some(m) = self.menu.as_mut() {
                    let max_scroll = m.entries.len().saturating_sub(m.visible_rows.max(1));
                    m.scroll = (ratio * max_scroll as f32).round() as usize;
                }
            }
            ScrollArea::Settings => {
                let len = SettingField::ALL.len();
                let h = self.settings.view_h.max(1);
                let max = len.saturating_sub(h);
                self.settings.scroll = (ratio * max as f32).round() as usize;
                if self.settings.selected < self.settings.scroll {
                    self.settings.selected = self.settings.scroll;
                }
                let bottom = self.settings.scroll + h - 1;
                if self.settings.selected > bottom {
                    self.settings.selected = bottom.min(len.saturating_sub(1));
                }
            }
        }
    }

    fn handle_picker_button(&mut self, id: &str) {
        match id {
            "refresh" => self.picker_refresh(),
            "manual" => self.picker_manual_input(),
            "cancel" => self.picker_cancel(),
            "more" => self.picker_load_more(),
            _ => {}
        }
    }

    fn dispatch_diff_button(&mut self, key: &str) {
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

    fn open_overflow_popup_for_diff(&mut self) {
        self.open_overflow_popup();
    }

    fn dispatch_result_button(&mut self, key: &str) {
        match key {
            "pgup" => self.result_scroll_by(-15),
            "pgdn" => self.result_scroll_by(15),
            "top" => self.result_scroll_by(-(self.result_max_scroll as isize)),
            "bottom" => self.result_scroll_by(self.result_max_scroll as isize),
            "back" => {
                self.mode = Mode::List;
                self.result_sel = None;
                self.result_lines.clear();
                self.result_view = None;
                self.hover = None;
            }
            "more" => self.open_overflow_popup(),
            _ => {}
        }
    }

    fn dispatch_help_button(&mut self, key: &str) {
        match key {
            "close" => {
                self.mode = Mode::List;
                self.help_scroll = 0;
                self.help_sel = None;
                self.help_lines.clear();
                self.help_view = None;
            }
            "pgup" => self.help_scroll_by(-12),
            "pgdn" => self.help_scroll_by(12),
            "top" => self.help_scroll_by(-(self.help_max_scroll as isize)),
            "bottom" => self.help_scroll_by(self.help_max_scroll as isize),
            "more" => self.open_overflow_popup(),
            _ => {}
        }
    }

    // ---------- 提交选择、提交弹窗、AI 生成 ----------

    fn repo_by_abs(&self, abs: &str) -> Option<RepoInfo> {
        self.store.repos.iter().find(|r| r.abs_path == abs).cloned()
    }

    fn commit_paths_default(repo: &RepoInfo) -> BTreeSet<String> {
        repo.changes.iter().map(|f| f.path.clone()).collect()
    }

    fn ensure_commit_entry(&mut self, repo: &RepoInfo) {
        if repo.changes.is_empty() {
            self.commit_selection.remove(&repo.abs_path);
            return;
        }
        let paths = Self::commit_paths_default(repo);
        self.commit_selection
            .entry(repo.abs_path.clone())
            .or_insert(paths);
    }

    pub fn is_commit_file_selected(&self, repo_abs: &str, path: &str) -> bool {
        match self.commit_selection.get(repo_abs) {
            Some(set) => set.contains(path),
            None => true,
        }
    }

    pub fn commit_selected_paths_for(&self, repo_abs: &str, changes: &[ChangedFile]) -> Vec<String> {
        match self.commit_selection.get(repo_abs) {
            Some(set) => changes
                .iter()
                .filter(|f| set.contains(&f.path))
                .map(|f| f.path.clone())
                .collect(),
            None => changes.iter().map(|f| f.path.clone()).collect(),
        }
    }

    pub fn commit_all_selected_for(&self, repo_abs: &str, changes: &[ChangedFile]) -> bool {
        !changes.is_empty() && self.commit_selected_paths_for(repo_abs, changes).len() == changes.len()
    }

    fn toggle_commit_file(&mut self, repo_abs: &str, path: &str) {
        if let Some(repo) = self.repo_by_abs(repo_abs) {
            self.ensure_commit_entry(&repo);
        }
        if let Some(set) = self.commit_selection.get_mut(repo_abs) {
            if !set.remove(path) {
                set.insert(path.to_string());
            }
        }
    }

    fn set_commit_all(&mut self, repo_abs: &str, select: bool) {
        if let Some(repo) = self.repo_by_abs(repo_abs) {
            if select {
                let paths = Self::commit_paths_default(&repo);
                self.commit_selection.insert(repo_abs.to_string(), paths);
            } else {
                self.commit_selection
                    .insert(repo_abs.to_string(), BTreeSet::new());
            }
        } else if let Some(modal) = self.commit_modal.as_ref() {
            if select {
                let paths: BTreeSet<String> = modal.files.iter().map(|f| f.path.clone()).collect();
                self.commit_selection.insert(repo_abs.to_string(), paths);
            } else {
                self.commit_selection
                    .insert(repo_abs.to_string(), BTreeSet::new());
            }
        }
    }

    fn prune_commit_selections(&mut self) {
        let snapshot: Vec<(String, Vec<String>)> = self
            .store
            .repos
            .iter()
            .map(|r| (r.abs_path.clone(), r.changes.iter().map(|f| f.path.clone()).collect()))
            .collect();
        for (abs, paths) in snapshot {
            if paths.is_empty() {
                self.commit_selection.remove(&abs);
            } else if let Some(set) = self.commit_selection.get_mut(&abs) {
                let keep: HashSet<&String> = paths.iter().collect();
                set.retain(|p| keep.contains(p));
            }
        }
    }

    fn open_commit_modal_for(&mut self, repo: &RepoInfo, return_mode: Mode) {
        if repo.changes.is_empty() {
            self.show_toast("工作区干净，没有可提交的文件", theme::MUTED);
            return;
        }
        self.ensure_commit_entry(repo);
        let selected = self.commit_selected_paths_for(&repo.abs_path, &repo.changes);
        if selected.is_empty() {
            self.show_toast("请先勾选至少一个要提交的文件", theme::YELLOW);
            return;
        }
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
            gen_seq: 0,
            gen_cancel: None,
            return_mode,
            box_rect: Rect::default(),
            msg_rect: Rect::default(),
            file_scroll: 0,
            file_view_h: 6,
        });
    }

    fn open_commit_modal_current(&mut self) {
        let Some(ListRow::Repo { repo, .. }) = self.current_row() else {
            self.show_toast("请选中一个仓库", theme::MUTED);
            return;
        };
        self.open_commit_modal_for(&repo, Mode::List);
    }

    fn open_commit_modal_diff(&mut self) {
        let Some(diff) = self.diff.as_ref() else { return };
        let repo = diff.repo.clone();
        self.open_commit_modal_for(&repo, Mode::Diff);
    }

    fn cancel_ai_generation(&mut self) {
        if let Some(modal) = self.commit_modal.as_mut() {
            if let Some(flag) = modal.gen_cancel.take() {
                flag.store(true, Ordering::SeqCst);
            }
            modal.generating = false;
            modal.gen_started = None;
            modal.gen_seq += 1;
        }
    }

    fn close_commit_modal(&mut self) {
        self.cancel_ai_generation();
        let Some(modal) = self.commit_modal.take() else { return };
        self.mode = match modal.return_mode {
            Mode::Diff => Mode::Diff,
            _ => Mode::List,
        };
        self.hover = None;
    }

    fn start_ai_commit(&mut self) {
        let Some((repo_abs, repo_path, files, busy)) = self.commit_modal.as_ref().map(|m| {
            (m.repo_abs.clone(), m.repo_path.clone(), m.files.clone(), m.generating || m.submitting)
        }) else { return };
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
        let Some(modal) = self.commit_modal.as_mut() else { return };
        modal.gen_seq += 1;
        let seq = modal.gen_seq;
        let cancel = Arc::new(AtomicBool::new(false));
        modal.gen_cancel = Some(cancel.clone());
        modal.generating = true;
        modal.gen_started = Some(Instant::now());
        modal.error = None;
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let tx = self.tx.clone();
        let cfg = acp::AcpConfig {
            command: self.config.effective_acp_command(),
            timeout_secs: self.config.effective_acp_timeout(),
            model: self.config.acp_model.clone(),
        };
        std::thread::spawn(move || {
            let result = acp::generate_commit_message(&cwd, &repo_path, &repo_abs, &selected, cancel, &cfg);
            let _ = tx.send(AppEvent::CommitAi { seq, result });
        });
    }

    fn submit_commit_modal(&mut self) {
        let Some((message, repo_abs, repo_path, files, busy)) = self.commit_modal.as_ref().map(|m| {
            (m.message.trim().to_string(), m.repo_abs.clone(), m.repo_path.clone(), m.files.clone(), m.submitting || m.generating)
        }) else { return };
        if busy {
            return;
        }
        if message.is_empty() {
            if let Some(modal) = self.commit_modal.as_mut() {
                modal.error = Some("提交信息不能为空".to_string());
            }
            return;
        }
        let paths = self.commit_selected_paths_for(&repo_abs, &files);
        if paths.is_empty() {
            if let Some(modal) = self.commit_modal.as_mut() {
                modal.error = Some("请至少勾选一个文件".to_string());
            }
            return;
        }
        let all_files = self.commit_all_selected_for(&repo_abs, &files);
        let Some(modal) = self.commit_modal.as_mut() else { return };
        modal.submitting = true;
        modal.error = None;
        let tx = self.tx.clone();
        let abs_for_thread = repo_abs.clone();
        std::thread::spawn(move || {
            let result = commit_selected(&abs_for_thread, &paths, &message, all_files);
            let _ = tx.send(AppEvent::CommitDone {
                repo_abs: abs_for_thread,
                result,
            });
        });
        let _ = repo_path;
    }

    fn handle_commit_key(&mut self, key: KeyEvent) {
        if self.commit_modal.is_none() {
            return;
        }
        if key.code == KeyCode::Esc {
            self.close_commit_modal();
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(key.code, KeyCode::Char('g') | KeyCode::Char('G')) {
            let generating = self.commit_modal.as_ref().map(|m| m.generating).unwrap_or(false);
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
        let submitting = self.commit_modal.as_ref().map(|m| m.submitting).unwrap_or(false);
        if submitting {
            return;
        }
        let generating = self.commit_modal.as_ref().map(|m| m.generating).unwrap_or(false);
        if generating {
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
            KeyCode::Home => {
                if let Some(modal) = self.commit_modal.as_mut() {
                    let chars: Vec<char> = modal.message.chars().collect();
                    let mut i = modal.cursor.min(chars.len());
                    while i > 0 && chars[i - 1] != '\n' {
                        i -= 1;
                    }
                    modal.cursor = i;
                }
            }
            KeyCode::End => {
                if let Some(modal) = self.commit_modal.as_mut() {
                    let chars: Vec<char> = modal.message.chars().collect();
                    let mut i = modal.cursor.min(chars.len());
                    while i < chars.len() && chars[i] != '\n' {
                        i += 1;
                    }
                    modal.cursor = i;
                }
            }
            KeyCode::Up | KeyCode::Down => {
                if let Some(modal) = self.commit_modal.as_mut() {
                    let chars: Vec<char> = modal.message.chars().collect();
                    let cur = modal.cursor.min(chars.len());
                    let line_start = chars[..cur]
                        .iter()
                        .rposition(|c| *c == '\n')
                        .map(|i| i + 1)
                        .unwrap_or(0);
                    let col = cur - line_start;
                    if key.code == KeyCode::Up {
                        if line_start > 0 {
                            let prev_end = line_start - 1;
                            let prev_start = chars[..prev_end]
                                .iter()
                                .rposition(|c| *c == '\n')
                                .map(|i| i + 1)
                                .unwrap_or(0);
                            modal.cursor = (prev_start + col).min(prev_end);
                        }
                    } else {
                        let next_start = chars[cur..]
                            .iter()
                            .position(|c| *c == '\n')
                            .map(|i| cur + i + 1);
                        if let Some(ns) = next_start {
                            let next_end = chars[ns..]
                                .iter()
                                .position(|c| *c == '\n')
                                .map(|i| ns + i)
                                .unwrap_or(chars.len());
                            modal.cursor = (ns + col).min(next_end);
                        }
                    }
                }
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

    // ---------- Diff / Result / Help 文本选择与复制 ----------

    fn pane_lines(&self, pane: TextPane) -> &Vec<String> {
        match pane {
            TextPane::Diff => &self.diff_lines,
            TextPane::Result => &self.result_lines,
            TextPane::Help => &self.help_lines,
        }
    }

    fn pane_view(&self, pane: TextPane) -> Option<Rect> {
        match pane {
            TextPane::Diff => self.diff_view,
            TextPane::Result => self.result_view,
            TextPane::Help => self.help_view,
        }
    }

    fn pane_scroll(&self, pane: TextPane) -> usize {
        match pane {
            TextPane::Diff => self.diff_scroll,
            TextPane::Result => self.result_scroll,
            TextPane::Help => self.help_scroll,
        }
    }

    fn pane_sel(&self, pane: TextPane) -> Option<DetailSelection> {
        match pane {
            TextPane::Diff => self.diff_sel,
            TextPane::Result => self.result_sel,
            TextPane::Help => self.help_sel,
        }
    }

    fn set_pane_sel(&mut self, pane: TextPane, sel: Option<DetailSelection>) {
        match pane {
            TextPane::Diff => self.diff_sel = sel,
            TextPane::Result => self.result_sel = sel,
            TextPane::Help => self.help_sel = sel,
        }
    }

    fn pane_label(pane: TextPane) -> &'static str {
        match pane {
            TextPane::Diff => "Diff 文本",
            TextPane::Result => "结果文本",
            TextPane::Help => "帮助文本",
        }
    }

    fn pane_selected_text(&self, pane: TextPane) -> Option<String> {
        sel_text(self.pane_lines(pane), self.pane_sel(pane))
    }

    fn pane_all_text(&self, pane: TextPane) -> String {
        self.pane_lines(pane)
            .iter()
            .map(|l| l.trim_end())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn copy_pane_selection(&mut self, pane: TextPane) -> bool {
        if let Some(text) = self.pane_selected_text(pane) {
            let chars = text.chars().count();
            self.copy_with_toast(&text, &format!("{}选区（{} 字）", Self::pane_label(pane), chars));
            true
        } else {
            false
        }
    }

    fn copy_pane_all(&mut self, pane: TextPane) {
        let text = self.pane_all_text(pane);
        if text.trim().is_empty() {
            self.show_toast(&format!("没有可复制的{}", Self::pane_label(pane)), theme::MUTED);
        } else {
            self.copy_with_toast(&text, Self::pane_label(pane));
        }
    }

    fn select_all_pane(&mut self, pane: TextPane) {
        let lines_len = self.pane_lines(pane).len();
        if lines_len == 0 {
            return;
        }
        let width = self
            .pane_view(pane)
            .map(|r| r.width as usize)
            .unwrap_or(1)
            .max(1);
        self.set_pane_sel(
            pane,
            Some(DetailSelection {
                anchor_line: 0,
                anchor_col: 0,
                focus_line: lines_len - 1,
                focus_col: width - 1,
            }),
        );
        self.pane_drag = None;
    }

    fn current_pane(&self) -> Option<TextPane> {
        match self.mode {
            Mode::Diff => Some(TextPane::Diff),
            Mode::Result => Some(TextPane::Result),
            Mode::Help => Some(TextPane::Help),
            _ => None,
        }
    }

    fn clear_pane_selection(&mut self, pane: TextPane) {
        self.set_pane_sel(pane, None);
        if matches!(self.pane_drag, Some((p, _)) if p == pane) {
            self.pane_drag = None;
        }
    }

    fn open_pane_text_context(&mut self, pane: TextPane, x: u16, y: u16) {
        let has_sel = self.pane_selected_text(pane).is_some();
        let has_lines = !self.pane_lines(pane).is_empty();
        let label = Self::pane_label(pane);
        let entries = vec![
            MenuEntry::header(label),
            MenuEntry::item(
                "复制选中文本",
                "Ctrl+C",
                MenuAction::PaneCopySelection(pane),
                has_sel,
                false,
                false,
            ),
            MenuEntry::item(
                "复制全部",
                "",
                MenuAction::PaneCopyAll(pane),
                has_lines,
                false,
                false,
            ),
            MenuEntry::item(
                "全选文本",
                "Ctrl+A",
                MenuAction::PaneSelectAll(pane),
                has_lines,
                false,
                false,
            ),
            MenuEntry::separator(),
            MenuEntry::item(
                "清除选择",
                "Esc",
                MenuAction::PaneClearSelection(pane),
                has_sel,
                false,
                false,
            ),
        ];
        let selected = entries.iter().position(|e| e.is_selectable()).unwrap_or(0);
        self.menu = Some(MenuState {
            kind: MenuKind::Context,
            title: label.to_string(),
            summary: if has_sel {
                format!("目标：已选中的{}", label)
            } else {
                format!("目标：{}面板", label)
            },
            entries,
            selected,
            scroll: 0,
            x,
            y,
            box_rect: Rect::default(),
            visible_rows: 8,
            ctx: None,
            pointer_x: x,
            pointer_y: y,
        });
        self.hover = None;
    }

    fn pane_pos_from_mouse(&self, pane: TextPane, x: u16, y: u16) -> Option<(usize, usize)> {
        let rect = self.pane_view(pane)?;
        if rect.width == 0 || rect.height == 0 {
            return None;
        }
        if !rect_contains(rect, x, y) {
            return None;
        }
        let lines_len = self.pane_lines(pane).len();
        if lines_len == 0 {
            return None;
        }
        let rel_line = (y.saturating_sub(rect.y)) as usize;
        let line = self.pane_scroll(pane) + rel_line;
        if line >= lines_len {
            return None;
        }
        let col = (x.saturating_sub(rect.x) as usize).min(rect.width as usize - 1);
        Some((line, col))
    }

    fn try_start_pane_drag(&mut self, x: u16, y: u16) -> bool {
        if self.busy || self.input.is_some() || self.menu.is_some() || self.picker.is_some() {
            return false;
        }
        let pane = match self.mode {
            Mode::Diff => TextPane::Diff,
            Mode::Result => TextPane::Result,
            Mode::Help => TextPane::Help,
            _ => return false,
        };
        let Some((line, col)) = self.pane_pos_from_mouse(pane, x, y) else { return false };
        self.set_pane_sel(
            pane,
            Some(DetailSelection {
                anchor_line: line,
                anchor_col: col,
                focus_line: line,
                focus_col: col,
            }),
        );
        self.pane_drag = Some((pane, false));
        self.hover = None;
        true
    }

    fn update_pane_drag(&mut self, x: u16, y: u16) {
        let Some((pane, _)) = self.pane_drag else { return };
        let Some((line, col)) = self.pane_pos_from_mouse(pane, x, y) else { return };
        if let Some(sel) = self.pane_sel(pane) {
            let mut new_sel = sel;
            new_sel.focus_line = line;
            new_sel.focus_col = col;
            self.set_pane_sel(pane, Some(new_sel));
            self.pane_drag = Some((pane, true));
        }
    }

    fn finish_pane_drag(&mut self) {
        let Some((pane, moved)) = self.pane_drag.take() else { return };
        if !moved && sel_range(self.pane_sel(pane)).is_none() {
            self.set_pane_sel(pane, None);
        }
    }

    fn toggle_diff_file_check(&mut self, idx: usize) {
        let Some(diff) = self.diff.as_ref() else { return };
        let Some(file) = diff.files.get(idx) else { return };
        let abs = diff.repo.abs_path.clone();
        let path = file.path.clone();
        self.toggle_commit_file(&abs, &path);
    }

    fn toggle_diff_all_checks(&mut self) {
        let Some(diff) = self.diff.as_ref() else { return };
        let abs = diff.repo.abs_path.clone();
        let files = diff.files.clone();
        let all = self.commit_all_selected_for(&abs, &files);
        self.set_commit_all(&abs, !all);
    }
}

fn sel_range(sel: Option<DetailSelection>) -> Option<(usize, usize, usize, usize)> {
    let sel = sel?;
    let mut a = (sel.anchor_line, sel.anchor_col);
    let mut b = (sel.focus_line, sel.focus_col);
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    if a == b {
        return None;
    }
    Some((a.0, a.1, b.0, b.1))
}

pub fn sel_cols_from(sel: Option<DetailSelection>, line_idx: usize, width: usize) -> Option<(usize, usize)> {
    let (sl, sc, el, ec) = sel_range(sel)?;
    if line_idx < sl || line_idx > el || width == 0 {
        return None;
    }
    let start = if line_idx == sl { sc } else { 0 };
    let end = if line_idx == el { ec + 1 } else { width };
    let start = start.min(width);
    let end = end.min(width);
    if start < end {
        Some((start, end))
    } else {
        None
    }
}

fn sel_text(lines: &[String], sel: Option<DetailSelection>) -> Option<String> {
    let (sl, sc, el, ec) = sel_range(sel)?;
    if lines.is_empty() {
        return None;
    }
    let last = el.min(lines.len() - 1);
    if sl > last {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    for i in sl..=last {
        let line = &lines[i];
        let start = if i == sl { sc } else { 0 };
        let end = if i == el { ec + 1 } else { usize::MAX };
        let mut col = 0usize;
        let mut piece = String::new();
        for ch in line.chars() {
            let w = UnicodeWidthChar::width(ch).unwrap_or(0);
            if w == 0 {
                if col > start && col <= end {
                    piece.push(ch);
                }
            } else if col + w > start && col < end {
                piece.push(ch);
            }
            col += w;
            if col >= end {
                break;
            }
        }
        out.push(piece.trim_end().to_string());
    }
    let text = out.join("\n");
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub fn picker_target_summary(targets: &[RepoInfo]) -> String {
    if targets.len() == 1 {
        targets[0].path.clone()
    } else {
        format!("已勾选 {} 个仓库", targets.len())
    }
}

fn expand_tilde(input: &str) -> String {
    if input == "~" {
        if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
            return home;
        }
    }
    if let Some(rest) = input.strip_prefix("~/").or_else(|| input.strip_prefix("~\\")) {
        if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
            return Path::new(&home).join(rest).to_string_lossy().into_owned();
        }
    }
    input.to_string()
}

fn resolve_dir_input(current_root: &str, raw: &str) -> Result<PathBuf, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("请输入目录路径".to_string());
    }
    let expanded = expand_tilde(raw);
    let p = Path::new(&expanded);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        Path::new(current_root).join(p)
    };
    match fs::metadata(&joined) {
        Ok(meta) if meta.is_dir() => fs::canonicalize(&joined)
            .map_err(|e| format!("无法访问目录：{}（{}）", joined.display(), e)),
        Ok(_) => Err(format!("不是目录：{}", joined.display())),
        Err(_) => Err(format!("目录不存在：{}", joined.display())),
    }
}

fn complete_dir_input(current_root: &str, raw: &str) -> Option<String> {
    if raw.is_empty() {
        let base = current_root.trim_end_matches(['/', '\\']);
        return Some(format!("{}/", base));
    }
    if raw == "~" {
        return Some("~/".to_string());
    }
    let expanded = expand_tilde(raw);
    let p = Path::new(&expanded);
    let base = if p.is_absolute() {
        p.to_path_buf()
    } else {
        Path::new(current_root).join(p)
    };
    let (parent, prefix) = if raw.ends_with('/') || raw.ends_with('\\') {
        (base.clone(), String::new())
    } else if let Some(name) = base.file_name() {
        (
            base.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from(".")),
            name.to_string_lossy().into_owned(),
        )
    } else {
        (base.clone(), String::new())
    };
    let rd = fs::read_dir(&parent).ok()?;
    let mut names: Vec<String> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let is_dir = match e.file_type() {
            Ok(t) if t.is_dir() => true,
            Ok(t) if t.is_symlink() => fs::metadata(e.path()).map(|m| m.is_dir()).unwrap_or(false),
            _ => false,
        };
        if !is_dir {
            continue;
        }
        if !prefix.starts_with('.') && name.starts_with('.') {
            continue;
        }
        if name.starts_with(&prefix) {
            names.push(name);
        }
    }
    if names.is_empty() {
        return None;
    }
    names.sort();
    let unique = names.len() == 1;
    let completed: String = if unique {
        names[0].clone()
    } else {
        let mut lcp: Vec<char> = names[0].chars().collect();
        for n in &names[1..] {
            let nc: Vec<char> = n.chars().collect();
            let mut k = 0;
            while k < lcp.len() && k < nc.len() && lcp[k] == nc[k] {
                k += 1;
            }
            lcp.truncate(k);
            if lcp.is_empty() {
                break;
            }
        }
        lcp.into_iter().collect()
    };
    if completed.is_empty() {
        return None;
    }
    let raw_prefix = match raw.rfind(['/', '\\']) {
        Some(i) => &raw[..=i],
        None => "",
    };
    let mut result = format!("{}{}", raw_prefix, completed);
    if unique {
        result.push('/');
    }
    Some(result)
}

fn char_to_byte(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

fn rect_contains(r: Rect, x: u16, y: u16) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}
