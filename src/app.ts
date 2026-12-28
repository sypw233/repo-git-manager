import { BoxRenderable, type CliRenderer, type KeyEvent } from "@opentui/core"
import {
  ACTIONS,
  findActionByKey,
  findFileAction,
  hasRemote,
  runBatch,
  unavailableReason,
  validateActionArg,
  type ActionDef,
} from "./core/actions"
import { copyText } from "./core/clipboard"
import type { DiscoverOptions } from "./core/discover"
import { killActiveGitProcesses } from "./core/git"
import { mapPool } from "./core/pool"
import { listBranches, listCommits, type CommitInfo } from "./core/refs"
import { RepoStore, SORT_MODES, sortLabel } from "./core/store"
import type { BatchActionId, ListRow, LoadProgress, RepoInfo, SortField } from "./types"
import { FooterBar, HeaderBar, ResponsiveButtonBar, type ButtonDef } from "./ui/chrome"
import { ContextMenuView, type ContextMenuItem } from "./ui/context-menu"
import { DetailView } from "./ui/detail"
import { DiffView } from "./ui/diff"
import { RepoListView, type RowClickAction } from "./ui/list"
import { BatchMenuView, ConfirmView, HelpView, InputBar, ResultView, type BatchMenuItem } from "./ui/overlays"
import { PickerView, type PickerButton, type PickerItem } from "./ui/picker"
import { PopupMenuView, type PopupItem } from "./ui/popup"
import { THEME } from "./ui/theme"
import { ToastView } from "./ui/toast"
import { displayWidth } from "./ui/text"

type Mode = "list" | "batch" | "result" | "confirm" | "diff" | "help" | "picker"
type InputKind = "filter" | "prompt"
type FlowOrigin = "batch" | "context"

interface PendingOp {
  action: ActionDef
  arg: string
  targets: RepoInfo[]
  origin: FlowOrigin
  returnMode: "list" | "diff" | "batch"
}

interface ActionAvailability {
  enabled: boolean
  reason?: string
  hint?: string
}

interface CommitPickerState {
  repoAbs: string
  repoPath: string
  targets: RepoInfo[]
  origin: FlowOrigin
  commits: CommitInfo[]
  hasMore: boolean
  loadingMore: boolean
}

const POPUP_HINT = "↑↓ 选择 · Enter 确认 · 数字键直选 · Esc 关闭（也可鼠标点击）"
const CONTEXT_HINT = "↑↓ 选择 · Enter 执行 · Esc 关闭（禁用项灰显原因，鼠标点击/滚轮可用）"
const PICKER_HINT = "↑↓ 选择 · Enter 确认 · r 刷新 · i 手动输入 · Esc 取消（可点击按钮/滚轮）"

const HINTS = {
  list: "↑↓ 移动 · Space 勾选 · 右键/m 菜单 · 点击变更文件看 Diff · ? 帮助",
  batch: "点击操作项或按快捷键执行  Esc 返回列表",
  result: "↑↓/滚轮 滚动  PgUp/PgDn 翻页  g/G 顶部/底部  Esc 或点击按钮返回",
  confirm: "点击按钮 或 y 确认 · n/Esc 取消",
  filter: "多词 AND · -词排除 · @dirty/@behind/@selected 等  Enter 确认  Esc 清除 · 可点击右侧按钮",
  prompt: "Enter 确认   Esc 取消 · 可点击右侧按钮",
  diff: "↑↓/jk 切换文件  PgUp/PgDn 滚动 diff  g/G 顶/底  右键/m 文件菜单  滚轮/点击/工具栏  Esc/d 返回",
  help: "↑↓/PgUp/PgDn 滚动帮助  Esc / ? / q 关闭 · 可点击顶部按钮",
  context: CONTEXT_HINT,
  picker: PICKER_HINT,
} as const

const COMPACT_HINTS: Record<string, string> = {
  [HINTS.list]: "↑↓ 移动 Space 勾选 右键/m 菜单 ? 帮助",
  [HINTS.batch]: "点击操作项或按快捷键  Esc 返回",
  [HINTS.result]: "↑↓ 滚动 PgUp/PgDn 翻页 g/G 顶/底 Esc 返回",
  [HINTS.confirm]: "点击按钮 或 y 确认 · n/Esc 取消",
  [HINTS.filter]: "多词 AND · -排除 · @dirty 等  Enter 确认 Esc 清除",
  [HINTS.prompt]: "Enter 确认  Esc 取消",
  [HINTS.diff]: "↑↓ 文件 PgUp/PgDn 滚动 右键/m 菜单 g/G 顶/底 Esc/d 返回",
  [HINTS.help]: "↑↓/PgUp/PgDn 滚动  Esc/?/q 关闭",
  [POPUP_HINT]: "↑↓ 选择 Enter 确认 数字直选 Esc 关闭",
  [CONTEXT_HINT]: "↑↓ 选择 Enter 执行 Esc 关闭",
  [PICKER_HINT]: "↑↓ 选择 Enter 确认 r 刷新 i 手动 Esc 取消",
  "执行中…  Ctrl+C 退出": "执行中…  Ctrl+C 退出",
}

const SHORT_HINTS: Record<string, string> = {
  [HINTS.list]: "↑↓ 移动 Space 勾选 ? 帮助",
}

function charOf(key: KeyEvent): string {
  const seq = key.sequence
  return seq && seq.length === 1 ? seq : key.name
}

export class App {
  private store: RepoStore
  private header: HeaderBar
  private footer: FooterBar
  private body: BoxRenderable
  private listView: RepoListView
  private detailView: DetailView
  private diffView: DiffView
  private helpView: HelpView
  private batchView: BatchMenuView
  private resultView: ResultView
  private confirmView: ConfirmView
  private inputBar: InputBar
  private toolbar: ResponsiveButtonBar
  private popup: PopupMenuView
  private popupKind: "sort" | "more" | null = null
  private contextMenu: ContextMenuView
  private pickerView: PickerView
  private toast: ToastView

  private mode: Mode = "list"
  private cursorKey: string | null = null
  private lastCursorRow: ListRow | undefined
  private pending: PendingOp | null = null
  private contextSeq = 0
  private inputKind: InputKind | null = null
  private promptAction: ActionDef | null = null
  private actionTargets: RepoInfo[] = []
  private actionOrigin: FlowOrigin = "batch"
  private pickerKind: "branch" | "commit" | null = null
  private pickerOrigin: FlowOrigin = "batch"
  private pickerAction: ActionDef | null = null
  private pickerTargets: RepoInfo[] = []
  private pickerPrimary: RepoInfo | null = null
  private pickerSeq = 0
  private commitPicker: CommitPickerState | null = null
  private busy = false
  private loadProgress: LoadProgress | null = null
  private lastProgressAt = 0
  private remotePending = new Set<string>()

  private keyHandler = (key: KeyEvent) => this.onKey(key)
  private resizeHandler = () => this.onResize()

  constructor(
    private renderer: CliRenderer,
    root: string,
    opts: DiscoverOptions = {},
  ) {
    this.store = new RepoStore(root, { followSymlinks: true, ...opts })
    this.header = new HeaderBar(renderer)
    this.footer = new FooterBar(renderer)
    this.body = new BoxRenderable(renderer, {
      id: "body",
      width: "100%",
      flexGrow: 1,
      flexDirection: "row",
      backgroundColor: THEME.bg,
    })
    this.listView = new RepoListView(renderer, this.store.selection)
    this.detailView = new DetailView(renderer)
    this.diffView = new DiffView(renderer)
    this.helpView = new HelpView(renderer)
    this.body.add(this.listView.box)
    this.body.add(this.detailView.box)
    this.body.add(this.diffView.box)

    this.batchView = new BatchMenuView(renderer, {
      onSelect: (action) => {
        if (this.mode === "batch" && !this.busy && !this.inputBar.isOpen) {
          this.triggerAction(action, this.actionTargets, "batch")
        }
      },
      onBack: () => {
        if (this.mode === "batch" && !this.busy && !this.inputBar.isOpen) this.backToList("已取消")
      },
    })
    this.resultView = new ResultView(renderer)
    this.resultView.onBack = () => {
      if (this.mode === "result" && !this.busy) this.backToList("返回列表")
    }
    this.confirmView = new ConfirmView(renderer, {
      onConfirm: () => {
        if (this.mode === "confirm" && !this.busy) this.confirmYes()
      },
      onCancel: () => {
        if (this.mode === "confirm" && !this.busy) this.confirmNo()
      },
    })
    this.inputBar = new InputBar(renderer)
    this.toolbar = new ResponsiveButtonBar(renderer, {
      id: "list-toolbar",
      bg: THEME.panelAlt,
      paddingLeft: 1,
      paddingRight: 1,
      onOverflow: (hidden, anchorX) => {
        if (this.mode === "list" && !this.busy && !this.inputBar.isOpen) {
          this.openToolbarPopup("更多操作", hidden, anchorX, 3)
        }
      },
    })
    this.popup = new PopupMenuView(renderer)
    this.popup.onClose = () => this.closePopup()
    this.contextMenu = new ContextMenuView(renderer)
    this.contextMenu.onClose = () => this.closeContextMenu()
    this.contextMenu.onBackdropRightClick = (x, y) => this.onContextBackdropRightClick(x, y)
    this.pickerView = new PickerView(renderer)
    this.pickerView.onClose = () => this.cancelPicker()
    this.toast = new ToastView(renderer)
    this.listView.onRowClick = (index, action) => this.onRowMouse(index, action)
    this.listView.onRowContextMenu = (index, x, y) => this.onRowContextMenuMouse(index, x, y)
    this.detailView.onFileClick = (repo, fileIndex) => {
      if (this.mode === "list" && !this.busy && !this.inputBar.isOpen) this.enterDiff(repo, fileIndex)
    }
    this.detailView.onFileContextMenu = (repo, fileIndex, x, y) => {
      if (this.mode === "list" && !this.busy && !this.inputBar.isOpen && !this.popup.isOpen) {
        this.openFileContextMenu(repo, fileIndex, x, y)
      }
    }
    this.diffView.onBack = () => {
      if (this.mode === "diff" && !this.busy) this.closeDiff()
    }
    this.diffView.onFileContextMenu = (repo, fileIndex, x, y) => {
      if (this.mode === "diff" && !this.busy && !this.popup.isOpen) this.openFileContextMenu(repo, fileIndex, x, y)
    }
    this.diffView.onBeforeAction = () => {
      this.closePopupIfOpen()
      this.closeContextMenu()
    }
    this.helpView.onBeforeAction = () => {
      this.closePopupIfOpen()
      this.closeContextMenu()
    }
    this.resultView.onBeforeAction = () => {
      this.closePopupIfOpen()
      this.closeContextMenu()
    }
    this.diffView.onToolbarOverflow = (hidden, anchorX) => {
      if (this.mode === "diff" && !this.busy) this.openToolbarPopup("Diff 操作", hidden, anchorX, 3)
    }
    this.helpView.onClose = () => {
      if (this.mode === "help" && !this.busy) this.closeHelp()
    }
    this.helpView.onToolbarOverflow = (hidden, anchorX) => {
      if (this.mode === "help" && !this.busy) this.openToolbarPopup("帮助操作", hidden, anchorX, 4)
    }
    this.resultView.onToolbarOverflow = (hidden, anchorX) => {
      if (this.mode === "result" && !this.busy) this.openToolbarPopup("结果操作", hidden, anchorX, 5)
    }
    this.inputBar.onConfirm = () => {
      if (this.inputBar.isOpen && !this.busy) this.onInputSubmit()
    }
    this.inputBar.onCancel = () => {
      if (this.inputBar.isOpen) this.cancelInput()
    }

    renderer.root.add(this.header.box)
    renderer.root.add(this.toolbar.box)
    renderer.root.add(this.body)
    renderer.root.add(this.helpView.box)
    renderer.root.add(this.batchView.box)
    renderer.root.add(this.resultView.box)
    renderer.root.add(this.confirmView.box)
    renderer.root.add(this.inputBar.box)
    renderer.root.add(this.popup.backdrop)
    renderer.root.add(this.popup.box)
    renderer.root.add(this.contextMenu.backdrop)
    renderer.root.add(this.contextMenu.box)
    renderer.root.add(this.pickerView.backdrop)
    renderer.root.add(this.pickerView.box)
    renderer.root.add(this.footer.box)
    renderer.root.add(this.toast.box)
    this.layout()

    renderer.keyInput.on("keypress", this.keyHandler)
    renderer.on("resize", this.resizeHandler)
    this.inputBar.input.on("input", () => this.onInputChange())
    this.inputBar.input.on("enter", () => this.onInputSubmit())
    if (typeof renderer.setTerminalTitle === "function") renderer.setTerminalTitle("repo-git-manager")
  }

  async start(): Promise<void> {
    this.setHints(HINTS.list)
    this.updateToolbar()
    this.renderHeader()
    await this.reloadAll(true)
  }

  private async reloadAll(initial = false): Promise<void> {
    this.contextSeq++
    this.busy = true
    this.loadProgress = { done: 0, total: 0 }
    this.footer.setStatus(initial ? "正在扫描仓库…" : "正在重新扫描仓库…", THEME.yellow)
    this.renderHeader()
    try {
      const elapsed = await this.store.load(24, (progress) => {
        this.loadProgress = progress
        this.throttledProgress()
      })
      this.loadProgress = null
      this.rebuildRows(this.cursorKey)
      const stats = this.store.stats(this.store.visibleRepos().length)
      this.setStatus(
        `已加载 ${stats.total} 个仓库，${stats.dirty} 个有改动（${(elapsed / 1000).toFixed(1)}s）`,
        THEME.green,
      )
    } catch (err) {
      this.loadProgress = null
      this.setStatus(`加载失败: ${err instanceof Error ? err.message : String(err)}`, THEME.red)
    } finally {
      this.busy = false
      this.footer.setStatus("", THEME.muted)
      this.renderHeader()
    }
  }

  private throttledProgress(): void {
    const now = Date.now()
    if (now - this.lastProgressAt < 60) return
    this.lastProgressAt = now
    const progress = this.loadProgress
    if (progress) this.footer.setStatus(`正在扫描仓库 ${progress.done}/${progress.total}…`, THEME.yellow)
    this.renderHeader()
  }

  private renderHeader(): void {
    const shown = this.store.visibleRepos().length
    const stats = this.store.stats(shown)
    const parts = [
      " repo-git-manager",
      `│ ${this.store.root}`,
      `│ ${stats.total} 仓库 · ${stats.dirty} 有改动`,
    ]
    const rootName = this.store.root.split("/").filter(Boolean).pop() ?? this.store.root
    const compact = [`${rootName}`, `│ ${stats.total}仓·${stats.dirty}改`]
    if (this.store.dirtyOnly) {
      parts.push("│ 仅改动")
      compact.push("│ 仅改动")
    }
    if (this.store.dirScope !== null) {
      parts.push(`│ 仅看 ${this.store.dirScope}`)
      compact.push(`│ 目${this.store.dirScope}`)
    }
    if (this.store.hasFilter) {
      parts.push(`│ 过滤 "${this.store.filter}" 显示 ${shown}`)
      compact.push(`│ 滤"${this.store.filter}" ${shown}`)
    }
    if (stats.selected > 0) {
      parts.push(`│ 已选 ${stats.selected}`)
      compact.push(`│ 选${stats.selected}`)
    }
    if (this.loadProgress) {
      parts.push(`│ 扫描 ${this.loadProgress.done}/${this.loadProgress.total || "?"}`)
      compact.push(`│ 扫 ${this.loadProgress.done}/${this.loadProgress.total || "?"}`)
    }
    this.header.set(parts.join(" "), compact.join(" "))
  }

  private setStatus(message: string, color: string = THEME.muted): void {
    this.toast.show(message, color)
  }

  private setHints(full: string): void {
    this.footer.setHints(full, COMPACT_HINTS[full] ?? full, SHORT_HINTS[full])
  }

  private rebuildRows(cursorKey?: string | null, fallbackRow?: ListRow): void {
    const rows = this.store.buildRows()
    let key = cursorKey ?? this.cursorKey
    if (key && !rows.some((row) => row.key === key)) {
      const fallback = this.store.fallbackKeyFor(fallbackRow ?? this.lastCursorRow, rows)
      if (fallback) key = fallback
    }
    this.listView.setRows(rows, key)
    this.cursorKey = this.listView.currentRow?.key ?? null
    this.lastCursorRow = this.listView.currentRow
    this.updateListTitle()
    this.updateDetail()
  }

  private updateListTitle(): void {
    const shown = this.store.visibleRepos().length
    let title = ` 仓库 ${shown}`
    if (this.store.hasFilter || this.store.dirtyOnly || this.store.dirScope !== null) title += ` / ${this.store.repos.length}`
    title += ` · 排序 ${sortLabel(this.store.sort)}`
    if (this.store.dirtyOnly) title += " · 仅改动"
    if (this.store.dirScope !== null) title += ` · 仅看 ${this.store.dirScope}`
    if (this.store.collapsedCount > 0) title += ` · 折叠 ${this.store.collapsedCount}`
    if (this.store.selection.size > 0) title += ` · 已选 ${this.store.selection.size}`
    this.listView.setTitle(`${title} `)
    this.updateToolbar()
  }

  private updateToolbar(): void {
    this.toolbar.box.visible = this.mode === "list"
    if (this.mode !== "list") return
    const run = (fn: () => void) => () => {
      if (this.popup.isOpen) this.closePopup()
      if (this.busy || this.mode !== "list" || this.inputBar.isOpen) return
      fn()
    }
    const sort = sortLabel(this.store.sort)
    const clearLabel = this.store.hasFilter || this.store.dirScope !== null
      ? "清过滤 Esc"
      : this.store.selection.size > 0
        ? "清选择 Esc"
        : "清除 Esc"
    const foldLabel = this.store.collapsedCount > 0 ? "全展开 X" : "全折叠 Z"
    const buttons: ButtonDef[] = [
      { id: "filter", label: "过滤 /", onClick: run(() => this.openFilter()) },
      {
        id: "sort",
        label: `排序 ${sort} ▾`,
        active: this.popupKind === "sort",
        onClick: () => {
          if (this.busy || this.mode !== "list" || this.inputBar.isOpen) return
          if (this.popupKind === "sort") {
            this.closePopup()
            return
          }
          if (this.popup.isOpen) this.closePopup()
          this.openSortPopup(this.toolbar.getButtonX("sort") ?? 1)
        },
      },
      {
        id: "dirty",
        label: "仅改动 D",
        active: this.store.dirtyOnly,
        onClick: run(() => this.toggleDirtyOnly()),
      },
      { id: "select-all", label: "全选 a", onClick: run(() => this.selectAllVisible()) },
      { id: "clear-selection", label: "清空 u", onClick: run(() => this.clearSelectionAll()) },
      { id: "clear", label: clearLabel, onClick: run(() => this.clearFilterOrSelection()) },
      { id: "refresh", label: "刷新 r", onClick: run(() => void this.refreshCurrent()) },
      { id: "rescan", label: "重扫 f", onClick: run(() => void this.reloadAll()) },
      { id: "fold-toggle", label: foldLabel, onClick: run(() => this.toggleFoldAll()) },
      { id: "diff", label: "Diff d", onClick: run(() => this.openDiffForCurrent()) },
      { id: "batch", label: "批量 Enter", onClick: run(() => this.openBatchMenu()) },
      { id: "help", label: "帮助 ?", onClick: run(() => this.openHelp()) },
      { id: "exit", label: "退出 q", danger: true, pinRight: true, onClick: () => this.quit() },
    ]
    this.toolbar.setButtons(buttons)
  }

  private openSortPopup(anchorX: number): void {
    const sort = this.store.sort
    const items: PopupItem[] = SORT_MODES.map((mode, index) => ({
      id: `sort-${mode.field}`,
      label: `${index + 1}. ${mode.label}`,
      hint: mode.field === sort.field ? "当前字段" : "",
      active: mode.field === sort.field,
      onSelect: () => this.applySort(mode.field, mode.desc),
    }))
    items.push({
      id: "sort-asc",
      label: `${SORT_MODES.length + 1}. 升序 ↑`,
      hint: !sort.desc ? "当前" : "",
      active: !sort.desc,
      onSelect: () => this.applySort(sort.field, false),
    })
    items.push({
      id: "sort-desc",
      label: `${SORT_MODES.length + 2}. 降序 ↓`,
      hint: sort.desc ? "当前" : "",
      active: sort.desc,
      onSelect: () => this.applySort(sort.field, true),
    })
    const currentIndex = Math.max(0, SORT_MODES.findIndex((mode) => mode.field === sort.field))
    this.openPopup("排序方式", items, anchorX, 3, "sort", currentIndex)
  }

  private applySort(field: SortField, desc: boolean): void {
    this.closePopup()
    this.store.setSort(field, desc)
    this.rebuildRows(this.cursorKey)
    this.setStatus(`排序: ${sortLabel(this.store.sort)}`, THEME.accent)
  }

  private openToolbarPopup(title: string, defs: ButtonDef[], anchorX: number, y: number): void {
    if (this.busy || this.inputBar.isOpen) return
    if (this.popupKind === "more" && this.popup.isOpen) {
      this.closePopup()
      return
    }
    const items: PopupItem[] = defs.map((def, index) => ({
      id: def.id ?? `overflow-${index}`,
      label: def.label,
      hint: def.active ? "当前" : "",
      active: def.active,
      onSelect: () => {
        this.closePopup()
        def.onClick()
      },
    }))
    if (items.length === 0) return
    this.openPopup(title, items, anchorX, y, "more")
  }

  private openPopup(title: string, items: PopupItem[], anchorX: number, y: number, kind: "sort" | "more", selectedIndex = 0): void {
    if (this.busy || this.inputBar.isOpen) return
    this.contextSeq++
    const termW = this.renderer.terminalWidth
    let contentW = 16
    for (const item of items) {
      const hintW = item.hint ? displayWidth(item.hint) + 1 : 0
      contentW = Math.max(contentW, 2 + displayWidth(item.label) + hintW)
    }
    const width = Math.max(24, Math.min(Math.max(24, termW - 4), contentW + 4))
    const x = Math.max(1, Math.min(anchorX, Math.max(1, termW - width - 1)))
    this.popupKind = kind
    this.toast.hide()
    this.popup.open({ title, items, x, y, width, selectedIndex })
    this.updateToolbar()
    this.setHints(POPUP_HINT)
  }

  private closePopupIfOpen(): void {
    if (this.popup.isOpen) this.closePopup()
  }

  private closePopup(): void {
    if (!this.popup.isOpen && this.popupKind === null) return
    this.popup.close()
    this.popupKind = null
    if (this.mode === "list") {
      this.updateToolbar()
      this.setHints(this.inputBar.isOpen ? (this.inputKind === "filter" ? HINTS.filter : HINTS.prompt) : HINTS.list)
    } else if (this.mode === "diff") {
      this.setHints(HINTS.diff)
    } else if (this.mode === "help") {
      this.setHints(HINTS.help)
    } else if (this.mode === "result") {
      this.setHints(HINTS.result)
    }
    if (this.inputBar.isOpen) this.inputBar.refocus()
  }

  private onPopupKey(key: KeyEvent): void {
    if (key.name === "escape") {
      this.closePopup()
      return
    }
    if (key.name === "up" || key.name === "k") {
      this.popup.move(-1)
      return
    }
    if (key.name === "down" || key.name === "j") {
      this.popup.move(1)
      return
    }
    if (key.name === "return" || key.name === "linefeed") {
      this.popup.confirm()
      return
    }
    const ch = charOf(key)
    if (ch && /^[1-9]$/.test(ch)) {
      const index = Number(ch) - 1
      if (index < this.popup.itemCount) this.popup.chooseIndex(index)
    }
  }

  private toggleFoldAll(): void {
    if (this.store.collapsedCount > 0) this.expandAllFold()
    else this.collapseAllFold()
  }

  private toggleDirtyOnly(): void {
    const on = this.store.toggleDirtyOnly()
    this.rebuildRows(this.cursorKey)
    this.renderHeader()
    this.setStatus(
      on
        ? `仅显示有改动/错误的仓库：${this.store.visibleRepos().length} 个（按 D 或点工具栏关闭）`
        : "已显示全部仓库",
      on ? THEME.accent : THEME.muted,
    )
  }

  private updateDetail(): void {
    const row = this.listView.currentRow
    const emptyText =
      this.store.dirScope !== null && !this.store.hasFilter && !this.store.dirtyOnly
        ? `目录 ${this.store.dirScope} 下没有仓库`
        : this.store.dirtyOnly && !this.store.hasFilter
          ? "当前没有有改动/错误的仓库（按 D 关闭仅改动）"
          : this.store.dirtyOnly && this.store.hasFilter
            ? "没有同时满足过滤与仅改动的仓库"
            : "没有匹配的仓库"
    this.detailView.render(row, (repo) => this.store.isSelected(repo), emptyText)
    if (row?.kind === "repo") this.loadRemoteFor(row.repo)
  }

  private loadRemoteFor(repo: RepoInfo): void {
    if (repo.remoteLoaded || this.remotePending.has(repo.absPath)) return
    this.remotePending.add(repo.absPath)
    void this.store
      .ensureRemote(repo)
      .catch(() => {})
      .finally(() => {
        this.remotePending.delete(repo.absPath)
        const current = this.listView.currentRow
        if (this.mode === "list" && current?.kind === "repo" && current.repo === repo) {
          this.detailView.render(current, (r) => this.store.isSelected(r))
        }
      })
  }

  private afterCursorMove(): void {
    this.cursorKey = this.listView.currentRow?.key ?? null
    this.lastCursorRow = this.listView.currentRow
    this.updateDetail()
  }

  private afterSelectionChange(): void {
    this.listView.refreshAll()
    this.updateListTitle()
    this.updateDetail()
    this.renderHeader()
  }

  private moveCursor(delta: number): void {
    this.listView.moveCursor(delta)
    this.afterCursorMove()
  }

  private moveCursorTo(index: number): void {
    this.listView.moveCursorTo(index)
    this.afterCursorMove()
  }

  private onRowMouse(index: number, action: RowClickAction): void {
    if (this.busy || this.mode !== "list" || this.inputBar.isOpen) return
    this.moveCursorTo(index)
    if (action === "toggle") this.toggleSelection()
    else if (action === "fold") this.toggleFoldCurrent()
  }

  private targetsForCurrent(): RepoInfo[] {
    return this.store.targetsFor(this.listView.currentRow)
  }

  private onKey(key: KeyEvent): void {
    if (key.ctrl && (key.name === "c" || key.name === "d")) {
      this.quit()
      return
    }
    if (this.contextMenu.isOpen) {
      this.onContextMenuKey(key)
      return
    }
    if (this.pickerView.isOpen) {
      this.onPickerKey(key)
      return
    }
    if (this.popup.isOpen) {
      this.onPopupKey(key)
      return
    }
    if (this.inputBar.isOpen) {
      this.onInputKey(key)
      return
    }
    if (this.busy) return

    switch (this.mode) {
      case "list":
        this.onListKey(key)
        break
      case "batch":
        this.onBatchKey(key)
        break
      case "confirm":
        this.onConfirmKey(key)
        break
      case "result":
        this.onResultKey(key)
        break
      case "diff":
        this.onDiffKey(key)
        break
      case "help":
        this.onHelpKey(key)
        break
    }
  }

  private onListKey(key: KeyEvent): void {
    const ch = charOf(key)
    if (key.name === "menu" || key.name === "apps" || (key.shift && key.name === "f10") || ch === "m") {
      return this.openContextMenuForCurrent()
    }
    if (key.name === "left") return this.collapseOrParent()
    if (key.name === "right") return this.expandOrEnter()

    switch (key.name) {
      case "up":
      case "k":
        this.moveCursor(-1)
        return
      case "down":
      case "j":
        this.moveCursor(1)
        return
      case "pageup":
        this.moveCursor(-10)
        return
      case "pagedown":
        this.moveCursor(10)
        return
      case "home":
        this.moveCursorTo(0)
        return
      case "end":
        this.moveCursorTo(this.listView.rowCount - 1)
        return
      case "return":
      case "linefeed":
        this.openBatchMenu()
        return
      case "escape":
        this.clearFilterOrSelection()
        return
    }

    if (ch === "g") return this.moveCursorTo(0)
    if (ch === "G") return this.moveCursorTo(this.listView.rowCount - 1)
    if (ch === " " || ch === "v") return this.toggleSelection()
    if (ch === "a") return this.selectAllVisible()
    if (ch === "u") return this.clearSelectionAll()
    if (ch === "/") return this.openFilter()
    if (ch === "f") {
      void this.reloadAll()
      return
    }
    if (ch === "h") return this.collapseOrParent()
    if (ch === "l") return this.expandOrEnter()
    if (ch === "z") return this.toggleFoldCurrent()
    if (ch === "D") return this.toggleDirtyOnly()
    if (ch === "Z") return this.collapseAllFold()
    if (ch === "X") return this.expandAllFold()
    if (ch === "d") return this.openDiffForCurrent()
    if (ch === "s") return this.cycleSort()
    if (ch === "S") return this.toggleSortDir()
    if (ch === "r") {
      void this.refreshCurrent()
      return
    }
    if (ch === "?") return this.openHelp()
    if (ch === "q") this.quit()
  }

  private selectAllVisible(): void {
    this.store.selectAll()
    this.afterSelectionChange()
    this.setStatus(`已全选 ${this.store.visibleRepos().length} 个仓库`, THEME.accent)
  }

  private clearSelectionAll(): void {
    this.store.clearSelection()
    this.afterSelectionChange()
    this.setStatus("已取消全部选择", THEME.muted)
  }

  private toggleFoldCurrent(): void {
    if (this.store.filterActive) {
      this.setStatus("过滤/仅改动/仅看目录模式下目录自动展开，无法折叠", THEME.yellow)
      return
    }
    const row = this.listView.currentRow
    if (!row || row.kind !== "dir") return
    const wasCollapsed = row.collapsed
    this.store.toggleCollapse(row.dir)
    this.rebuildRows(row.key)
    this.setStatus(`${wasCollapsed ? "已展开" : "已折叠"}目录 ${row.dir}`, THEME.muted)
  }

  private collapseOrParent(): void {
    const row = this.listView.currentRow
    if (!row) return
    if (row.kind === "dir") {
      if (!row.collapsed) {
        if (this.store.filterActive) {
          this.setStatus("过滤/仅改动/仅看目录模式下目录自动展开，无法折叠", THEME.yellow)
          return
        }
        this.store.toggleCollapse(row.dir)
        this.rebuildRows(row.key)
        this.setStatus(`已折叠目录 ${row.dir}`, THEME.muted)
        return
      }
      const parent = this.store.parentDirOfPath(row.dir)
      if (parent && this.listView.moveCursorToKey(`dir:${parent}`)) this.afterCursorMove()
      return
    }
    const parent = this.store.parentDirOfPath(row.repo.path)
    if (parent && this.listView.moveCursorToKey(`dir:${parent}`)) {
      this.afterCursorMove()
      this.setStatus(`已跳到父目录 ${parent}`, THEME.muted)
    }
  }

  private expandOrEnter(): void {
    const row = this.listView.currentRow
    if (!row || row.kind !== "dir") return
    if (row.collapsed) {
      if (this.store.filterActive) {
        this.setStatus("过滤/仅改动/仅看目录模式下目录自动展开", THEME.muted)
        return
      }
      this.store.toggleCollapse(row.dir)
      this.rebuildRows(row.key)
      this.setStatus(`已展开目录 ${row.dir}`, THEME.muted)
      return
    }
    this.moveCursor(1)
  }

  private collapseAllFold(): void {
    if (this.store.filterActive) {
      this.setStatus("过滤/仅改动/仅看目录模式下目录自动展开，无法折叠", THEME.yellow)
      return
    }
    const row = this.listView.currentRow
    this.store.collapseAll()
    const rows = this.store.buildRows()
    const key = this.store.fallbackKeyFor(row, rows) ?? this.cursorKey
    this.rebuildRows(key)
    this.setStatus(`已全部折叠（${this.store.collapsedCount} 个目录），再按 Z 或点工具栏 [全展开] 展开`, THEME.muted)
  }

  private expandAllFold(): void {
    this.store.expandAll()
    this.rebuildRows(this.cursorKey)
    this.setStatus("已全部展开目录", THEME.muted)
  }

  private cycleSort(): void {
    this.store.cycleSort()
    this.rebuildRows(this.cursorKey)
    this.setStatus(`排序: ${sortLabel(this.store.sort)}（s 切换字段，S 切换升降序）`, THEME.accent)
  }

  private toggleSortDir(): void {
    this.store.toggleSortDir()
    this.rebuildRows(this.cursorKey)
    this.setStatus(`排序: ${sortLabel(this.store.sort)}`, THEME.accent)
  }

  private async refreshCurrent(): Promise<void> {
    const row = this.listView.currentRow
    if (!row) return
    const targets = row.kind === "repo" ? [row.repo] : row.repos
    await this.refreshTargets(targets)
  }

  private async refreshTargets(targets: RepoInfo[]): Promise<void> {
    if (targets.length === 0) {
      this.setStatus("没有可刷新的仓库", THEME.red)
      return
    }
    this.busy = true
    this.footer.setStatus(`正在刷新 ${targets.length} 个仓库状态…`, THEME.yellow)
    try {
      await this.store.refresh(targets, (done, total) => {
        this.footer.setStatus(`正在刷新状态（${done}/${total}）…`, THEME.yellow)
      })
      this.rebuildRows(this.cursorKey)
      this.renderHeader()
      this.setStatus(`已刷新 ${targets.length} 个仓库状态`, THEME.green)
    } catch (err) {
      this.setStatus(`刷新失败: ${err instanceof Error ? err.message : String(err)}`, THEME.red)
    } finally {
      this.footer.setStatus("", THEME.muted)
      this.busy = false
    }
  }

  private openDiffForCurrent(): void {
    const row = this.listView.currentRow
    if (!row) return
    if (row.kind === "repo") {
      if (row.repo.changes.length === 0) {
        this.setStatus(`${row.repo.path} 没有未提交的变更文件`, THEME.yellow)
        return
      }
      this.enterDiff(row.repo)
      return
    }
    const withChanges = row.repos.find((repo) => repo.changes.length > 0)
    if (!withChanges) {
      this.setStatus(`目录 ${row.dir} 下没有可查看的变更`, THEME.yellow)
      return
    }
    this.enterDiff(withChanges)
  }

  private enterDiff(repo: RepoInfo, fileIndex = 0): void {
    if (this.popup.isOpen) this.closePopup()
    this.toast.hide()
    this.mode = "diff"
    this.listView.box.visible = false
    this.detailView.box.visible = false
    this.body.visible = true
    this.diffView.box.visible = true
    this.updateToolbar()
    this.setHints(HINTS.diff)
    this.setStatus(`Diff: ${repo.path}（${repo.changes.length} 个变更文件）`, THEME.accent)
    void this.diffView.open(repo, fileIndex)
  }

  private closeDiff(): void {
    this.diffView.close()
    this.listView.box.visible = true
    this.detailView.box.visible = true
    this.mode = "list"
    this.updateToolbar()
    this.setHints(HINTS.list)
    this.footer.setStatus("", THEME.muted)
    this.setStatus("返回列表", THEME.muted)
    this.afterCursorMove()
  }

  private onDiffKey(key: KeyEvent): void {
    const ch = charOf(key)
    if (key.name === "menu" || key.name === "apps" || (key.shift && key.name === "f10") || ch === "m") {
      return this.openContextMenuForCurrent()
    }
    if (key.name === "escape" || ch === "q" || ch === "d") {
      this.closeDiff()
      return
    }
    if (key.name === "up" || ch === "k") {
      void this.diffView.moveSelection(-1)
      return
    }
    if (key.name === "down" || ch === "j") {
      void this.diffView.moveSelection(1)
      return
    }
    if (key.name === "pageup") return this.diffView.scrollViewport(-0.85)
    if (key.name === "pagedown") return this.diffView.scrollViewport(0.85)
    if (ch === "g" || key.name === "home") return this.diffView.scrollToTop()
    if (ch === "G" || key.name === "end") return this.diffView.scrollToBottom()
  }

  private openHelp(): void {
    if (this.popup.isOpen) this.closePopup()
    this.toast.hide()
    this.mode = "help"
    this.body.visible = false
    this.helpView.open()
    this.updateToolbar()
    this.setHints(HINTS.help)
    this.footer.setStatus("帮助（Esc / ? / q 或点击关闭按钮）", THEME.accent)
  }

  private closeHelp(): void {
    this.helpView.close()
    this.body.visible = true
    this.mode = "list"
    this.updateToolbar()
    this.setHints(HINTS.list)
    this.footer.setStatus("", THEME.muted)
  }

  private onHelpKey(key: KeyEvent): void {
    const ch = charOf(key)
    if (key.name === "escape" || ch === "q" || ch === "?") {
      this.closeHelp()
      return
    }
    if (key.name === "up" || ch === "k") return this.helpView.scrollBy(-1)
    if (key.name === "down" || ch === "j") return this.helpView.scrollBy(1)
    if (key.name === "pageup") return this.helpView.scrollBy(-12)
    if (key.name === "pagedown") return this.helpView.scrollBy(12)
    if (ch === "g" || key.name === "home") return this.helpView.scrollToTop()
    if (ch === "G" || key.name === "end") return this.helpView.scrollToEnd()
  }

  private clearFilterOrSelection(): void {
    if (this.store.dirScope !== null) {
      this.store.setDirScope(null)
      this.rebuildRows(this.cursorKey)
      this.renderHeader()
      this.setStatus("已取消仅看目录", THEME.muted)
      return
    }
    if (this.store.hasFilter) {
      this.store.setFilter("")
      this.rebuildRows(this.cursorKey)
      this.renderHeader()
      this.setStatus("已清除过滤", THEME.muted)
      return
    }
    if (this.store.selection.size > 0) {
      this.store.clearSelection()
      this.afterSelectionChange()
      this.setStatus("已取消全部选择", THEME.muted)
    }
  }

  private toggleSelection(): void {
    const row = this.listView.currentRow
    if (!row) return
    if (row.kind === "repo") this.store.toggleSelect(row.repo.absPath)
    else this.store.toggleGroup(row.repos)
    this.afterSelectionChange()
  }

  // ── 上下文菜单 / 选择器 / 复制 ──────────────────────────────

  private onRowContextMenuMouse(index: number, x: number, y: number): void {
    if (this.busy || this.mode !== "list" || this.inputBar.isOpen || this.popup.isOpen) return
    this.moveCursorTo(index)
    const row = this.listView.currentRow
    if (!row) return
    void this.openRowContextMenu(row, x, y)
  }

  /** 右键菜单打开时在菜单外再次右键：菜单跟随指针移到新目标，空白处则关闭 */
  private onContextBackdropRightClick(x: number, y: number): void {
    if (this.busy || this.inputBar.isOpen || !this.contextMenu.isOpen) return
    if (this.mode === "list") {
      const rowIndex = this.listView.rowIndexAtScreen(x, y)
      if (rowIndex !== null) {
        this.contextMenu.close()
        this.moveCursorTo(rowIndex)
        const row = this.listView.currentRow
        if (row) {
          void this.openRowContextMenu(row, x, y)
          return
        }
      }
      const detailRepo = this.detailView.currentRepoInfo
      const detailFile = this.detailView.fileIndexAtScreen(x, y)
      if (detailRepo && detailFile !== null) {
        this.openFileContextMenu(detailRepo, detailFile, x, y)
        return
      }
      this.closeContextMenu()
      return
    }
    if (this.mode === "diff") {
      const repo = this.diffView.currentRepoInfo
      const fileIndex = this.diffView.fileIndexAtScreen(x, y)
      if (repo && fileIndex !== null) {
        this.openFileContextMenu(repo, fileIndex, x, y)
        return
      }
      this.closeContextMenu()
    }
  }

  private openContextMenuForCurrent(): void {
    if (this.busy || this.inputBar.isOpen) return
    if (this.mode === "list") {
      const row = this.listView.currentRow
      if (!row) return
      if (this.popup.isOpen) this.closePopup()
      const pos = this.listView.cursorScreenPosition()
      void this.openRowContextMenu(row, pos.x + 6, pos.y)
    } else if (this.mode === "diff") {
      const repo = this.diffView.currentRepoInfo
      if (!repo) return
      if (this.popup.isOpen) this.closePopup()
      const pos = this.diffView.fileScreenPosition()
      this.openFileContextMenu(repo, this.diffView.selectedFileIndex, pos.x + 6, pos.y)
    }
  }

  private async ensureRemotesForMenu(targets: RepoInfo[]): Promise<void> {
    const pending = targets.filter((repo) => !repo.remoteLoaded)
    if (pending.length === 0) return
    await mapPool(pending, 16, async (repo) => {
      try {
        await this.store.ensureRemote(repo)
      } catch {}
    })
  }

  private async openRowContextMenu(row: ListRow, x: number, y: number): Promise<void> {
    if (row.kind === "repo") {
      const selected = this.store.selection
      const multi = selected.size > 1 && selected.has(row.repo.absPath)
      const targets = multi ? this.store.repos.filter((repo) => selected.has(repo.absPath)) : [row.repo]
      const seq = ++this.contextSeq
      if (targets.some((repo) => !repo.remoteLoaded)) {
        await this.ensureRemotesForMenu(targets)
        if (!this.canOpenContextMenu(seq)) return
      }
      const summary = multi ? `已勾选 ${targets.length} 个仓库` : `目标：${row.repo.path}`
      const items = this.buildRepoContextItems(targets)
      this.showContextMenu("仓库操作", summary, items, x, y)
    } else {
      const targets = row.repos
      const seq = ++this.contextSeq
      if (targets.some((repo) => !repo.remoteLoaded)) {
        await this.ensureRemotesForMenu(targets)
        if (!this.canOpenContextMenu(seq)) return
      }
      const dirty = targets.filter((repo) => repo.dirty || repo.error).length
      const summary = `目录 ${row.dir}（${targets.length} 个仓库，${dirty} 个有改动）`
      const items = this.buildDirContextItems(row, targets)
      this.showContextMenu("目录操作", summary, items, x, y)
    }
  }

  private canOpenContextMenu(seq: number): boolean {
    return (
      seq === this.contextSeq &&
      this.mode === "list" &&
      !this.busy &&
      !this.inputBar.isOpen &&
      !this.popup.isOpen &&
      !this.pickerView.isOpen &&
      !this.contextMenu.isOpen
    )
  }

  private showContextMenu(title: string, summary: string, items: ContextMenuItem[], x: number, y: number): void {
    if (this.popup.isOpen) this.closePopup()
    if (this.contextMenu.isOpen) this.contextMenu.close()
    this.contextSeq++
    this.toast.hide()
    this.contextMenu.open({ title, summary, items, x, y })
    this.setHints(HINTS.context)
  }

  private closeContextMenu(): void {
    this.contextSeq++
    if (!this.contextMenu.isOpen) return
    this.contextMenu.close()
    if (this.mode === "list") this.setHints(HINTS.list)
    else if (this.mode === "diff") this.setHints(HINTS.diff)
  }

  private onContextMenuKey(key: KeyEvent): void {
    const ch = charOf(key)
    if (key.name === "escape") {
      this.closeContextMenu()
      return
    }
    if (key.name === "up" || ch === "k") {
      this.contextMenu.move(-1)
      return
    }
    if (key.name === "down" || ch === "j") {
      this.contextMenu.move(1)
      return
    }
    if (key.name === "pageup") {
      this.contextMenu.movePage(-1)
      return
    }
    if (key.name === "pagedown") {
      this.contextMenu.movePage(1)
      return
    }
    if (key.name === "home" || ch === "g") {
      this.contextMenu.moveToStart()
      return
    }
    if (key.name === "end" || ch === "G") {
      this.contextMenu.moveToEnd()
      return
    }
    if (key.name === "return" || key.name === "linefeed") {
      this.contextMenu.confirm()
      return
    }
  }

  private actionAvailability(id: BatchActionId, targets: RepoInfo[]): ActionAvailability {
    const applicable = targets.filter((repo) => unavailableReason(id, repo) === null)
    if (applicable.length === 0) {
      const reasons = [...new Set(targets.map((repo) => unavailableReason(id, repo)).filter(Boolean) as string[])]
      const reason =
        reasons.length === 1 ? reasons[0] : reasons.length > 0 ? `无适用仓库（${reasons.slice(0, 2).join("/")}）` : "不可用"
      return { enabled: false, reason }
    }
    return {
      enabled: true,
      hint: targets.length > 1 && applicable.length < targets.length ? `${applicable.length}/${targets.length}` : undefined,
    }
  }

  private actionMenuItem(
    id: BatchActionId,
    label: string,
    targets: RepoInfo[],
    origin: FlowOrigin,
    group: string,
  ): ContextMenuItem {
    const action = ACTIONS.find((item) => item.id === id)!
    const availability = this.actionAvailability(id, targets)
    return {
      id: `action-${id}`,
      label,
      group,
      enabled: availability.enabled,
      reason: availability.reason,
      hint: availability.hint,
      danger: action.destructive,
      onSelect: () => {
        this.closeContextMenu()
        this.triggerAction(action, targets, origin)
      },
    }
  }

  private appendGitItems(items: ContextMenuItem[], targets: RepoInfo[], origin: FlowOrigin): void {
    const groups: { group: string; entries: [BatchActionId, string][] }[] = [
      {
        group: "同步",
        entries: [
          ["fetch", "获取 Fetch"],
          ["pull", "拉取 Pull"],
          ["push", "推送 Push"],
          ["status", "查看状态 Status"],
          ["log", "查看最近提交 Log"],
        ],
      },
      {
        group: "工作区",
        entries: [
          ["add-all", "暂存全部 Add -A"],
          ["unstage-all", "取消暂存 Unstage"],
          ["commit", "提交… Commit"],
          ["stash", "贮藏 Stash push -u"],
          ["stash-pop", "弹出贮藏 Stash pop"],
          ["discard", "放弃未暂存改动…"],
          ["clean", "清理未跟踪文件…"],
        ],
      },
      {
        group: "分支与重置",
        entries: [
          ["checkout", "切换分支…"],
          ["branch", "新建并切换分支…"],
          ["reset-hard", "重置到指定提交…"],
        ],
      },
    ]
    for (const { group, entries } of groups) {
      for (const [id, label] of entries) {
        items.push(this.actionMenuItem(id, label, targets, origin, group))
      }
    }
  }

  private buildRepoContextItems(targets: RepoInfo[]): ContextMenuItem[] {
    const items: ContextMenuItem[] = []
    const withChanges = targets.find((repo) => repo.changes.length > 0)
    items.push({
      id: "repo-diff",
      label: "查看 Diff",
      group: "常用",
      enabled: Boolean(withChanges),
      reason: withChanges ? undefined : "无改动",
      onSelect: () => {
        this.closeContextMenu()
        if (withChanges) this.enterDiff(withChanges)
      },
    })
    items.push({
      id: "repo-refresh",
      label: targets.length > 1 ? `刷新状态（${targets.length} 个仓库）` : "刷新状态",
      group: "常用",
      enabled: true,
      onSelect: () => {
        this.closeContextMenu()
        void this.refreshTargets(targets)
      },
    })
    items.push({
      id: "repo-copy-rel",
      label: "复制相对路径",
      group: "常用",
      enabled: true,
      onSelect: () => {
        this.closeContextMenu()
        this.copyPaths(targets, false)
      },
    })
    items.push({
      id: "repo-copy-abs",
      label: "复制绝对路径",
      group: "常用",
      enabled: true,
      onSelect: () => {
        this.closeContextMenu()
        this.copyPaths(targets, true)
      },
    })
    const remoteApplicable = targets.filter((repo) => hasRemote(repo))
    items.push({
      id: "repo-copy-remote",
      label: "复制远端地址",
      group: "常用",
      enabled: remoteApplicable.length > 0,
      reason: remoteApplicable.length === 0 ? "无 remote" : undefined,
      hint:
        remoteApplicable.length > 0 && targets.length > 1 && remoteApplicable.length < targets.length
          ? `${remoteApplicable.length}/${targets.length}`
          : undefined,
      onSelect: () => {
        this.closeContextMenu()
        void this.copyRemotes(remoteApplicable)
      },
    })
    this.appendGitItems(items, targets, "context")
    return items
  }

  private buildDirContextItems(row: Extract<ListRow, { kind: "dir" }>, targets: RepoInfo[]): ContextMenuItem[] {
    const items: ContextMenuItem[] = []
    const allSelected = targets.length > 0 && targets.every((repo) => this.store.selection.has(repo.absPath))
    const someSelected = targets.some((repo) => this.store.selection.has(repo.absPath))
    const canFold = !this.store.filterActive
    items.push({
      id: "dir-fold",
      label: row.collapsed ? "展开此目录" : "折叠此目录",
      group: "目录操作",
      enabled: canFold,
      reason: canFold ? undefined : "过滤/仅改动/仅看目录模式下自动展开",
      onSelect: () => {
        this.closeContextMenu()
        if (this.store.filterActive) return
        const wasCollapsed = row.collapsed
        this.store.toggleCollapse(row.dir)
        this.rebuildRows(row.key)
        this.setStatus(`${wasCollapsed ? "已展开" : "已折叠"}目录 ${row.dir}`, THEME.muted)
      },
    })
    items.push({
      id: "dir-only",
      label: "仅看此目录",
      group: "目录操作",
      enabled: true,
      onSelect: () => {
        this.closeContextMenu()
        this.store.setDirScope(row.dir)
        this.rebuildRows(row.key)
        this.renderHeader()
        this.setStatus(`仅看目录: ${row.dir}（按 Esc 或点 [清过滤] 清除）`, THEME.accent)
      },
    })
    items.push({
      id: "dir-select",
      label: allSelected ? "取消选择此目录" : "全选此目录下仓库",
      group: "目录操作",
      enabled: targets.length > 0,
      reason: targets.length > 0 ? undefined : "目录下没有仓库",
      onSelect: () => {
        this.closeContextMenu()
        this.store.toggleGroup(targets)
        this.afterSelectionChange()
        this.setStatus(
          allSelected
            ? `已取消选择目录 ${row.dir} 下 ${targets.length} 个仓库`
            : `已选择目录 ${row.dir} 下 ${targets.length} 个仓库`,
          THEME.accent,
        )
      },
    })
    items.push({
      id: "dir-refresh",
      label: "刷新目录下所有仓库",
      group: "目录操作",
      enabled: targets.length > 0,
      reason: targets.length > 0 ? undefined : "目录下没有仓库",
      onSelect: () => {
        this.closeContextMenu()
        void this.refreshTargets(targets)
      },
    })
    items.push({
      id: "dir-copy-rel",
      label: "复制目录路径",
      group: "目录操作",
      enabled: true,
      onSelect: () => {
        this.closeContextMenu()
        this.copyPlain(row.dir, "目录路径")
      },
    })
    items.push({
      id: "dir-copy-abs",
      label: "复制绝对路径",
      group: "目录操作",
      enabled: true,
      onSelect: () => {
        this.closeContextMenu()
        this.copyPlain(`${this.store.root}/${row.dir}`, "绝对路径")
      },
    })
    this.appendGitItems(items, targets, "context")
    return items
  }

  private openFileContextMenu(repo: RepoInfo, fileIndex: number, x: number, y: number): void {
    const file = repo.changes[fileIndex]
    if (!file) return
    if (this.busy || this.inputBar.isOpen || this.popup.isOpen) return
    this.contextSeq++
    this.toast.hide()
    if (this.popup.isOpen) this.closePopup()
    if (this.contextMenu.isOpen) this.contextMenu.close()
    const fromDiff = this.mode === "diff"
    const group = "文件操作"
    const items: ContextMenuItem[] = []
    const displayPath = repo.path === "." ? file.path : `${repo.path}/${file.path}`
    items.push({
      id: "file-diff",
      label: "查看 Diff",
      group,
      enabled: true,
      onSelect: () => {
        this.closeContextMenu()
        if (fromDiff) void this.diffView.open(repo, fileIndex)
        else this.enterDiff(repo, fileIndex)
      },
    })
    const untracked = file.xy === "??"
    const stageable = untracked || file.xy[1] !== "."
    const unstageable = !untracked && file.xy[0] !== "."
    const discardable = untracked || file.xy[1] !== "."
    items.push({
      id: "file-stage",
      label: "暂存此文件",
      group,
      enabled: stageable,
      reason: stageable ? undefined : "已全部暂存",
      onSelect: () => {
        this.closeContextMenu()
        const action = findFileAction("stage-file")
        if (action) void this.execute(action, file.path, [repo], false)
      },
    })
    items.push({
      id: "file-unstage",
      label: "取消暂存此文件",
      group,
      enabled: unstageable,
      reason: unstageable ? undefined : untracked ? "未跟踪文件" : "无暂存改动",
      onSelect: () => {
        this.closeContextMenu()
        const action = findFileAction("unstage-file")
        if (action) void this.execute(action, file.path, [repo], false)
      },
    })
    items.push({
      id: "file-discard",
      label: untracked ? "删除未跟踪文件…" : "放弃此文件改动…",
      group,
      enabled: discardable,
      reason: discardable ? undefined : "无未暂存改动",
      danger: true,
      onSelect: () => {
        this.closeContextMenu()
        const action = findFileAction(untracked ? "clean-file" : "discard-file")
        if (!action) return
        this.pending = { action, arg: file.path, targets: [repo], origin: "context", returnMode: "list" }
        this.openConfirm()
      },
    })
    items.push({
      id: "file-copy-rel",
      label: "复制相对路径",
      group,
      enabled: true,
      onSelect: () => {
        this.closeContextMenu()
        this.copyPlain(displayPath, "相对路径")
      },
    })
    items.push({
      id: "file-copy-abs",
      label: "复制绝对路径",
      group,
      enabled: true,
      onSelect: () => {
        this.closeContextMenu()
        this.copyPlain(`${repo.absPath}/${file.path}`, "绝对路径")
      },
    })
    this.showContextMenu("文件操作", `目标：${displayPath}`, items, x, y)
  }

  private copyPaths(targets: RepoInfo[], absolute: boolean): void {
    const text = targets.map((repo) => (absolute ? repo.absPath : repo.path)).join("\n")
    const label = targets.length > 1 ? `${targets.length} 个路径` : absolute ? "绝对路径" : "相对路径"
    this.copyPlain(text, label)
  }

  private copyPlain(text: string, label: string): void {
    void copyText(text).then((res) => {
      if (res.ok) this.setStatus(`已复制${label}（${res.method}）`, THEME.green)
      else this.setStatus("复制失败：无法访问剪贴板", THEME.red)
    })
  }

  private remoteUrlOf(repo: RepoInfo): string | undefined {
    if (!hasRemote(repo)) return undefined
    const first = repo.remote.split("; ")[0] ?? ""
    const idx = first.indexOf(" → ")
    const url = idx >= 0 ? first.slice(idx + 3) : first
    return url || undefined
  }

  private async copyRemotes(targets: RepoInfo[]): Promise<void> {
    try {
      for (const repo of targets) {
        if (!repo.remoteLoaded) await this.store.ensureRemote(repo)
      }
    } catch {}
    const urls: string[] = []
    for (const repo of targets) {
      const url = this.remoteUrlOf(repo)
      if (url) urls.push(targets.length > 1 ? `${repo.path}: ${url}` : url)
    }
    if (urls.length === 0) {
      this.setStatus("没有可复制的远端地址", THEME.red)
      return
    }
    const res = await copyText(urls.join("\n"))
    this.setStatus(
      res.ok ? `已复制远端地址（${res.method}）` : "复制失败：无法访问剪贴板",
      res.ok ? THEME.green : THEME.red,
    )
  }

  private choosePrimaryTarget(targets: RepoInfo[]): RepoInfo {
    const row = this.listView.currentRow
    if (row?.kind === "repo" && targets.includes(row.repo)) return row.repo
    return targets[0]!
  }

  private targetSummary(targets: RepoInfo[]): string {
    return targets.length === 1 ? targets[0]!.path : `${targets.length} 个仓库`
  }

  private pickerButtons(): PickerButton[] {
    return [
      { id: "refresh", label: "刷新 r", onClick: () => this.refreshPicker() },
      { id: "manual", label: "手动输入 i", onClick: () => this.manualPickerInput() },
      { id: "cancel", label: "取消 Esc", danger: true, onClick: () => this.cancelPicker() },
    ]
  }

  private commitPickerButtons(): PickerButton[] {
    return [
      { id: "more", label: "加载更多 +", onClick: () => this.loadMoreCommits() },
      { id: "refresh", label: "刷新 r", onClick: () => this.refreshPicker() },
      { id: "manual", label: "手动输入 i", onClick: () => this.manualPickerInput() },
      { id: "cancel", label: "取消 Esc", danger: true, onClick: () => this.cancelPicker() },
    ]
  }

  private refreshPicker(): void {
    const action = this.pickerAction
    const targets = this.pickerTargets
    const origin = this.pickerOrigin
    if (!action) return
    if (this.pickerKind === "branch") this.openBranchPicker(action, targets, origin)
    else if (this.pickerKind === "commit") this.openCommitPicker(action, targets, origin)
  }

  private openBranchPicker(action: ActionDef, targets: RepoInfo[], origin: FlowOrigin): void {
    if (targets.length === 0) return
    this.contextSeq++
    const seq = ++this.pickerSeq
    const primary = this.choosePrimaryTarget(targets)
    this.pickerKind = "branch"
    this.pickerAction = action
    this.pickerTargets = targets
    this.pickerOrigin = origin
    this.pickerPrimary = primary
    this.commitPicker = null
    this.actionTargets = targets
    this.actionOrigin = origin
    this.mode = "picker"
    this.toast.hide()
    this.pickerView.open({
      title: "切换分支",
      summary: `目标：${this.targetSummary(targets)} · 正在读取 ${primary.path} 的分支…`,
      items: [],
      buttons: this.pickerButtons(),
      loading: true,
      emptyText: "没有本地分支（按 i 手动输入）",
    })
    this.updateToolbar()
    this.setHints(HINTS.picker)
    const repoAbs = primary.absPath
    void listBranches(repoAbs).then((res) => {
      if (seq !== this.pickerSeq || !this.pickerView.isOpen || this.pickerKind !== "branch") return
      const items: PickerItem[] = res.branches.map((branch) => ({
        id: branch.name,
        label: branch.name,
        hint: branch.current ? "当前分支" : branch.upstream ? `→ ${branch.upstream}` : branch.date || undefined,
        active: branch.current,
        disabled: branch.current,
        reason: "当前分支",
        onSelect: () => this.choosePickerValue(branch.name),
      }))
      const summary = res.error
        ? `目标：${this.targetSummary(targets)} · 读取 ${primary.path} 的分支失败：${res.error}`
        : `目标：${this.targetSummary(targets)} · 分支来自 ${primary.path}（共 ${res.branches.length} 个本地分支）`
      this.pickerView.update({
        summary,
        items,
        loading: false,
        emptyText: res.error ? `读取分支失败：${res.error}（按 i 手动输入）` : "没有本地分支（按 i 手动输入）",
      })
    })
  }

  private openCommitPicker(action: ActionDef, targets: RepoInfo[], origin: FlowOrigin): void {
    if (targets.length === 0) return
    this.contextSeq++
    const seq = ++this.pickerSeq
    const primary = this.choosePrimaryTarget(targets)
    this.pickerKind = "commit"
    this.pickerAction = action
    this.pickerTargets = targets
    this.pickerOrigin = origin
    this.pickerPrimary = primary
    this.actionTargets = targets
    this.actionOrigin = origin
    this.mode = "picker"
    this.commitPicker = {
      repoAbs: primary.absPath,
      repoPath: primary.path,
      targets,
      origin,
      commits: [],
      hasMore: false,
      loadingMore: true,
    }
    this.toast.hide()
    this.pickerView.open({
      title: "重置到提交",
      summary: `目标：${this.targetSummary(targets)} · 正在读取 ${primary.path} 的最近提交…`,
      items: [],
      buttons: this.commitPickerButtons(),
      loading: true,
      emptyText: "没有提交（按 i 手动输入 ref）",
    })
    this.updateToolbar()
    this.setHints(HINTS.picker)
    void listCommits(primary.absPath, 0, 10).then((res) => {
      if (seq !== this.pickerSeq || !this.pickerView.isOpen || this.pickerKind !== "commit" || !this.commitPicker) return
      const state = this.commitPicker
      state.commits = res.commits
      state.hasMore = res.hasMore
      state.loadingMore = false
      const summary = res.error
        ? `目标：${this.targetSummary(targets)} · 读取 ${primary.path} 的提交失败：${res.error}`
        : `目标：${this.targetSummary(targets)} · 列表来自 ${primary.path}（已加载 ${state.commits.length} 条${res.hasMore ? "，可加载更多" : "，已全部加载"}）`
      this.pickerView.update({
        summary,
        items: this.commitPickerItems(),
        buttons: this.commitPickerButtons(),
        loading: false,
        emptyText: res.error ? `读取提交失败：${res.error}（按 i 手动输入 ref）` : "没有提交（按 i 手动输入 ref）",
      })
    })
  }

  private commitPickerItems(): PickerItem[] {
    const state = this.commitPicker
    if (!state) return []
    return state.commits.map((commit) => ({
      id: commit.hash,
      label: `${commit.short} ${commit.subject}`,
      hint: `${commit.author} · ${commit.date}`,
      onSelect: () => this.choosePickerValue(commit.short),
    }))
  }

  private loadMoreCommits(): void {
    const state = this.commitPicker
    if (!state || !this.pickerAction || state.loadingMore) return
    if (!state.hasMore) {
      this.setStatus("没有更多提交了", THEME.muted)
      return
    }
    state.loadingMore = true
    const seq = ++this.pickerSeq
    this.pickerView.update({ summary: `目标：${this.targetSummary(state.targets)} · 正在加载更多提交…` })
    void listCommits(state.repoAbs, state.commits.length, 10).then((res) => {
      if (seq !== this.pickerSeq || !this.pickerView.isOpen || this.pickerKind !== "commit" || this.commitPicker !== state) return
      state.commits = [...state.commits, ...res.commits]
      state.hasMore = res.error ? true : res.hasMore
      state.loadingMore = false
      const summary = res.error
        ? `目标：${this.targetSummary(state.targets)} · 加载更多失败：${res.error}`
        : `目标：${this.targetSummary(state.targets)} · 列表来自 ${state.repoPath}（已加载 ${state.commits.length} 条${res.hasMore ? "，可加载更多" : "，已全部加载"}）`
      this.pickerView.update({
        summary,
        items: this.commitPickerItems(),
        buttons: this.commitPickerButtons(),
        loading: false,
        emptyText: res.error ? `读取提交失败：${res.error}（按 i 手动输入 ref）` : "没有提交（按 i 手动输入 ref）",
      })
    })
  }

  private choosePickerValue(value: string): void {
    const action = this.pickerAction
    const targets = this.pickerTargets
    const origin = this.pickerOrigin
    if (!action || targets.length === 0) return
    this.pickerSeq++
    this.pickerView.close()
    this.pickerKind = null
    this.pickerAction = null
    this.commitPicker = null
    if (action.id === "reset-hard") {
      this.pending = { action, arg: value, targets, origin, returnMode: "list" }
      this.openConfirm()
      return
    }
    void this.execute(action, value, targets, origin === "context")
  }

  private manualPickerInput(): void {
    const action = this.pickerAction
    const targets = this.pickerTargets
    const origin = this.pickerOrigin
    if (!action) return
    this.pickerSeq++
    this.pickerView.close()
    this.pickerKind = null
    this.pickerAction = null
    this.commitPicker = null
    if (origin === "batch") {
      this.mode = "batch"
      this.batchView.box.visible = true
      this.body.visible = false
      this.updateToolbar()
      this.setHints(HINTS.batch)
    } else {
      this.mode = "list"
      this.body.visible = true
      this.listView.box.visible = true
      this.detailView.box.visible = true
      this.updateToolbar()
    }
    this.openPrompt(action, targets, origin)
  }

  private cancelPicker(): void {
    if (!this.pickerView.isOpen && this.pickerKind === null) return
    const kind = this.pickerKind
    const origin = this.pickerOrigin
    this.pickerSeq++
    this.pickerView.close()
    this.pickerKind = null
    this.pickerAction = null
    this.commitPicker = null
    if (origin === "batch") {
      this.mode = "batch"
      this.batchView.box.visible = true
      this.updateToolbar()
      this.setHints(HINTS.batch)
      this.footer.setStatus("选择要执行的操作", THEME.accent)
    } else {
      this.mode = "list"
      this.updateToolbar()
      this.setHints(HINTS.list)
      this.footer.setStatus("", THEME.muted)
      this.setStatus(kind === "branch" ? "已取消切换分支" : "已取消重置", THEME.muted)
    }
  }

  private onPickerKey(key: KeyEvent): void {
    const ch = charOf(key)
    if (key.name === "escape") {
      this.cancelPicker()
      return
    }
    if (key.name === "up" || ch === "k") {
      this.pickerView.move(-1)
      return
    }
    if (key.name === "down" || ch === "j") {
      this.pickerView.move(1)
      return
    }
    if (key.name === "pageup") {
      this.pickerView.movePage(-1)
      return
    }
    if (key.name === "pagedown") {
      this.pickerView.movePage(1)
      return
    }
    if (ch === "g" || key.name === "home") {
      this.pickerView.moveToStart()
      return
    }
    if (ch === "G" || key.name === "end") {
      this.pickerView.moveToEnd()
      return
    }
    if (key.name === "return" || key.name === "linefeed") {
      this.pickerView.confirm()
      return
    }
    if (ch === "r") {
      this.refreshPicker()
      return
    }
    if (ch === "i") {
      this.manualPickerInput()
      return
    }
    if (ch === "+") {
      this.loadMoreCommits()
      return
    }
  }

  private openFilter(): void {
    if (this.popup.isOpen) this.closePopup()
    this.contextSeq++
    this.toast.hide()
    this.inputKind = "filter"
    this.inputBar.open(
      "过滤",
      "关键词（多词 AND · -排除 · @dirty @behind @selected）",
      this.store.filter,
      "清除 Esc",
    )
    this.setHints(HINTS.filter)
    this.footer.setStatus("过滤中…（Esc 清除过滤）", THEME.accent)
  }

  private openBatchMenu(): void {
    if (this.popup.isOpen) this.closePopup()
    this.contextSeq++
    this.toast.hide()
    const targets = this.targetsForCurrent()
    if (targets.length === 0) {
      this.setStatus("没有目标仓库", THEME.red)
      return
    }
    const row = this.listView.currentRow
    const label =
      row?.kind === "repo" ? row.repo.path : row?.kind === "dir" ? `目录 ${row.dir}（${row.repos.length} 仓库）` : "-"
    const items: BatchMenuItem[] = ACTIONS.map((action) => {
      const availability = this.actionAvailability(action.id, targets)
      return { action, enabled: availability.enabled, reason: availability.reason, hint: availability.hint }
    })
    this.actionTargets = targets
    this.actionOrigin = "batch"
    this.batchView.show(items, targets, this.store.selection.size, label)
    this.mode = "batch"
    this.pending = null
    this.body.visible = false
    this.batchView.box.visible = true
    this.updateToolbar()
    this.setHints(HINTS.batch)
    this.footer.setStatus("选择要执行的操作", THEME.accent)
  }

  private onBatchKey(key: KeyEvent): void {
    if (key.name === "escape") {
      this.backToList("已取消")
      return
    }
    const ch = charOf(key)
    if (!ch || ch.length !== 1) return
    const action = findActionByKey(ch)
    if (!action) return
    const availability = this.actionAvailability(action.id, this.actionTargets)
    if (!availability.enabled) {
      this.setStatus(`${action.title} 不可用：${availability.reason ?? "无适用仓库"}`, THEME.muted)
      return
    }
    this.triggerAction(action, this.actionTargets, "batch")
  }

  private triggerAction(action: ActionDef, targets = this.actionTargets, origin: FlowOrigin = this.actionOrigin): void {
    if (this.busy || this.inputBar.isOpen) return
    if (targets.length === 0) {
      this.setStatus("没有目标仓库", THEME.red)
      return
    }
    this.actionTargets = targets
    this.actionOrigin = origin
    if (action.id === "checkout") {
      this.openBranchPicker(action, targets, origin)
      return
    }
    if (action.id === "reset-hard") {
      this.openCommitPicker(action, targets, origin)
      return
    }
    if (action.prompt) {
      this.openPrompt(action, targets, origin)
      return
    }
    if (action.destructive) {
      this.pending = { action, arg: "", targets, origin, returnMode: "list" }
      this.openConfirm()
      return
    }
    void this.execute(action, "", targets, true)
  }

  private openPrompt(action: ActionDef, targets: RepoInfo[], origin: FlowOrigin): void {
    if (!action.prompt) return
    this.toast.hide()
    this.actionTargets = targets
    this.actionOrigin = origin
    this.promptAction = action
    this.inputKind = "prompt"
    this.inputBar.open(action.prompt.label, action.prompt.placeholder, "")
    this.setHints(HINTS.prompt)
    this.footer.setStatus(`${action.title} → ${targets.length} 个仓库，等待输入…`, THEME.accent)
  }

  private openConfirm(): void {
    if (!this.pending) return
    this.pending.returnMode =
      this.mode === "diff"
        ? "diff"
        : this.mode === "batch" || (this.mode === "picker" && this.pickerOrigin === "batch")
          ? "batch"
          : "list"
    this.contextMenu.close()
    this.pickerView.close()
    this.toast.hide()
    this.confirmView.show(this.pending.action, this.pending.arg, this.pending.targets)
    this.mode = "confirm"
    this.batchView.close()
    this.body.visible = false
    this.confirmView.open()
    this.updateToolbar()
    this.setHints(HINTS.confirm)
    this.footer.setStatus("", THEME.muted)
    this.setStatus("等待确认…", THEME.red)
  }

  private onConfirmKey(key: KeyEvent): void {
    const ch = charOf(key)
    if (ch === "y" || ch === "Y") {
      this.confirmYes()
      return
    }
    if (ch === "n" || ch === "N" || key.name === "escape") {
      this.confirmNo()
    }
  }

  private confirmYes(): void {
    const op = this.pending
    this.pending = null
    this.confirmView.close()
    if (!op) {
      this.backToList()
      return
    }
    void this.execute(op.action, op.arg, op.targets, true)
  }

  private confirmNo(): void {
    const op = this.pending
    this.pending = null
    this.confirmView.close()
    const returnMode = op?.returnMode ?? "list"
    if (returnMode === "diff") {
      this.mode = "diff"
      this.listView.box.visible = false
      this.detailView.box.visible = false
      this.diffView.box.visible = true
      this.body.visible = true
      this.updateToolbar()
      this.setHints(HINTS.diff)
      this.setStatus("已取消", THEME.muted)
      return
    }
    if (returnMode === "batch") {
      this.openBatchMenu()
      return
    }
    this.backToList("已取消", THEME.muted)
  }

  private async execute(action: ActionDef, arg: string, targets: RepoInfo[], skipUnavailable = false): Promise<void> {
    this.busy = true
    this.mode = "result"
    this.batchView.close()
    this.confirmView.close()
    this.resultView.close()
    this.body.visible = false
    this.updateToolbar()
    this.setHints("执行中…  Ctrl+C 退出")
    this.footer.setStatus(`正在执行 ${action.title}（0/${targets.length}）…`, THEME.yellow)

    const title = `${action.title}${arg ? ` ${arg}` : ""}`
    try {
      const skipFn = skipUnavailable ? (repo: RepoInfo) => unavailableReason(action.id, repo) : undefined
      const results = await runBatch(
        targets,
        action,
        arg,
        (done, total) => {
          this.footer.setStatus(`正在执行 ${action.title}（${done}/${total}）…`, THEME.yellow)
        },
        skipFn,
      )

      this.resultView.show(title, results)
      const ok = results.filter((result) => result.ok && !result.skipped).length
      const fail = results.filter((result) => !result.ok && !result.skipped).length
      const skipped = results.filter((result) => result.skipped).length
      this.footer.setStatus(`正在刷新 ${targets.length} 个仓库状态…`, THEME.yellow)

      let refreshError: string | null = null
      try {
        await this.store.refresh(targets, (done, total) => {
          this.footer.setStatus(`正在刷新状态（${done}/${total}）…`, THEME.yellow)
        })
      } catch (err) {
        refreshError = err instanceof Error ? err.message : String(err)
      }

      this.rebuildRows(this.cursorKey)
      this.renderHeader()
      this.busy = false
      this.setHints(HINTS.result)
      this.footer.setStatus("", THEME.muted)
      const skipText = skipped > 0 ? ` · 跳过 ${skipped}` : ""
      const refreshText = refreshError ? `（状态刷新失败: ${refreshError}）` : "（状态已刷新）"
      this.setStatus(
        `${title}: 成功 ${ok} · 失败 ${fail}${skipText}${refreshText}`,
        fail > 0 || refreshError ? THEME.red : THEME.green,
      )
    } catch (err) {
      this.busy = false
      this.backToList(`执行失败: ${err instanceof Error ? err.message : String(err)}`, THEME.red)
    }
  }

  private onResultKey(key: KeyEvent): void {
    const ch = charOf(key)
    if (key.name === "escape" || ch === "q") {
      this.backToList("返回列表")
      return
    }
    if (key.name === "up" || ch === "k") return this.resultView.scrollBy(-1)
    if (key.name === "down" || ch === "j") return this.resultView.scrollBy(1)
    if (key.name === "pageup") return this.resultView.scrollBy(-15)
    if (key.name === "pagedown") return this.resultView.scrollBy(15)
    if (ch === "g" || key.name === "home") return this.resultView.scrollToTop()
    if (ch === "G" || key.name === "end") return this.resultView.scrollToEnd()
  }

  private onInputKey(key: KeyEvent): void {
    if (key.name !== "escape") return
    this.cancelInput()
  }

  private cancelInput(): void {
    const kind = this.inputKind
    this.closeInput()
    if (kind === "filter") {
      if (this.store.hasFilter) {
        this.store.setFilter("")
        this.rebuildRows(this.cursorKey)
        this.renderHeader()
      }
      this.setStatus("已清除过滤", THEME.muted)
    } else {
      this.setStatus("已取消", THEME.muted)
    }
  }

  private onInputChange(): void {
    if (this.inputKind !== "filter") return
    this.store.setFilter(this.inputBar.input.value)
    this.rebuildRows(this.cursorKey)
    this.renderHeader()
    this.footer.setStatus(`过滤: ${this.store.filter || "(空)"} → ${this.store.visibleRepos().length} 个仓库`, THEME.accent)
  }

  private onInputSubmit(): void {
    if (this.inputKind === "filter") {
      this.closeInput()
      this.setStatus(`已过滤: ${this.store.filter || "(空)"}`, THEME.muted)
      return
    }
    if (this.inputKind !== "prompt" || !this.promptAction) return

    const action = this.promptAction
    const value = this.inputBar.input.value.trim()
    const arg = value || (action.id === "reset-hard" ? "HEAD" : "")
    if (!arg) {
      this.footer.setStatus("请输入内容（Esc 取消）", THEME.red)
      return
    }

    const targets = this.actionTargets
    const origin = this.actionOrigin
    if (targets.length === 0) {
      this.setStatus("没有目标仓库", THEME.red)
      return
    }
    const invalid = validateActionArg(action.id, arg)
    if (invalid) {
      this.footer.setStatus(`${invalid}（Esc 取消）`, THEME.red)
      return
    }
    this.closeInput()
    if (action.destructive) {
      this.pending = { action, arg, targets, origin, returnMode: "list" }
      this.openConfirm()
      return
    }
    void this.execute(action, arg, targets, true)
  }

  private closeInput(): void {
    this.inputKind = null
    this.promptAction = null
    this.inputBar.close()
    this.footer.setStatus(this.mode === "batch" ? "选择要执行的操作" : "", THEME.muted)
    this.setHints(this.mode === "batch" ? HINTS.batch : HINTS.list)
  }

  private backToList(message?: string, color: string = THEME.muted): void {
    this.mode = "list"
    this.pending = null
    this.contextSeq++
    if (this.popup.isOpen) this.closePopup()
    if (this.contextMenu.isOpen) this.contextMenu.close()
    this.pickerSeq++
    if (this.pickerView.isOpen) this.pickerView.close()
    this.pickerKind = null
    this.pickerAction = null
    this.commitPicker = null
    this.batchView.close()
    this.resultView.close()
    this.confirmView.close()
    this.helpView.close()
    this.diffView.close()
    this.listView.box.visible = true
    this.detailView.box.visible = true
    this.body.visible = true
    this.updateToolbar()
    this.setHints(HINTS.list)
    this.footer.setStatus("", THEME.muted)
    if (message !== undefined) this.setStatus(message, color)
    this.afterCursorMove()
    this.renderHeader()
  }

  private layout(): void {
    const width = Math.max(40, this.renderer.terminalWidth)
    const stacked = width < 108
    this.body.flexDirection = stacked ? "column" : "row"
    this.listView.box.height = stacked ? "55%" : "100%"
    this.detailView.box.height = stacked ? "45%" : "100%"
    const listWidth = stacked ? width : Math.floor(width * 0.58)
    this.listView.setWidth(listWidth)
    this.detailView.setWidth(stacked ? width : width - listWidth)
    this.diffView.setWidth(width)
    this.helpView.setWidth(width)
    this.resultView.setWidth(width)
    this.toolbar.setWidth(width)
    this.header.setWidth(width)
    this.footer.setWidth(width)
    this.toast.reposition()
  }

  private onResize(): void {
    this.contextSeq++
    if (this.popup.isOpen) this.closePopup()
    if (this.contextMenu.isOpen) this.closeContextMenu()
    this.layout()
    this.diffView.resize()
    if (this.pickerView.isOpen) this.pickerView.layout()
    this.toast.reposition()
    this.updateDetail()
    this.renderHeader()
  }

  private quit(): void {
    this.toast.hide()
    killActiveGitProcesses()
    this.renderer.keyInput.off("keypress", this.keyHandler)
    this.renderer.off("resize", this.resizeHandler)
    this.renderer.destroy()
    process.exit(0)
  }
}
