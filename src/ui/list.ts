import {
  BoxRenderable,
  ScrollBoxRenderable,
  StyledText,
  TextRenderable,
  bg,
  fg,
  type CliRenderer,
  type TextChunk,
} from "@opentui/core"
import type { ListRow, RepoInfo } from "../types"
import { THEME } from "./theme"
import { fitDisplay, padDisplay, truncateDisplay } from "./text"

const SEL_W = 4
const DOT_W = 2
const BRANCH_W = 14
const SYNC_W = 9

export type RowClickAction = "cursor" | "toggle" | "fold"


function syncLabel(repo: RepoInfo): string {
  const parts: string[] = []
  const changes = repo.staged + repo.unstaged + repo.untracked
  if (repo.dirty && changes > 0) parts.push(`±${changes}`)
  if (repo.ahead > 0) parts.push(`+${repo.ahead}`)
  if (repo.behind > 0) parts.push(`-${repo.behind}`)
  return parts.join(" ")
}

function chunk(text: string, color: string, bgColor?: string): TextChunk {
  const styled = fg(color)(text)
  return bgColor ? bg(bgColor)(styled) : styled
}

export class RepoListView {
  readonly box: BoxRenderable
  readonly scroll: ScrollBoxRenderable
  /** 左键点击行回调：toggle 表示点击复选框/双击仓库行，fold 表示点击目录箭头/双击目录行 */
  onRowClick?: (index: number, action: RowClickAction) => void
  /** 右键点击行回调（终端坐标），不改变勾选/折叠状态 */
  onRowContextMenu?: (index: number, x: number, y: number) => void
  private rows: ListRow[] = []
  private rowKeys: string[] = []
  private elements: TextRenderable[] = []
  private cursor = 0
  private innerWidth = 80
  private boxWidth: number
  private selection: Set<string>
  private lastClick: { key: string; at: number } | null = null
  private hoveredIndex = -1
  private hoverPart: "checkbox" | "fold" | null = null

  constructor(
    private renderer: CliRenderer,
    selection: Set<string>,
  ) {
    this.selection = selection
    this.boxWidth = Math.max(40, Math.floor((renderer.terminalWidth * 58) / 100))
    this.box = new BoxRenderable(renderer, {
      id: "repo-list",
      width: this.boxWidth,
      height: "100%",
      flexShrink: 0,
      border: true,
      borderStyle: "single",
      borderColor: THEME.border,
      backgroundColor: THEME.panel,
      title: " 仓库 ",
      titleColor: THEME.accent,
      titleAlignment: "left",
    })
    this.scroll = new ScrollBoxRenderable(renderer, {
      id: "repo-scroll",
      width: "100%",
      height: "100%",
      scrollY: true,
      scrollX: false,
      viewportCulling: true,
      backgroundColor: THEME.panel,
      viewportOptions: { backgroundColor: THEME.panel },
      contentOptions: { backgroundColor: THEME.panel },
      scrollbarOptions: {
        trackOptions: { foregroundColor: THEME.border, backgroundColor: THEME.panel },
      },
    })
    // 列表滚动由滚轮/滚动条和键盘共同驱动，禁止 ScrollBox 抢占焦点导致方向键双重滚动
    this.scroll.focusable = false
    this.box.add(this.scroll)
  }

  setTitle(title: string): void {
    this.box.title = title
  }

  get currentRow(): ListRow | undefined {
    return this.rows[this.cursor]
  }

  get rowCount(): number {
    return this.rows.length
  }

  get cursorIndex(): number {
    return this.cursor
  }

  /** 当前光标行的屏幕坐标，供键盘打开上下文菜单时定位 */
  cursorScreenPosition(): { x: number; y: number } {
    const el = this.elements[this.cursor]
    return { x: el?.screenX ?? 2, y: el?.screenY ?? 3 }
  }

  /** 终端坐标命中的行索引（仅列表可见区域内），供右键菜单跟随指针重新定位 */
  rowIndexAtScreen(x: number, y: number): number | null {
    const bx = this.box.screenX
    const by = this.box.screenY
    const bw = this.box.width
    const bh = this.box.height
    if (x <= bx || x >= bx + bw - 1 || y <= by || y >= by + bh - 1) return null
    for (let i = 0; i < this.elements.length; i++) {
      const el = this.elements[i]
      if (!el || el.visible === false) continue
      if (el.screenY === y) return i
    }
    return null
  }

  setRows(rows: ListRow[], cursorKey?: string | null): void {
    const prevKey = cursorKey ?? this.currentRow?.key ?? null
    const sameKeys =
      rows.length === this.rowKeys.length && rows.every((row, index) => row.key === this.rowKeys[index])
    this.rows = rows
    if (this.hoveredIndex >= rows.length) {
      this.hoveredIndex = -1
      this.hoverPart = null
    }

    if (!sameKeys) {
      this.rowKeys = rows.map((row) => row.key)
      this.hoveredIndex = -1
      this.hoverPart = null
      this.clearElements()
      this.innerWidth = this.computeInnerWidth()
      for (let i = 0; i < rows.length; i++) {
        const el = new TextRenderable(this.renderer, {
          id: `repo-row-${i}`,
          content: "",
          fg: THEME.text,
          bg: THEME.panel,
          selectable: false,
          wrapMode: "none",
          onMouseDown: (event) => {
            if (event.button === 0) this.handleRowMouseDown(i, event.x)
            else if (event.button === 2) this.onRowContextMenu?.(i, event.x, event.y)
          },
          onMouseOver: (event) => this.updateHover(i, event.x),
          onMouseMove: (event) => this.updateHover(i, event.x),
          onMouseOut: () => this.clearHover(i),
        })
        this.elements.push(el)
        this.scroll.add(el)
      }
    }

    let index = prevKey ? rows.findIndex((row) => row.key === prevKey) : -1
    if (index < 0) index = rows.length > 0 ? Math.min(this.cursor, rows.length - 1) : 0
    this.cursor = index
    this.refreshAll()
    this.scrollToCursor()
  }

  moveCursor(delta: number): void {
    this.moveCursorTo(this.cursor + delta)
  }

  moveCursorTo(index: number): void {
    if (this.rows.length === 0) return
    const next = Math.max(0, Math.min(this.rows.length - 1, index))
    if (next === this.cursor) return
    const prev = this.cursor
    this.cursor = next
    this.paintRow(prev)
    this.paintRow(next)
    this.scrollToCursor()
  }

  /** 移动光标到指定 key 对应的行，不存在时返回 false */
  moveCursorToKey(key: string): boolean {
    const index = this.rowKeys.indexOf(key)
    if (index < 0) return false
    this.moveCursorTo(index)
    return true
  }

  refreshAll(): void {
    for (let i = 0; i < this.rows.length; i++) this.paintRow(i)
  }

  /** 由 App 根据终端宽度与响应式布局设置列表宽度 */
  setWidth(width: number): void {
    const next = Math.max(24, Math.floor(width))
    if (next === this.boxWidth) return
    this.boxWidth = next
    this.box.width = next
    this.innerWidth = Math.max(20, next - 5)
    this.refreshAll()
    this.scrollToCursor()
  }

  resize(): void {
    this.innerWidth = this.computeInnerWidth()
    this.refreshAll()
    this.scrollToCursor()
  }

  private computeInnerWidth(): number {
    return Math.max(20, this.boxWidth - 5)
  }

  private clearElements(): void {
    for (const el of this.elements) {
      this.scroll.remove(el)
      el.destroy()
    }
    this.elements = []
  }

  private handleRowMouseDown(index: number, x: number): void {
    const row = this.rows[index]
    if (!row) return
    const el = this.elements[index]
    const relX = x - (el?.screenX ?? 1)
    const inCheckbox = relX >= 0 && relX < SEL_W
    if (inCheckbox) {
      this.lastClick = null
      this.onRowClick?.(index, "toggle")
      return
    }
    if (row.kind === "dir") {
      const arrowCol = SEL_W + row.depth * 2
      if (relX >= arrowCol && relX < arrowCol + 2) {
        this.lastClick = null
        this.onRowClick?.(index, "fold")
        return
      }
    }
    const now = Date.now()
    const isDouble = this.lastClick !== null && this.lastClick.key === row.key && now - this.lastClick.at <= 400
    if (isDouble) {
      this.lastClick = null
      this.onRowClick?.(index, row.kind === "dir" ? "fold" : "toggle")
      return
    }
    this.lastClick = { key: row.key, at: now }
    this.onRowClick?.(index, "cursor")
  }

  private updateHover(index: number, x?: number): void {
    const row = this.rows[index]
    if (!row) return
    let part: "checkbox" | "fold" | null = null
    if (x !== undefined) {
      const el = this.elements[index]
      const relX = x - (el?.screenX ?? 1)
      if (relX >= 0 && relX < SEL_W) part = "checkbox"
      else if (row.kind === "dir") {
        const arrowCol = SEL_W + row.depth * 2
        if (relX >= arrowCol && relX < arrowCol + 2) part = "fold"
      }
    }
    if (this.hoveredIndex === index && this.hoverPart === part) return
    const prev = this.hoveredIndex
    this.hoveredIndex = index
    this.hoverPart = part
    if (prev !== index && prev >= 0) this.paintRow(prev)
    this.paintRow(index)
  }

  private clearHover(index: number): void {
    if (this.hoveredIndex !== index) return
    this.hoveredIndex = -1
    this.hoverPart = null
    this.paintRow(index)
  }

  private rowSelected(row: ListRow): boolean {
    if (row.kind === "repo") return this.selection.has(row.repo.absPath)
    return row.repos.length > 0 && row.repos.every((repo) => this.selection.has(repo.absPath))
  }

  private paintRow(index: number): void {
    const row = this.rows[index]
    const el = this.elements[index]
    if (!row || !el) return
    const isCursor = index === this.cursor
    const isHovered = index === this.hoveredIndex
    const isSelected = this.rowSelected(row)
    el.content = this.buildRow(row, index)
    el.bg = isCursor ? THEME.cursorBg : isHovered ? THEME.hoverBg : isSelected ? THEME.selectedBg : THEME.panel
  }

  private scrollToCursor(): void {
    const total = this.rows.length
    if (total === 0) {
      this.scroll.scrollTo(0)
      return
    }
    const viewH = Math.max(1, this.scroll.viewport.height)
    const current = this.scroll.scrollTop
    let target = current
    if (this.cursor < current) target = this.cursor
    else if (this.cursor >= current + viewH) target = this.cursor - viewH + 1
    target = Math.max(0, Math.min(Math.max(0, total - viewH), target))
    if (target !== current) this.scroll.scrollTo(target)
  }

  private buildRow(row: ListRow, index: number): StyledText {
    const isCursor = index === this.cursor
    const isHovered = index === this.hoveredIndex
    const hoverPart = isHovered ? this.hoverPart : null
    const width = this.innerWidth

    if (row.kind === "dir") {
      const allSelected = this.rowSelected(row)
      const selectedCount = row.repos.filter((repo) => this.selection.has(repo.absPath)).length
      const rowBg = isCursor ? THEME.cursorBg : isHovered ? THEME.hoverBg : allSelected ? THEME.selectedBg : undefined
      const marker = allSelected ? "[x] " : selectedCount > 0 ? "[-] " : "[ ] "
      const markerColor =
        hoverPart === "checkbox"
          ? THEME.bright
          : allSelected
            ? THEME.accent
            : selectedCount > 0
              ? THEME.yellow
              : THEME.dim
      const dirtyCount = row.repos.filter((repo) => repo.dirty || repo.error).length
      const arrow = row.collapsed ? "▸" : "▾"
      let label = `${arrow} ${row.label}  (${row.repos.length})`
      if (dirtyCount > 0) label += `  ●${dirtyCount}`
      if (selectedCount > 0) label += `  ✓${selectedCount}`
      const indent = "  ".repeat(row.depth)
      const text = padDisplay(truncateDisplay(indent + label, width - SEL_W), width - SEL_W)
      const arrowColor = hoverPart === "fold" ? THEME.bright : row.collapsed ? THEME.yellow : THEME.accent
      return new StyledText([
        chunk(marker, markerColor, rowBg),
        chunk(indent, THEME.dim, rowBg),
        chunk(arrow, arrowColor, rowBg),
        chunk(text.slice(indent.length + 1), isCursor || isHovered ? THEME.bright : THEME.groupFg, rowBg),
      ])
    }

    const repo = row.repo
    const selected = this.selection.has(repo.absPath)
    const rowBg = isCursor ? THEME.cursorBg : isHovered ? THEME.hoverBg : selected ? THEME.selectedBg : undefined
    const indent = "  ".repeat(row.depth)

    const marker = selected ? "[x] " : "[ ] "
    const dot = repo.error ? "✕ " : repo.dirty ? "● " : "○ "
    const dotColor = repo.error ? THEME.red : repo.dirty ? THEME.yellow : THEME.dim

    const compact = width < 52
    const branchW = compact ? 0 : BRANCH_W
    const syncW = compact ? 0 : SYNC_W
    const pathW = Math.max(6, width - SEL_W - indent.length - DOT_W - branchW - syncW)
    const pathText = padDisplay(truncateDisplay(repo.name, pathW), pathW)
    const branchText = branchW > 0 ? padDisplay(truncateDisplay(repo.branch, branchW), branchW) : ""
    const syncText = syncW > 0 ? padDisplay(truncateDisplay(syncLabel(repo), syncW), syncW, "right") : ""

    let pathColor: string = THEME.text
    if (isCursor || isHovered || selected) pathColor = THEME.bright
    if (repo.error) pathColor = THEME.red

    const branchColor = repo.error ? THEME.red : THEME.magenta
    const changeCount = repo.staged + repo.unstaged + repo.untracked
    const syncColor = repo.behind > 0 ? THEME.red : repo.ahead > 0 ? THEME.green : repo.dirty && changeCount > 0 ? THEME.yellow : THEME.muted
    const markerColor = hoverPart === "checkbox" ? THEME.bright : selected ? THEME.accent : THEME.dim

    const chunks: TextChunk[] = [
      chunk(marker, markerColor, rowBg),
      chunk(indent, THEME.dim, rowBg),
      chunk(dot, dotColor, rowBg),
      chunk(pathText, pathColor, rowBg),
    ]
    if (branchW > 0) chunks.push(chunk(branchText, branchColor, rowBg))
    if (syncW > 0) chunks.push(chunk(syncText, syncColor, rowBg))
    const used = SEL_W + indent.length + DOT_W + pathW + branchW + syncW
    if (used < width) chunks.push(chunk(" ".repeat(width - used), THEME.text, rowBg))
    return new StyledText(chunks)
  }
}
