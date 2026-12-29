# repo-git-manager

TUI 仓库批量管理工具：自动扫描目录树下所有 Git 仓库，以目录树形式集中查看状态、排序过滤、查看文件 Diff、右键菜单、分支/提交选择器，并批量执行 Git 操作。

## 特性

- **仓库发现**：递归查找 `.git`（默认最多 12 层，跳过 `.repo`、`node_modules`、`out`、`ccache`、`.gradle`、`.idea`、`__pycache__` 及 `--ignore` 指定目录），校验 `.git` 有效性，支持符号链接去重与嵌套仓库探测；并行 24 路收集 `git status`，带扫描进度。
- **目录树与折叠**：目录行显示子仓库数、改动数、领先/落后、勾选数与折叠状态；`←/h` 折叠当前目录或跳到父目录，`→/l` 展开目录或进入首个子项；`z` 折叠当前目录，`Z` 全部折叠，`X` 全部展开；工具栏折叠按钮在「全折叠 / 全展开」间切换；过滤或「仅改动」模式下自动展开命中路径，清除后恢复原折叠状态。
- **排序与过滤**：
  - `s` 切换排序字段，`S` 切换方向；支持路径、状态（有改动优先）、改动数、落后数、领先数、最近提交时间；工具栏「排序」按钮弹出下拉菜单选择字段与升/降序。
  - `/` 进入实时过滤：空格分隔多词 AND，支持 `-词` 排除及 `@dirty/@clean/@ahead/@behind/@error/@staged/@unstaged/@untracked/@selected` 等 token；`Enter` 确认，`Esc` 清除。
  - `D` 或工具栏「仅改动」切换仅显示有改动仓库（保留原有过滤条件）。
- **列表与详情**：
  - 按分组展示仓库（勾选、分支、`±改动数`、ahead/behind、脏标记、同步状态），右侧显示仓库详情、懒加载远端、变更文件列表；目录行显示目录汇总。
  - 点击详情中的变更文件直接打开该文件 Diff；详情文本支持鼠标拖选高亮，`Ctrl+C` 复制选区（无选区时为退出），右键菜单支持复制选中文本、复制全部详情、全选详情文本、清除选择；`Esc` 优先清除文本选区。
  - 顶栏统计仓库总数、有改动数、当前显示数、已选数与扫描进度；底栏显示状态与按键提示；窄终端自动精简顶栏/底栏，宽度不足 108 列改为上下堆叠布局。
- **文件 Diff 视图**（`d` 打开，选中仓库或目录均可）：左侧改动文件列表（状态、`+增/-删`、文件名），右侧着色 Diff；支持已暂存与未暂存改动、未跟踪文件合成 Diff、二进制/超大文件提示、最多 3000 行截断保护、按文件缓存；`↑/↓` 或 `j/k` 切换文件，`PgUp/PgDn`、`g/G` 滚动，`Esc/d/q` 关闭。
- **应用内切换扫描目录**：按 `o` 或工具栏「打开 o」，支持绝对路径、相对当前根目录路径与 `~/`，输入时 `Tab` 补全目录名、`Ctrl+U` 清空；切换后清空过滤/仅改动/仅看目录/选择并重新扫描，旧目录扫描结果自动忽略。
- **单行自适应工具栏**：`过滤 /`、`排序 <字段><方向> ▾`、`仅改动 D`、`全选 a`、`清空 u`、`清除 Esc`（有过滤时为「清过滤 Esc」）、`刷新 r`、`重扫 f`、`折叠切换 z`、`Diff d`、`批量 Enter`、`帮助 ?`、`打开 o`，最右侧固定 `退出 q`；按钮按终端宽度自动收进 `更多 ▾` 下拉，不换行。
- **完整鼠标操作**：左键点击行移动光标，点击复选框勾选，点击目录箭头折叠，双击切换勾选，详情文件点击打开 Diff；滚轮滚动（不移动光标）、拖动滚动条或点击轨道定位；工具栏、输入框按钮、批量菜单、确认按钮、Diff/帮助/结果视图工具栏、右键菜单与选择器均可点击；鼠标悬停可点击项自动高亮候选状态（禁用项不高亮）；打开浮层时自动收起 Toast。
- **右键上下文菜单**：
  - 仓库行：作用于该仓库，或右键已勾选行时作用于全部已勾选仓库；不改变勾选与折叠状态。
  - 目录行：作用于目录下全部仓库（含子目录与折叠内容），支持展开/折叠、仅看此目录、全选/取消、刷新目录、复制路径及批量 Git 操作。
  - 变更文件行：查看 Diff、暂存、取消暂存、放弃改动、复制相对/绝对路径。
  - 菜单跟随鼠标，自动避让屏幕边缘，超出高度可滚动；不可用项灰显并显示原因；危险操作二次确认；执行结果统一进入结果视图并刷新状态；键盘 `Menu` / `Shift+F10` 打开当前行菜单。
- **批量 Git 操作**：Fetch (`f`)、Pull (`p`)、Push (`P`)、Status (`s`)、Log (`l`)、Stash push -u (`t`)、Stash pop (`o`)、Add -A (`A`)、Unstage (`U`)、Commit (`c`)、Discard (`x`)、Clean -fd (`C`)、Checkout (`b`)、Checkout -b (`B`)、Reset --hard (`r`)；支持勾选多仓库或目录行整组执行，操作后自动刷新。
- **分支与提交选择器**：Checkout 可选择分支（含加载更多、刷新、手动输入）；Reset --hard 默认加载最近 10 条提交，支持加载更多、刷新或手动输入 ref；危险操作确认视图支持按钮与 `y/n/Esc`。
- **单仓库提交弹窗与 AI 提交信息**（详情/Diff 视图按 `c`）：
  - 弹窗列出改动文件，默认全选；`↑/↓` 或 `j/k` 移动，`Space` 切换当前文件，`a` 全选/全不选，也可直接点击复选框；支持点击「全选 / 取消全选」。
  - 提交信息输入框：`Enter` 换行，`Ctrl+S` 提交，`Esc` 取消；`Ctrl+G` 调用 ACP Agent（默认 `opencode acp`，可在设置中修改命令、超时与模型；环境变量 `RGM_ACP_COMMAND`、`RGM_ACP_TIMEOUT` 可覆盖）根据选中文件的 diff 与近期提交风格生成提交信息，生成中可再次 `Ctrl+G` 取消；Agent 的只读请求自动允许，写文件/执行命令/网络请求自动拒绝；失败时保留手写输入并显示错误。
  - 提交仅包含所选文件（`git add -A -- <选中文件>` + `git commit -- <选中文件>`），保留未选改动；成功后自动刷新状态并保留成功提示。
- **文本选择与复制**：详情、Diff、帮助、结果视图及提交弹窗的 Diff 预览均支持鼠标拖选高亮、`Ctrl+C` 复制选区（无选区时详情视图为退出）、`Ctrl+A` 全选、`Esc` 优先清除选区；右键菜单提供复制选中文本、复制全部、全选、清除选择。
- **设置弹窗**（`,` 或工具栏「设置 ,」）：居中弹窗，支持键盘与鼠标操作，修改立即保存到 `~/.config/repo-git-manager/config.json`（可用 `RGM_CONFIG` 指定路径）。可配置项：
  - ACP 命令（默认 `opencode acp`）、ACP 超时秒数（5–600，默认 90）
  - AI 模型：通过 ACP 握手（`initialize` + `session/new` 读取 `configOptions`）动态获取 Agent 可用模型列表，支持 `r` 刷新、`i` 手动输入；选定后生成提交信息时通过 `session/set_config_option` 传入 Agent
  - 扫描并发数（1–32）、默认排序字段与方向、默认仅显示改动、是否自动获取远端
  - 环境变量 `RGM_ACP_COMMAND`、`RGM_ACP_TIMEOUT`、`RGM_CONCURRENCY` 可覆盖对应配置。
- **统一复选框**：仓库列表、目录行、变更文件列表与提交弹窗统一使用 `[✓]` 表示选中（部分选中使用 `[-]`），未选中为 `[ ]`。
- **帮助与结果视图**：`?` 打开可滚动帮助浮层；批量执行结果展示成功/失败/跳过及输出，支持滚轮/滚动条与顶部工具栏翻页。

## 运行

```bash
# 扫描当前目录
./dist/repo-git-manager

# 指定根目录（位置参数 / -d / --dir / --root 均可）
./dist/repo-git-manager /path/to/projects
./dist/repo-git-manager -d "~/projects" --ignore build --ignore dist

# 环境变量指定默认根目录（命令行参数优先级更高）
REPO_MANAGER_ROOT=/path/to/projects ./dist/repo-git-manager

# 帮助 / 版本
./dist/repo-git-manager --help
./dist/repo-git-manager --version
```

## 构建

```bash
cd rust
rustup target add x86_64-unknown-linux-gnu
./build.sh
# 生成 Linux 静态二进制：../dist/repo-git-manager
```

- Linux 产物为 x86_64 静态链接单文件，无 glibc 版本依赖；需要系统可执行 `git`。
- Windows 交叉编译需安装 `x86_64-w64-mingw32-gcc`（不在 PATH 时可设 `MINGW_PREFIX=/path/to/mingw/bin`），脚本自动检测并生成 `../dist/repo-git-manager.exe`（PE32+，Windows 8+，需要 Git for Windows）。
- 构建脚本会移除本地路径前缀（`--remap-path-prefix`），不泄露构建机目录。

## GitHub Release 自动发布

推送 `v*` 格式的 tag 时，GitHub Actions 自动构建 Linux 静态二进制与 Windows 二进制并创建 Release（附 `repo-git-manager` 与 `repo-git-manager.exe`）：

```bash
git tag v0.11.0
git push origin v0.11.0
```

工作流文件：`.github/workflows/release.yml`（仅 tag 推送触发）。

## 项目结构

```text
repo-git-manager/
├── rust/
│   ├── build.sh            # Linux / Windows 发布构建脚本
│   ├── Cargo.toml / Cargo.lock
│   └── src/
│       ├── main.rs         # 终端初始化、CLI 参数
│       ├── app.rs          # 应用状态、事件循环、输入与业务逻辑
│       ├── render.rs       # 界面绘制
│       ├── actions.rs      # 批量 Git 动作定义与命令构造
│       ├── acp.rs          # ACP Agent 调用、模型列表获取与提交信息生成
│       ├── config.rs       # 设置项持久化与环境变量覆盖
│       ├── git.rs          # Git 命令封装、状态解析、远端/分支/提交读取
│       ├── discover.rs     # 仓库扫描与嵌套发现
│       ├── store.rs        # 仓库集合、过滤、排序、树形行构建
│       ├── diff.rs         # Diff 解析与截断
│       ├── refs.rs         # 分支与提交列表
│       ├── clipboard.rs    # 剪贴板（OSC52 / Windows clip）
│       ├── text.rs         # 显示宽度、截断与换行
│       ├── theme.rs        # 主题与样式
│       └── types.rs        # 数据结构
├── .github/workflows/release.yml
└── README.md
```

## 已知限制

- 批量操作逐个仓库串行执行；结果视图为纯文本展示。
- Diff 单文件最多展示 3000 行，超出部分截断；未跟踪文件通过合成 Diff 展示。
- 应用内切换扫描目录后会清空过滤、仅改动、仅看目录与选择状态。
- 极窄终端下部分长文本会截断；工具栏按钮会自动收进 `更多 ▾`。
- 设置弹窗中的模型列表依赖 ACP Agent 返回 `configOptions.model`；Agent 不支持时仍可使用默认模型或手动输入模型 ID。
