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
    actions, find_action, find_action_by_key,
    unavailable_reason, validate_action_arg, ActionDef,
};
use crate::acp;
use crate::clipboard::copy_text;
use crate::config::Config;
use crate::diff::load_file_diff;
use crate::discover::{map_pool, spawn_load_repos, DiscoverOptions, LoadMessage};
use crate::git::{commit_selected, load_remote_for, read_repo_status};
use crate::refs::{list_branches, list_commits, BranchList};
use crate::store::{RepoStore, SyncFilter};
use crate::text::PathDisplay;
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
    InputReset,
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
    PickerSlot(usize),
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
    SettingsSlot(usize),
    SettingsRefreshModels,
    SettingsClose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollArea {
    Confirm,
    List,
    DiffFiles,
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
    CommitPrompt,
    Concurrency,
    DefaultSort,
    DefaultSortDesc,
    DefaultDirtyOnly,
    PathDisplay,
    AutoRemote,
    AutoCheckUpdates,
    CheckUpdates,
    InstallUpdate,
    CopyReleaseUrl,
    SyncOutput,
    LowBandwidth,
    DimPopups,
    MenuShadow,
    Diagnostics,
}

impl SettingField {
    pub const ALL: [SettingField; 19] = [
        SettingField::AcpCommand,
        SettingField::AcpTimeout,
        SettingField::AcpModel,
        SettingField::CommitPrompt,
        SettingField::Concurrency,
        SettingField::DefaultSort,
        SettingField::DefaultSortDesc,
        SettingField::DefaultDirtyOnly,
        SettingField::PathDisplay,
        SettingField::AutoRemote,
        SettingField::AutoCheckUpdates,
        SettingField::CheckUpdates,
        SettingField::InstallUpdate,
        SettingField::CopyReleaseUrl,
        SettingField::SyncOutput,
        SettingField::LowBandwidth,
        SettingField::DimPopups,
        SettingField::MenuShadow,
        SettingField::Diagnostics,
    ];
    pub fn label(self) -> &'static str {
        match self {
            SettingField::AcpCommand => "ACP 命令",
            SettingField::AcpTimeout => "ACP 超时（秒）",
            SettingField::AcpModel => "AI 模型",
            SettingField::CommitPrompt => "AI 提交提示词",
            SettingField::Concurrency => "扫描并发数",
            SettingField::DefaultSort => "默认排序",
            SettingField::DefaultSortDesc => "默认排序方向",
            SettingField::DefaultDirtyOnly => "启动仅看改动",
            SettingField::PathDisplay => "文件路径显示",
            SettingField::AutoRemote => "自动获取远端",
            SettingField::AutoCheckUpdates => "自动检查更新",
            SettingField::CheckUpdates => "立即检查更新",
            SettingField::InstallUpdate => "安装更新",
            SettingField::CopyReleaseUrl => "复制发布链接",
            SettingField::SyncOutput => "同步更新",
            SettingField::LowBandwidth => "低带宽模式",
            SettingField::DimPopups => "大弹窗压暗背景",
            SettingField::MenuShadow => "菜单阴影",
            SettingField::Diagnostics => "渲染诊断",
        }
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
    HistoryName(crate::history::Operation, Box<PickerState>),
    PushTarget(Box<PickerState>),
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
    PathDisplay,
    Sync,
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
    History(history::HistoryAction),
    None,
    Toolbar(String),
    SortField(SortField),
    SortDir(bool),
    PathDisplay(PathDisplay),
    Sync(SyncFilter),
    ContextGit(ActionId),
    ContextOpenDiff,
    ContextRefresh,
    ContextCopyRel,
    ContextCopyAbs,
    ContextCopyRemote,
    DirToggleCollapse(String),
    DirOnly(String),
    DirSelect,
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
    },
    Dir {
        dir: String,
        repos: Vec<RepoInfo>,
        summary: String,
    },
    File {
        repo_abs: String,
        repo: Box<RepoInfo>,
        file: ChangedFile,
        display_path: String,
        from_diff: bool,
    },
}

impl ContextTarget {
    fn into_targets(self) -> Vec<RepoInfo> {
        match self {
            ContextTarget::Repo { targets, .. } => targets,
            ContextTarget::Dir { repos, .. } => repos,
            ContextTarget::File { repo, .. } => vec![*repo],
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
}

mod commit;
mod context;
mod diff;
mod history;
mod picker;
mod push;
mod settings;
mod pages;
pub use pages::*;

#[derive(Debug)]
pub enum AppEvent {
    UpdateChecked(Result<(crate::update::Release, Duration), &'static str>),
    UpdateProgress(u8),
    UpdateReady(Result<crate::update::Prepared, &'static str>),
    Load { seq: u64, msg: LoadMessage },
    BatchProgress { done: usize, total: usize },
    BatchDone { results: Vec<BatchResult> },
    RefreshComplete { seq: u64, request: u64, background: bool, repos: Vec<RepoInfo> },
    RemoteLoaded { seq: u64, remotes: Vec<(String, String)> },
    Branches { seq: u64, lists: Vec<BranchList> },
    PushRefs { seq: u64, lists: Vec<Result<crate::refs::PushRefs, String>> },
    Commits { seq: u64, skip: usize, result: Result<(Vec<crate::refs::CommitInfo>, bool), String> },
    DiffLoaded { seq: u64, result: FileDiff },
    HistoryLoaded { seq: u64, result: Result<(crate::diff::Revision, Vec<ChangedFile>), String> },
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
    pub files: Arc<[ChangedFile]>,
    pub message: String,
    pub cursor: usize,
    pub error: Option<String>,
    pub submitting: bool,
    pub generating: bool,
    pub gen_started: Option<Instant>,
    pub gen_elapsed_secs: u64,
    pub gen_cancel: Option<Arc<AtomicBool>>,
    pub return_mode: Mode,
    pub box_rect: Rect,
    pub msg_rect: Rect,
    pub file_scroll: usize,
    pub file_view_h: usize,
    pub file_cursor: usize,
    pub files_focused: bool,
    pub changes_truncated: bool,
}

pub struct App {
    pub last_frame: crate::display::FrameStats,
    pub diagnostics: bool,
    pub backdrop: Option<ratatui::buffer::Buffer>,
    pub store: RepoStore,
    pub root: String,
    pub opts: DiscoverOptions,
    pub concurrency: usize,
    pub config: Config,
    pub settings: SettingsState,
    pub update: crate::update::State,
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
    refresh_seq: u64,
    latest_refresh: HashMap<String, u64>,
    pub refresh_toast: Option<(String, Color)>,
    pub term_size: (u16, u16),
    pub diff_seq: u64,
    diff_cache: diff::DiffCache,
    pub picker_seq: u64,
    ai_seq: u64,
    pub quit: bool,
    pub toolbar_hidden: Vec<(String, String)>,
    pub sort_button_x: u16,
    pub more_button_x: u16,
    pub input_cursor_pos: Option<(u16, u16)>,
    pub scroll_drag: Option<ScrollArea>,
    pub toolbar_hidden_prefix: String,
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
                ("鼠标右键仓库/目录行", "打开上下文菜单，保持勾选和折叠状态。目录行只操作符合筛选的仓库"),
                ("Menu / Shift+F10 / m", "键盘打开当前行上下文菜单；菜单内 ↑↓/j/k、PgUp/PgDn、g/G、Enter、Esc"),
                ("右键详情/Diff 变更文件", "文件级菜单：查看 Diff、暂存、取消暂存、放弃改动、复制路径"),
                ("a / u", "全选当前可见仓库 / 清空选择"),
                ("鼠标滚轮 / 拖动滚动条", "滚动列表（不移动光标）"),
                ("工具栏按钮", "列表顶部单行自适应按钮；窄屏自动收进 [更多 ▾] 下拉菜单，排序按钮点击弹出下拉选择"),
                ("D 或工具栏 [仅改动]", "切换仅显示有改动/错误的仓库（过滤、仅看目录时自动展开）"),
                ("E 或工具栏 [仅差异]", "只看领先、落后或分叉的仓库，再按恢复之前的上游筛选。右键 Fetch 更新上游记录"),
                ("R 或工具栏 [上游]", "按当前分支与本地上游记录的差距筛选。↑ 领先、↓ 落后，均为提交数。目录行统计仓库数。用右键 Fetch 更新远端记录"),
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
                ("点击 ▸/▾ 或双击目录", "切换折叠，筛选期间自动展开"),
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
                ("@diff / @diverged / @synced", "有差距 / 双向分叉 / 已同步。分叉同时匹配领先和落后"),
                ("@noupstream / @unknown", "无上游 / 无法比较（游离 HEAD、上游引用缺失或读取失败）"),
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
                ("Enter 或 [打开 Enter]", "验证并切换目录，清空所有筛选和勾选后重新扫描"),
                ("Esc 或 [取消 Esc]", "取消切换，保持当前目录"),
            ],
        ),
        (
            "提交历史 Log",
            vec![
                ("L / 右键 Log / 批量 l", "浏览当前分支历史，多仓库先选仓库"),
                ("点击提交 / Enter", "只读查看提交详情、文件与 Diff，合并提交对比第一父提交"),
                ("右键提交 / m / F10", "对比 HEAD、复制哈希或标题、新建分支或标签、检出、撤销、拣选、重置。写操作确认后只作用于当前仓库"),
                ("+ / r / Esc", "再加载 30 条 / 刷新 / 返回上一级，y 复制提交哈希"),
            ],
        ),
        (
            "工作区 Diff",
            vec![
                ("d", "打开当前仓库 Diff；目录行打开首个有改动仓库"),
                ("点击详情中的变更文件", "直接打开该文件 Diff"),
                ("↑ / ↓ 或 k / j", "切换文件"),
                ("f / 完整文件", "切换全文与仅差异，保留增删高亮。历史 Diff 和区间对比同样支持"),
                ("[ / ]", "跳到上一处或下一处改动，到达边界后循环"),
                ("PgUp / PgDn", "滚动 diff 内容"),
                ("g / G", "滚动到顶部 / 底部"),
                ("鼠标点击 / 滚轮 / 拖动", "左侧滚动文件列表，右侧滚动差异正文。点击文件切换，右键打开文件菜单"),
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
                ("AI 提交提示词", "Enter 换行，Ctrl+U 清空，Ctrl+R 恢复默认，Ctrl+S 保存，Esc 放弃。自定义模板优先于历史风格。"),
                ("ACP 命令 / 超时 / 并发", "Enter 编辑后保存；模型和 ACP 配置在下一次 AI 生成提交信息时生效，默认排序/仅改动立即应用"),
                ("配置文件", "保存至 ~/.config/repo-git-manager/config.json（RGM_CONFIG 可覆盖路径）；RGM_ACP_COMMAND / RGM_ACP_TIMEOUT / RGM_CONCURRENCY 环境变量优先"),
                ("文件路径显示", "默认保留首尾。打开下拉菜单可选保留末尾、仅文件名或保留开头。右键复制路径可获取完整路径。"),
                ("设置弹窗操作", "↑↓ 选择 · Enter 编辑/切换 · Space 切换开关 · r 刷新模型列表 · Esc 关闭；支持鼠标点击、滚轮和按钮"),
                ("显示与性能", "同步更新默认对 ≥1 KiB 的帧发送 DEC 2026。低带宽模式将连续交互限制到 30 帧/秒并关闭装饰效果。危险确认始终压暗背景。"),
                ("安装更新", "按 , 进入设置，选择「立即检查更新」和「安装更新」。按 y 确认后下载并校验当前平台的正式版，替换程序，重启生效。自动检查每天一次。"),
                ("F12 或设置中的渲染诊断", "查看上一帧的输出量、同步标记和应用耗时。按 Esc 或点击关闭"),
            ],
        ),
        (
            "批量操作与刷新",
            vec![
                ("Enter", "打开批量操作菜单，优先使用全部已勾选仓库，包括被过滤隐藏的勾选项"),
                ("批量菜单 m", "提交目标仓库的全部改动，包括文件列表未显示或未勾选的文件"),
                ("列表或批量菜单 P", "选择远端、本地分支、目标分支，按 i 手输目标，← 返回上一步。确认映射与仓库后按 y 推送，Esc 取消。"),
                ("右键提交", "单个目标沿用已勾选文件，多个目标提交各仓库的全部改动"),
                ("右键菜单 / 批量操作", "支持 Fetch/Pull/Push/Status/Log/Add/Unstage/Commit/Stash/Discard/Clean/Checkout/Branch/Reset…"),
                ("详情勾选文件 / c", "在详情或 Diff 中勾选要提交的文件（默认全选），按 c 打开提交弹窗"),
                ("提交弹窗", "Tab 切换文件/输入，↑↓ 选择文件，Space 勾选，a 全选或取消全选，Enter 返回输入或换行，Ctrl+S 提交，Ctrl+G 调用 ACP AI 生成提交信息，Esc 取消"),
                ("AI 生成提交信息", "默认命令 opencode acp，可在设置中配置命令/模型/超时；只读权限自动允许，写/执行权限自动拒绝；生成中再按 Ctrl+G 取消"),
                ("切换分支 c", "列出所有目标的本地分支及可切换数量。r 刷新，i 手动输入。已在该分支或缺少该分支的仓库会跳过"),
                ("重置提交 r", "从第一个仓库读取最近 10 条提交，+ 加载更多，r 刷新，i 手动输入"),
                ("右键菜单操作", "目录操作限于当前筛选命中的仓库，包含折叠项。右键已勾选行作用于全部已勾选仓库"),
                ("f", "重新扫描全部仓库"),
                ("r", "刷新已勾选的仓库，未勾选时刷新当前行"),
                ("?", "打开/关闭帮助"),
                ("q 或 Ctrl+C", "退出（也可点工具栏 [退出]）"),
                ("结果 / 帮助视图", "顶部自适应按钮：翻页/顶部/底部/返回，窄屏收进 [更多 ▾]"),
            ],
        ),
    ]
}

impl App {
    pub fn new(root: String, opts: DiscoverOptions, config: Config) -> Self {
        let (tx, rx) = mpsc::channel();
        let concurrency = config.effective_concurrency();
        let mut store = RepoStore::new(root.clone(), opts.clone());
        store.set_sort(config.default_sort, Some(config.default_sort_desc));
        store.dirty_only = config.default_dirty_only;
        App {
            backdrop: None,
            last_frame: Default::default(),
            diagnostics: false,
            store,
            root,
            opts,
            concurrency,
            config,
            update: Default::default(),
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
            refresh_seq: 0,
            latest_refresh: HashMap::new(),
            refresh_toast: None,
            term_size: (120, 36),
            diff_seq: 0,
            diff_cache: Default::default(),
            picker_seq: 0,
            ai_seq: 0,
            quit: false,
            toolbar_hidden: Vec::new(),
            sort_button_x: 0,
            more_button_x: 0,
            input_cursor_pos: None,
            scroll_drag: None,
            toolbar_hidden_prefix: "toolbar".to_string(),
        }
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
        self.latest_refresh.clear();
        self.pending_remote.clear();
        self.refresh_toast = None;
        self.load_seq += 1;
        let seq = self.load_seq;
        self.set_status("正在扫描仓库…", theme::YELLOW);
        let root = self.root.clone();
        let opts = self.opts.clone();
        let concurrency = self.concurrency;
        let progress_interval = Duration::from_millis(if self.config.low_bandwidth { 250 } else { 100 });
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let (ltx, lrx) = mpsc::channel();
            let _handle = spawn_load_repos(root, opts, concurrency, ltx);
            let mut last_progress = Instant::now();
            while let Ok(msg) = lrx.recv() {
                if matches!(msg, LoadMessage::Progress { .. }) {
                    if last_progress.elapsed() < progress_interval { continue; }
                    last_progress = Instant::now();
                }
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

    fn current_repo(&self) -> Option<&RepoInfo> {
        let ListRow::Repo { index, .. } = self.rows.get(self.cursor)? else { return None };
        self.store.repos.get(*index)
    }

    pub fn rebuild_rows(&mut self) {
        if let Some(menu) = self.menu.as_mut().filter(|m| m.kind == MenuKind::Sync) {
            menu.entries = Self::sync_entries(&self.store);
        }
        let prev_key = self
            .cursor_key
            .clone()
            .or_else(|| self.rows.get(self.cursor).map(|r| r.key().to_string()));
        let old_rows = std::mem::replace(&mut self.rows, self.store.build_rows());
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
            if let Some(prev) = old_rows.get(self.cursor) {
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
            self.show_toast("筛选期间目录自动展开", theme::MUTED);
            return;
        }
        self.store.toggle_collapse(dir);
        self.rebuild_rows();
    }

    fn toggle_collapse_current(&mut self) {
        let Some(row) = self.current_row() else { return };
        match row {
            ListRow::Dir { dir, .. } => self.toggle_collapse_dir(&dir),
            ListRow::Repo { path, .. } => {
                if let Some(parent) = RepoStore::parent_dir_of_path(&path) {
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
                    self.toggle_collapse_dir(dir);
                } else if let Some(parent) = RepoStore::parent_dir_of_path(dir) {
                    self.move_to_dir(&parent);
                }
            }
            ListRow::Repo { path, .. } => {
                if let Some(parent) = RepoStore::parent_dir_of_path(path) {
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
            ListRow::Repo { index, .. } => {
                self.store.toggle_select(index);
            }
            ListRow::Dir { repos, .. } => {
                self.store.toggle_indices(&repos);
            }
        }
        self.rebuild_rows();
    }

    fn clear_filter_or_selection(&mut self) {
        if self.store.sync_filter != SyncFilter::All {
            self.store.set_sync_filter(SyncFilter::All);
            self.rebuild_rows();
            self.show_toast("已清除上游筛选", theme::MUTED);
        } else if self.store.dir_scope.is_some() {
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

    fn toggle_different(&mut self) {
        self.store.toggle_different();
        self.refresh_sync_filter();
    }

    fn refresh_sync_filter(&mut self) {
        self.rebuild_rows();
        let label = self.store.sync_filter.label();
        self.set_status(&format!("上游筛选 · {label} · 右键 Fetch 更新远端记录"), theme::ACCENT);
    }

    fn toggle_dirty_only(&mut self) {
        let on = self.store.toggle_dirty_only();
        self.rebuild_rows();
        self.show_toast(
            if on { "仅显示有改动/错误的仓库" } else { "已关闭仅改动" },
            theme::ACCENT,
        );
    }

    fn toggle_collapse_all(&mut self) {
        if self.store.filter_active() {
            self.show_toast("筛选期间目录自动展开", theme::MUTED);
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
        vec![
            ("filter".to_string(), "过滤 /".to_string(), false, false),
            (
                "different".to_string(),
                "仅差异 E".to_string(),
                self.store.sync_filter == SyncFilter::Different,
                false,
            ),
            (
                "dirty".to_string(),
                "仅改动 D".to_string(),
                self.store.dirty_only,
                false,
            ),
            (
                "sync".to_string(),
                "上游 R ▾".to_string(),
                !matches!(self.store.sync_filter, SyncFilter::All | SyncFilter::Different)
                    || self.menu.as_ref().is_some_and(|m| m.kind == MenuKind::Sync),
                false,
            ),
            (
                "sort".to_string(),
                format!("排序 {} ▾", self.store.sort.label()),
                self.menu.as_ref().map(|m| m.kind == MenuKind::Sort).unwrap_or(false),
                false,
            ),
            ("diff".to_string(), "Diff d".to_string(), false, false),
            ("log".to_string(), "历史 L".to_string(), false, false),
            ("select_all".to_string(), "全选 a".to_string(), false, false),
            (
                "clear".to_string(),
                if self.store.sync_filter != SyncFilter::All {
                    "清上游筛选 Esc".to_string()
                } else if self.store.has_filter() || self.store.dir_scope.is_some() {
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
            ("batch".to_string(), "批量 Enter".to_string(), false, false),
            ("settings".to_string(), "设置 ,".to_string(), false, false),
            ("help".to_string(), "帮助 ?".to_string(), false, false),
        ]
    }

    pub fn dispatch_toolbar(&mut self, key: &str) {
        if self.busy {
            return;
        }
        match key {
            "filter" => self.open_filter_input(),
            "different" => self.toggle_different(),
            "sync" => self.open_sync_popup(),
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
            "log" => self.trigger_batch_action(find_action(ActionId::Log).unwrap()),
            "batch" => self.open_batch_menu(),
            "settings" => self.open_settings(),
            "help" => self.open_help(),
            "quit" => self.quit = true,
            "sort_dir" => self.toggle_sort_dir(),
            _ => {}
        }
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
        self.store.set_sync_filter(SyncFilter::All);
        self.store.selection.clear();
        self.pending_remote.clear();
        self.mode = Mode::List;
        self.menu = None;
        self.picker = None;
        self.diff = None;
        self.result = None;
        self.confirm = None;
        self.batch.selected = 0;
        self.batch.scroll = 0;
        self.clear_detail_selection();
        self.hover = None;
        self.toast = None;
        self.scroll_drag = None;
        self.diff_seq += 1;
        self.diff_cache = Default::default();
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
        if matches!(self.input.as_ref().map(|i| &i.purpose), Some(InputPurpose::HistoryName(..))) {
            return self.submit_history_name();
        }
        if matches!(self.input.as_ref().map(|i| &i.purpose), Some(InputPurpose::PushTarget(_))) {
            return self.submit_push_target();
        }
        let Some(input) = self.input.clone() else { return };
        match &input.purpose {
            InputPurpose::PushTarget(_) | InputPurpose::HistoryName(..) => unreachable!(),
            InputPurpose::OpenRoot => {
                let raw = input.value.trim().to_string();
                match resolve_dir_input(&self.root, &raw) {
                    Err(e) => {
                        self.set_input_error(&format!("{}（Esc 取消）", e));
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
                    SettingField::CommitPrompt => {
                        let mut cfg = self.config.clone();
                        cfg.commit_prompt = if raw == acp::DEFAULT_PROMPT { String::new() } else { raw };
                        if let Err(e) = cfg.save() { return self.set_input_error(&e); }
                        self.config = cfg;
                        self.input = None;
                        return self.show_toast("AI 提交提示词已保存", theme::GREEN);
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
            InputPurpose::PushTarget(picker) | InputPurpose::HistoryName(_, picker) => self.picker = Some(*picker),
            InputPurpose::OpenRoot | InputPurpose::SettingText { .. } => {}
            InputPurpose::Filter => {
                self.store.set_filter("");
                self.rebuild_rows();
                self.set_status("已清除过滤", theme::MUTED);
            }
            InputPurpose::Prompt { return_mode, .. } => {
                self.mode = return_mode;
            }
        }
    }

    fn sync_entries(store: &RepoStore) -> Vec<MenuEntry> {
        SyncFilter::OPTIONS.into_iter().zip(store.sync_counts()).enumerate()
            .map(|(i, ((filter, label, token), count))| {
                MenuEntry::item(
                    &format!("{}. {} ({})", i + 1, label, count), token,
                    MenuAction::Sync(filter), true, false, filter == store.sync_filter,
                )
            }).collect()
    }

    fn open_sync_popup(&mut self) {
        let x = self.hit_regions.iter()
            .find(|r| matches!(&r.id, HitId::Toolbar(key) if key == "sync"))
            .map_or(self.more_button_x, |r| r.rect.x);
        let entries = Self::sync_entries(&self.store);
        let selected = entries.iter().position(|e| e.active).unwrap_or(0);
        self.menu = Some(MenuState {
            kind: MenuKind::Sync,
            title: "上游差距 · 本地记录".into(),
            summary: String::new(),
            entries, selected, scroll: 0, x, y: 2,
            box_rect: Rect::default(), visible_rows: SyncFilter::OPTIONS.len(), ctx: None,
        });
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
        let buttons = (prefix == "toolbar").then(|| self.toolbar_buttons_list());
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
                    buttons.as_ref().is_some_and(|items| items.iter().any(|(k, _, active, _)| k == key && *active)),
                )
            })
            .collect();
        let x = self.more_button_x;
        let y = self.hit_regions.iter().find(|r| r.rect.x == x && matches!(r.id,
            HitId::HelpBtn("more") | HitId::ResultBtn("more") | HitId::DiffBtn("more")))
            .map_or(2, |r| r.rect.bottom());
        self.menu = Some(MenuState {
            kind: MenuKind::Overflow,
            title: title.to_string(),
            summary: String::new(),
            entries,
            selected: 0,
            scroll: 0,
            x,
            y,
            box_rect: Rect::default(),
            visible_rows: 8,
            ctx: None,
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
        let ctx = self.menu.take().and_then(|m| m.ctx);
        self.execute_menu_action(entry.action, ctx);
    }

    fn execute_menu_action(&mut self, action: MenuAction, ctx: Option<ContextTarget>) {
        match action {
            MenuAction::History(action) => self.history_action(action),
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
            MenuAction::Sync(filter) => {
                self.store.set_sync_filter(filter);
                self.refresh_sync_filter();
            }
            MenuAction::PathDisplay(mode) => {
                self.config.path_display = mode;
                self.persist_config(&format!("文件路径显示：{}", mode.label()));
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
                    let targets = ctx.into_targets();
                    if action_id == ActionId::Commit && targets.len() == 1 {
                        self.open_commit_modal_for(&targets[0], Mode::List);
                        return;
                    }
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
                    self.refresh_targets(ctx.into_targets());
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
                    let targets = ctx.into_targets();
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
            MenuAction::DirSelect => {
                let Some(ContextTarget::Dir { repos, .. }) = ctx else { return };
                self.store.toggle_group(&repos);
                self.rebuild_rows();
                self.set_status(&format!("已勾选 {} 个仓库", self.store.selection.len()), theme::ACCENT);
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
                    repo_abs,
                    file,
                    from_diff,
                    ..
                }) = ctx
                {
                    if from_diff && self.mode == Mode::Diff {
                        self.select_diff_file_by_path(&file.path);
                    } else {
                        self.enter_diff_for(&repo_abs, Some(&file.path));
                    }
                }
            }
            MenuAction::FileAction(_) if self.in_history_diff() => {}
            MenuAction::FileAction(action_id) => {
                if let Some(ContextTarget::File {
                    repo, file, ..
                }) = ctx
                {
                    let Some(def) = find_action(action_id) else { return };
                    if def.destructive {
                        self.open_confirm(action_id, file.path.clone(), vec![*repo], false);
                    } else {
                        self.execute_batch(action_id, &file.path, vec![*repo], false);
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
        sel_range(self.detail_sel)
    }

    pub fn detail_selected_cols(&self, line_idx: usize, width: usize) -> Option<(usize, usize)> {
        sel_cols_from(self.detail_sel, line_idx, width)
    }

    pub fn detail_selected_text(&self) -> Option<String> {
        sel_text(&self.detail_lines, self.detail_sel)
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
                self.open_detail_diff(idx);
            }
        }
    }

    fn open_batch_menu(&mut self) {
        if self.rows.is_empty() {
            self.show_toast("没有可操作的仓库", theme::MUTED);
            return;
        }
        self.mode = Mode::Batch;
        self.toast = None;
        self.batch.selected = 0;
        self.batch.scroll = 0;
        self.hover = None;
    }

    fn open_help(&mut self) {
        self.mode = Mode::Help;
        self.toast = None;
        self.help_scroll = 0;
        self.help_view_h = 10;
        self.help_sel = None;
        self.pane_drag = None;
        self.hover = None;
    }

    fn open_confirm(&mut self, action: ActionId, arg: String, targets: Vec<RepoInfo>, skip_unavailable: bool) {
        self.confirm = Some(ConfirmState {
            history: None,
            prechecked: Vec::new(),
            origin: self.mode,
            scroll: 0,
            max_scroll: 0,
            view_h: 1,
            action,
            arg,
            targets,
            skip_unavailable,
        });
        self.mode = Mode::Confirm;
        self.toast = None;
        self.hover = None;
    }

    fn confirm_yes(&mut self) {
        if matches!(self.update.install, crate::update::Install::Confirm(_)) {
            self.start_install();
            return;
        }
        let Some(confirm) = self.confirm.take() else { return };
        self.mode = Mode::List;
        if let Some(history) = confirm.history {
            return self.execute_history(history.1, confirm.targets[0].clone());
        }
        self.start_batch(confirm.action, &confirm.arg, confirm.targets, confirm.skip_unavailable, confirm.prechecked);
    }

    fn confirm_no(&mut self) {
        if matches!(self.update.install, crate::update::Install::Confirm(_)) {
            self.update.install = crate::update::Install::Idle;
            self.mode = Mode::Settings;
            self.hover = None;
            return;
        }
        if let Some(confirm) = self.confirm.take() {
            self.mode = confirm.origin;
            if let Some(history) = confirm.history { self.picker = Some(history.0); }
            self.hover = None;
        }
    }

    fn execute_action_flow(&mut self, action_id: ActionId, targets: Vec<RepoInfo>, skip_unavailable: bool) {
        if targets.is_empty() {
            self.show_toast("没有可操作的仓库", theme::MUTED);
            return;
        }
        match action_id {
            ActionId::Log => {
                let kind = if targets.len() == 1 { PickerKind::History(0) } else { PickerKind::HistoryRepos };
                self.open_picker(kind, action_id, targets, true);
            }
            ActionId::Push => self.open_picker(PickerKind::Push, action_id, targets, true),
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
        let targets = self.store.targets_for(self.rows.get(self.cursor));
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
        self.start_batch(action_id, arg, targets, skip_unavailable, Vec::new());
    }

    fn start_batch(&mut self, action_id: ActionId, arg: &str, targets: Vec<RepoInfo>, skip_unavailable: bool, prechecked: Vec<Option<String>>) {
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
        self.begin_results(action_id, title, total);
        self.set_status(&format!("正在执行 {}（0/{}）…", def.title, total), theme::YELLOW);
        let tx = self.tx.clone();
        let arg_owned = arg.to_string();
        std::thread::spawn(move || {
            let progress_tx = tx.clone();
            let progress = move |done: usize, total: usize| {
                let _ = progress_tx.send(AppEvent::BatchProgress { done, total });
            };
            let results = crate::actions::run_batch(
                &targets,
                &def,
                &arg_owned,
                skip_unavailable,
                &prechecked,
                Some(&progress),
            );
            let _ = tx.send(AppEvent::BatchDone { results });
        });
    }

    fn begin_results(&mut self, action_id: ActionId, title: String, total: usize) {
        self.result = Some(ResultState {
            action: action_id,
            title,
            results: Vec::new(),
            counts: (0, 0, 0),
            width: 0,
            wrapped: Vec::new(),
            total,
            done: 0,
            executing: true,
        });
        self.mode = Mode::Result;
        self.busy = true;
        self.result_scroll = 0;
        self.result_sel = None;
        self.result_lines.clear();
        self.result_view = None;
        self.pane_drag = None;
        self.hover = None;
    }

    fn spawn_refresh(&mut self, targets: Vec<RepoInfo>, toast: Option<(String, Color)>) {
        if targets.is_empty() {
            return;
        }
        let root = self.root.clone();
        let tx = self.tx.clone();
        let concurrency = self.concurrency;
        let seq = self.load_seq;
        self.refresh_seq += 1;
        let request = self.refresh_seq;
        for repo in &targets {
            self.latest_refresh.insert(repo.abs_path.clone(), request);
        }
        let background = toast.is_none();
        if toast.is_some() {
            self.refresh_toast = toast;
        }
        std::thread::spawn(move || {
            let repos = map_pool(&targets, concurrency, |repo, _| read_repo_status(&root, &repo.abs_path));
            let _ = tx.send(AppEvent::RefreshComplete { seq, request, background, repos });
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
        let targets = self.store.targets_for(self.rows.get(self.cursor));
        self.refresh_targets(targets);
    }

    // ---------- 事件处理 ----------

    pub fn tick(&mut self) -> bool {
        let mut changed = false;
        if self.config.auto_check_updates && self.update.can_check() && self.update.next_check.is_some_and(|due| Instant::now() >= due) {
            self.check_updates(false);
            changed = true;
        }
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
        if let Some(modal) = self.commit_modal.as_mut() {
            if let Some(started) = modal.gen_started {
                let secs = started.elapsed().as_secs();
                if secs != modal.gen_elapsed_secs {
                    modal.gen_elapsed_secs = secs;
                    changed = true;
                }
            }
        }
        changed
    }

    fn handle_app_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::UpdateChecked(result) => self.finish_update_check(result),
            AppEvent::UpdateProgress(percent) => self.update.install = crate::update::Install::Downloading(percent),
            AppEvent::UpdateReady(result) => self.finish_install(result),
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
                    self.load_done = self.load_done.max(done);
                    self.load_total = total;
                    self.set_status(&format!("正在加载仓库状态… {}/{}", self.load_done, total), theme::YELLOW);
                }
                LoadMessage::Done { repos, .. } => {
                    self.loading = false;
                    self.scanning = false;
                    let n = repos.len();
                    self.load_done = n;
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
                    if done <= result.done { return; }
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
                let affected: HashSet<String> = results
                    .iter()
                    .filter(|r| !r.skipped)
                    .map(|r| r.repo_abs.clone())
                    .collect();
                if let Some(result) = self.result.as_mut() {
                    result.results = results;
                    result.counts = (ok, fail, skipped);
                    result.width = 0;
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
                if matches!(action_id, ActionId::Status | ActionId::Log) || affected.is_empty() {
                    self.set_status(&format!("{}: {}", title, parts.join(" · ")), color);
                    return;
                }
                if targets.is_empty() {
                    self.show_toast(&msg, color);
                } else {
                    self.set_status(&format!("{}: {}（刷新状态中…）", title, parts.join(" · ")), color);
                    self.spawn_refresh(targets, Some((msg, color)));
                }
            }
            AppEvent::RefreshComplete { seq, request, background, repos } => {
                if seq != self.load_seq {
                    return;
                }
                let mut updated: HashMap<_, _> = repos.into_iter().filter(|r| {
                    self.latest_refresh.get(&r.abs_path) == Some(&request)
                }).map(|r| (r.abs_path.clone(), r)).collect();
                if updated.is_empty() { return; }
                for path in updated.keys() { self.latest_refresh.remove(path); }
                let refresh_diff = self.diff.as_ref().is_some_and(|d| updated.contains_key(&d.repo.abs_path));
                for slot in &mut self.store.repos {
                    if let Some(mut fresh) = updated.remove(&slot.abs_path) {
                        fresh.remote = std::mem::take(&mut slot.remote);
                        fresh.remote_loaded = slot.remote_loaded;
                        *slot = fresh;
                    }
                }
                self.prune_commit_selections();
                self.rebuild_rows();
                if self.latest_refresh.is_empty() {
                    if let Some((msg, color)) = self.refresh_toast.take() {
                        if self.mode == Mode::Result {
                            self.set_status(&msg, color);
                        } else {
                            self.show_toast(&msg, color);
                        }
                    }
                }
                if refresh_diff { self.refresh_open_diff(background); }
                self.maybe_load_cursor_remote();
            }
            AppEvent::RemoteLoaded { seq, remotes } => {
                if seq != self.load_seq { return; }
                let mut remotes: HashMap<_, _> = remotes.into_iter().collect();
                self.refresh_context_menu_entries(&remotes);
                for path in remotes.keys() {
                    self.pending_remote.remove(path);
                }
                for slot in &mut self.store.repos {
                    if let Some(remote) = remotes.remove(&slot.abs_path) {
                        slot.remote = remote;
                        slot.remote_loaded = true;
                    }
                }
            }
            AppEvent::PushRefs { seq, lists } => {
                if let Some(p) = self.picker.as_mut().filter(|p| p.seq == seq && p.kind == PickerKind::Push) {
                    p.set_push_refs(lists);
                }
            }
            AppEvent::Branches { seq, lists } => {
                if let Some(p) = self.picker.as_mut().filter(|p| p.seq == seq && p.kind == PickerKind::Branch) {
                    p.set_branches(lists);
                }
            }
            AppEvent::Commits { seq, skip, result } => {
                let Some(p) = self.picker.as_mut() else { return };
                let history = matches!(p.kind, PickerKind::History(_));
                if p.seq != seq || (!history && p.kind != PickerKind::Commit) {
                    return;
                }
                p.loading = false;
                p.loading_more = false;
                let path = p.primary_path.clone();
                match result {
                    Ok((commits, has_more)) => {
                        if skip == 0 {
                            p.items.clear();
                            p.merges.clear();
                        }
                        for c in commits {
                            if c.merge { p.merges.insert(p.items.len()); }
                            p.items.push(PickerItem {
                                label: format!("{} {}", c.short, c.subject),
                                hint: format!("{} · {}", c.date, c.author),
                                active: false,
                                disabled: false,
                                reason: String::new(),
                                value: c.hash,
                            });
                        }
                        p.has_more = has_more;
                        p.error = None;
                        let count = p.items.len();
                        p.summary = if history {
                            let more = if has_more { "+" } else { "" };
                            format!("{count} 条{more} · {path} · 右键/m 操作 · Enter 查看 Diff")
                        } else {
                            format!(
                                "目标：{} · 列表来自 {}（已加载 {} 条，{}）",
                                picker_target_summary(&p.targets), path, count,
                                if has_more { "可加载更多" } else { "已全部加载" }
                            )
                        };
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
                            p.empty_text = if history { format!("读取提交失败：{e}") } else { format!("读取提交失败：{}（按 i 手动输入 ref）", e) };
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
            AppEvent::DiffLoaded { seq, result } => self.finish_diff(seq, result),
            AppEvent::HistoryLoaded { seq, result } => self.finish_history(seq, result),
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
                if self.ai_seq != seq || !self.commit_modal.as_ref().is_some_and(|m| m.generating) {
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
        let Some(ListRow::Repo { index, .. }) = self.rows.get(self.cursor) else { return };
        let repo = &self.store.repos[*index];
        if !repo.remote_loaded && self.pending_remote.insert(repo.abs_path.clone()) {
            self.load_remotes(vec![repo.abs_path.clone()]);
        }
    }

    pub fn minimum_size(&self) -> (u16, u16) {
        match self.mode {
            Mode::Commit => (44, 16),
            Mode::Confirm if self.confirm.as_ref().is_some_and(|c| c.history.is_some()) => (30, 10),
            Mode::Confirm => (38, 10),
            Mode::Settings => (30, 13),
            _ => (30, 10),
        }
    }

    pub fn too_small(&self) -> bool {
        let (width, height) = self.minimum_size();
        self.term_size.0 < width || self.term_size.1 < height
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind != crossterm::event::KeyEventKind::Press
            && key.kind != crossterm::event::KeyEventKind::Repeat
        {
            return;
        }
        if self.diagnostics {
            if matches!(key.code, KeyCode::Esc | KeyCode::F(12) | KeyCode::Char('q')) {
                self.diagnostics = false;
            }
            return;
        }
        if key.code == KeyCode::F(12) && key.kind == crossterm::event::KeyEventKind::Press {
            self.diagnostics = true;
            self.scroll_drag = None;
            self.detail_dragging = false;
            self.detail_pending_click = None;
            self.pane_drag = None;
            return;
        }
        if self.busy || self.commit_modal.as_ref().is_some_and(|m| m.submitting) {
            return;
        }
        if self.too_small() {
            match key.code {
                KeyCode::Char('c' | 'd') if key.modifiers.contains(KeyModifiers::CONTROL) => self.quit = true,
                KeyCode::Char('q') if self.mode == Mode::List && self.input.is_none() => self.quit = true,
                KeyCode::Esc if self.picker.is_some() => self.handle_picker_key(key),
                KeyCode::Esc if self.input.is_some() => self.cancel_input(),
                KeyCode::Esc if self.mode == Mode::Confirm => self.confirm_no(),
                KeyCode::Esc if self.mode == Mode::Commit => self.close_commit_modal(),
                KeyCode::Esc if self.mode == Mode::Settings => self.close_settings(),
                _ => {}
            }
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
            KeyCode::Char('y') if self.picker.as_ref().is_some_and(|p| matches!(p.kind, PickerKind::History(_))) => {
                self.menu = None;
                self.history_action(history::HistoryAction::Hash);
            }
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
            KeyCode::Char(c @ '1'..='9') => {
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

    pub fn editing_prompt(&self) -> bool {
        matches!(self.input.as_ref().map(|i| &i.purpose), Some(InputPurpose::SettingText { field: SettingField::CommitPrompt }))
    }

    fn reset_prompt(&mut self) {
        if self.editing_prompt() {
            let input = self.input.as_mut().unwrap();
            input.value = acp::DEFAULT_PROMPT.into();
            input.cursor = input.value.chars().count();
            input.error = None;
        }
    }

    pub fn handle_paste(&mut self, text: &str) {
        if self.busy || self.too_small() || self.diagnostics || self.menu.is_some() || self.picker.is_some() { return; }
        let multiline = self.editing_prompt() || self.mode == Mode::Commit;
        let mut text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
        if !multiline { text = text.replace('\n', " "); }
        text.retain(|c| c == '\n' || !c.is_control());
        let (value, cursor) = if let Some(i) = &mut self.input {
            i.error = None;
            (&mut i.value, &mut i.cursor)
        } else if let Some(m) = self.commit_modal.as_mut().filter(|m| !m.files_focused && !m.submitting && !m.generating) {
            m.error = None;
            (&mut m.message, &mut m.cursor)
        } else { return };
        value.insert_str(char_to_byte(value, *cursor), &text);
        *cursor += text.chars().count();
        self.on_input_changed();
    }

    fn handle_input_key(&mut self, key: KeyEvent) {
        if self.editing_prompt() {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                KeyCode::Char('s' | 'S') if ctrl => return self.submit_input(),
                KeyCode::Char('r' | 'R') if ctrl => return self.reset_prompt(),
                KeyCode::Enter | KeyCode::Char('\n') => return self.handle_paste("\n"),
                KeyCode::Home | KeyCode::End | KeyCode::Up | KeyCode::Down => {
                    let input = self.input.as_mut().unwrap();
                    input.cursor = line_cursor(&input.value, input.cursor, key.code);
                    return;
                }
                _ => {}
            }
        }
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
            KeyCode::Char('E') => self.toggle_different(),
            KeyCode::Char('R') => self.open_sync_popup(),
            KeyCode::Char('s') => self.cycle_sort(),
            KeyCode::Char('S') => self.toggle_sort_dir(),
            KeyCode::Char('Z') => {
                if self.store.filter_active() {
                    self.show_toast("筛选期间目录自动展开", theme::MUTED);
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
            KeyCode::Char('L') => self.dispatch_toolbar("log"),
            KeyCode::Char('c') => self.open_commit_modal_current(),
            KeyCode::Char('P') => self.trigger_batch_action(find_action(ActionId::Push).unwrap()),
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
                self.hover = None;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if self.batch.selected > 0 {
                    self.batch.selected -= 1;
                }
                self.batch.ensure_visible(action_list.len());
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.batch.selected + 1 < action_list.len() {
                    self.batch.selected += 1;
                }
                self.batch.ensure_visible(action_list.len());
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
                self.close_result();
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

    fn close_result(&mut self) {
        self.result = None;
        self.mode = if self.diff.is_some() { Mode::Diff } else { Mode::List };
        self.result_sel = None;
        self.result_lines.clear();
        self.result_view = None;
        self.hover = None;
    }

    fn result_scroll_by(&mut self, delta: isize) {
        let next = (self.result_scroll as isize + delta).clamp(0, self.result_max_scroll as isize) as usize;
        self.result_scroll = next;
    }

    fn handle_confirm_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => return self.confirm_yes(),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => return self.confirm_no(),
            _ => {}
        }
        let Some(c) = self.confirm.as_mut() else { return };
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => c.scroll = c.scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => c.scroll = (c.scroll + 1).min(c.max_scroll),
            KeyCode::PageUp => c.scroll = c.scroll.saturating_sub(c.view_h),
            KeyCode::PageDown => c.scroll = (c.scroll + c.view_h).min(c.max_scroll),
            KeyCode::Home | KeyCode::Char('g') => c.scroll = 0,
            KeyCode::End | KeyCode::Char('G') => c.scroll = c.max_scroll,
            _ => {}
        }
    }

    // ---------- 鼠标 ----------

    pub fn handle_mouse(&mut self, mouse: MouseEvent) -> bool {
        if self.diagnostics {
            if matches!(mouse.kind, MouseEventKind::Down(_)) {
                self.diagnostics = false;
                return true;
            }
            return false;
        }
        if self.too_small() { return false; }
        let x = mouse.column;
        let y = mouse.row;
        match mouse.kind {
            MouseEventKind::Moved => return self.handle_mouse_move(x, y),
            MouseEventKind::Down(MouseButton::Left) => self.handle_left_down(x, y),
            MouseEventKind::Down(MouseButton::Right) => self.handle_right_down(x, y),
            MouseEventKind::Up(_) => {
                self.scroll_drag = None;
                if !self.detail_dragging && self.pane_drag.is_none() { return false; }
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
                } else {
                    return false;
                }
            }
            MouseEventKind::ScrollUp => self.handle_scroll(x, y, -3),
            MouseEventKind::ScrollDown => self.handle_scroll(x, y, 3),
            _ => return false,
        }
        true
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

    fn handle_mouse_move(&mut self, x: u16, y: u16) -> bool {
        if self.detail_dragging {
            return false;
        }
        let hit = self.hit_at(x, y).filter(|id| self.menu.is_none() || matches!(id, HitId::MenuItem(_)));
        let mut moved = false;
        if let Some(menu) = self.menu.as_mut() {
            if let Some(HitId::MenuItem(idx)) = &hit {
                if let Some(e) = menu.entries.get(*idx) {
                    if e.is_selectable() {
                        moved |= menu.selected != *idx;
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
            Some(HitId::SettingsSlot(i)) => Some(HitId::SettingsSlot(*i)),
            Some(HitId::SettingsRefreshModels) => Some(HitId::SettingsRefreshModels),
            Some(HitId::SettingsClose) => Some(HitId::SettingsClose),
            Some(HitId::InputConfirm) => Some(HitId::InputConfirm),
            Some(HitId::InputReset) => Some(HitId::InputReset),
            Some(HitId::InputCancel) => Some(HitId::InputCancel),
            Some(HitId::BatchBack) => Some(HitId::BatchBack),
            Some(HitId::BatchItem(i)) => Some(HitId::BatchItem(*i)),
            Some(HitId::ConfirmYes) => Some(HitId::ConfirmYes),
            Some(HitId::ConfirmNo) => Some(HitId::ConfirmNo),
            Some(HitId::PickerSlot(i)) => Some(HitId::PickerSlot(*i)),
            Some(HitId::MenuItem(i)) => Some(HitId::MenuItem(*i)),
            Some(HitId::Toast) => Some(HitId::Toast),
            _ => None,
        };
        let changed = self.hover != new_hover || moved;
        self.hover = new_hover;
        changed
    }

    fn handle_left_down(&mut self, x: u16, y: u16) {
        // Toast 点击隐藏
        if let Some(HitId::Toast) = self.hit_at(x, y) {
            self.toast = None;
            return;
        }
        if self.mode == Mode::Commit && self.menu.is_none() {
            let hit = self.hit_at(x, y);
            if self.commit_modal.as_ref().is_some_and(|m| m.submitting || (m.generating && !matches!(hit, Some(HitId::CommitCancel | HitId::CommitAi)))) {
                return;
            }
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
                Some(HitId::CommitAi) if self.commit_modal.as_ref().is_some_and(|m| m.generating) => self.cancel_ai_generation(),
                Some(HitId::CommitAi) => self.start_ai_commit(),
                Some(HitId::CommitSubmit) => self.submit_commit_modal(),
                Some(HitId::CommitCancel) => self.close_commit_modal(),
                Some(HitId::CommitInput) => {
                    if let Some(m) = &mut self.commit_modal { m.files_focused = false; }
                }
                _ => {}
            }
            return;
        }
        if let Some(HitId::ScrollBar(area)) = self.hit_at(x, y) {
            if self.menu.is_none() || area == ScrollArea::Menu {
                self.scroll_drag = Some(area);
                self.drag_scroll(area, y);
                return;
            }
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
            self.menu = None;
            self.hover = None;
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
                Some(HitId::PickerSlot(slot)) => {
                    let Some(p) = self.picker.as_mut() else { return };
                    let idx = p.scroll + slot;
                    if p.items.get(idx).is_some_and(|it| !it.disabled) {
                        p.selected = idx;
                        self.hover = None;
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
                Some(HitId::InputReset) => self.reset_prompt(),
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
                Some(HitId::SettingsSlot(slot)) => {
                    let idx = self.settings.scroll + slot;
                    let Some(&field) = SettingField::ALL.get(idx) else { return };
                    if self.setting_disabled(field) {
                        return;
                    }
                    self.settings.selected = idx;
                    self.hover = None;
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
            Some(HitId::DetailFile(idx)) => self.open_detail_diff(idx),
            Some(HitId::DetailCheck(idx)) => {
                let Some(repo) = self.current_repo() else { return };
                if let Some(file) = repo.changes.get(idx) {
                    let abs = repo.abs_path.clone();
                    let path = file.path.clone();
                    self.toggle_commit_file(&abs, &path);
                }
            }
            Some(HitId::DetailAction(key)) => {
                let Some(repo) = self.current_repo().cloned() else { return };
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
                self.hover = None;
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

    fn open_detail_diff(&mut self, idx: usize) {
        let Some(repo) = self.current_repo() else { return };
        let Some(file) = repo.changes.get(idx) else { return };
        self.enter_diff_for(&repo.abs_path.clone(), Some(&file.path.clone()));
    }

    fn open_detail_file_context(&mut self, idx: usize, x: u16, y: u16) {
        let Some(repo) = self.current_repo() else { return };
        let Some(file) = repo.changes.get(idx).cloned() else { return };
        self.open_file_context(repo.clone(), file, false, x, y);
    }

    fn open_diff_file_context(&mut self, idx: usize, x: u16, y: u16) {
        let Some(diff) = self.diff.as_ref() else { return };
        let Some(file) = diff.files.get(idx).cloned() else { return };
        let repo = diff.repo.clone();
        self.open_file_context(repo, file, true, x, y);
    }

    fn handle_right_down(&mut self, x: u16, y: u16) {
        if self.picker.is_some() && !self.menu.as_ref().is_some_and(|m| rect_contains(m.box_rect, x, y)) {
            self.menu = None;
            if let Some(HitId::PickerSlot(slot)) = self.hit_at(x, y) {
                self.history_menu(Some((slot, x, y)));
            }
            return;
        }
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
            Some(HitId::DiffFile(idx) | HitId::DiffCheck(idx)) if self.mode == Mode::Diff => {
                self.open_diff_file_context(idx, x, y);
            }
            _ => {}
        }
    }

    fn handle_scroll(&mut self, x: u16, y: u16, delta: isize) {
        if self.menu.is_some() {
            let dir = if delta < 0 { -1 } else { 1 };
            self.menu_move(dir);
            return;
        }
        if let Some(p) = self.picker.as_mut() {
            if rect_contains(p.box_rect, x, y) {
                p.scroll = p.scroll.saturating_add_signed(delta).min(p.scroll_max);
            }
            self.handle_mouse_move(x, y);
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
            Mode::Diff => {
                if let Some(d) = self.diff.as_mut().filter(|d| d.files_view.contains((x, y).into())) {
                    d.file_scroll = d.file_scroll.saturating_add_signed(delta).min(d.max_file_scroll());
                } else {
                    self.diff_scroll_by(delta);
                }
            }
            Mode::Result => self.result_scroll_by(delta),
            Mode::Confirm => {
                if let Some(c) = self.confirm.as_mut() {
                    c.scroll = c.scroll.saturating_add_signed(delta).min(c.max_scroll);
                }
            }
            Mode::Help => self.help_scroll_by(delta),
            Mode::Commit => {
                if let Some(modal) = self.commit_modal.as_mut() {
                    let h = modal.file_view_h.max(1);
                    let max = modal.files.len().saturating_sub(h);
                    modal.file_scroll = (modal.file_scroll as isize + delta).clamp(0, max as isize) as usize;
                    modal.file_cursor = modal.file_cursor.clamp(modal.file_scroll, modal.file_scroll + h - 1);
                }
            }
            Mode::Batch => {
                let total = actions().len();
                if delta < 0 && self.batch.selected > 0 {
                    self.batch.selected -= 1;
                } else if delta > 0 && self.batch.selected + 1 < total {
                    self.batch.selected += 1;
                }
                self.batch.ensure_visible(total);
            }
            Mode::Settings => {
                if rect_contains(self.settings.box_rect, x, y) {
                    let s = &mut self.settings;
                    s.scroll = s.scroll.saturating_add_signed(delta).min(s.max_scroll);
                }
                self.handle_mouse_move(x, y);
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
            ScrollArea::Confirm => {
                if let Some(c) = self.confirm.as_mut() {
                    c.scroll = (ratio * c.max_scroll as f32).round() as usize;
                }
            }
            ScrollArea::List => {
                self.list_scroll = (ratio * self.list_max_scroll as f32).round() as usize;
            }
            ScrollArea::DiffFiles => {
                if let Some(d) = self.diff.as_mut() {
                    d.file_scroll = (ratio * d.max_file_scroll() as f32).round() as usize;
                }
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
                self.hover = None;
                if let Some(p) = self.picker.as_mut() {
                    p.scroll = (ratio * p.scroll_max as f32).round() as usize;
                }
            }
            ScrollArea::Menu => {
                if let Some(m) = self.menu.as_mut() {
                    let max_scroll = m.entries.len().saturating_sub(m.visible_rows.max(1));
                    m.scroll = (ratio * max_scroll as f32).round() as usize;
                    m.selected = m.selected.clamp(m.scroll, m.scroll + m.visible_rows.saturating_sub(1));
                }
            }
            ScrollArea::Settings => {
                self.hover = None;
                self.settings.scroll = (ratio * self.settings.max_scroll as f32).round() as usize;
            }
        }
    }

    fn dispatch_result_button(&mut self, key: &str) {
        match key {
            "pgup" => self.result_scroll_by(-15),
            "pgdn" => self.result_scroll_by(15),
            "top" => self.result_scroll_by(-(self.result_max_scroll as isize)),
            "bottom" => self.result_scroll_by(self.result_max_scroll as isize),
            "back" => self.close_result(),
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

    fn repo_by_abs(&self, abs: &str) -> Option<RepoInfo> {
        self.store.repos.iter().find(|r| r.abs_path == abs).cloned()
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
    for (i, line) in lines.iter().enumerate().take(last + 1).skip(sl) {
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

fn line_cursor(value: &str, cursor: usize, key: KeyCode) -> usize {
    let before = &value[..char_to_byte(value, cursor)];
    let col = before.rsplit('\n').next().unwrap_or_default().chars().count();
    let start = cursor - col;
    let after = &value[before.len()..];
    let mut lines = after.split('\n');
    let end = cursor + lines.next().unwrap_or_default().chars().count();
    match key {
        KeyCode::Home => start,
        KeyCode::End => end,
        KeyCode::Up => before.rsplit('\n').nth(1).map_or(cursor, |line| start - 1 - line.chars().count().saturating_sub(col)),
        KeyCode::Down => lines.next().map_or(cursor, |line| end + 1 + line.chars().count().min(col)),
        _ => cursor,
    }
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

#[cfg(test)]
mod tests;
