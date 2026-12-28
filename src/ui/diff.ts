import {
  BoxRenderable,
  ScrollBoxRenderable,
  StyledText,
  TextRenderable,
  bold,
  fg,
  type CliRenderer,
  type TextChunk,
} from "@opentui/core"
import { loadFileDiff } from "../core/diff"
import type { ChangedFile, DiffLine, FileDiff, RepoInfo } from "../types"
import { ResponsiveButtonBar, type ButtonDef } from "./chrome"
import { THEME } from "./theme"
import { padDisplay, truncateDisplay } from "./text"

function fileKey(repoAbs: string, file: ChangedFile): string {
  return `${repoAbs}::${file.xy}:${file.path}`
}

function xyColor(xy: string): string {
  if (xy === "??") return THEME.muted
  return xy[0] !== "." ? THEME.green : THEME.yellow
}

export class DiffView {
  readonly box: BoxRenderable
  onBack?: () => void
  onToolbarOverflow?: (hidden: ButtonDef[], anchorX: number) => void
  onFileContextMenu?: (repo: RepoInfo, fileIndex: number, x: number, y: number) => void
  onBeforeAction?: () => void
  private toolbar: ResponsiveButtonBar
  private content: BoxRenderable
  private leftBox: BoxRenderable
  private rightBox: BoxRenderable
  private fileScroll: ScrollBoxRenderable
  private diffScroll: ScrollBoxRenderable
  private diffText: TextRenderable
  private fileEls: TextRenderable[] = []

  private repo: RepoInfo | null = null
  private files: ChangedFile[] = []
  private selected = 0
  private hoveredFile = -1
  private cache = new Map<string, FileDiff>()
  private loadingKey: string | null = null
  private loadSeq = 0
  private innerFileWidth = 30
  private leftWidth = 30
  private totalWidth: number

  constructor(private renderer: CliRenderer) {
    this.totalWidth = renderer.terminalWidth
    this.box = new BoxRenderable(renderer, {
      id: "diff-view",
      width: "100%",
      height: "100%",
      visible: false,
      flexDirection: "column",
      backgroundColor: THEME.bg,
    })
    this.toolbar = new ResponsiveButtonBar(renderer, {
      id: "diff-toolbar",
      bg: THEME.panelAlt,
      paddingLeft: 1,
      onOverflow: (hidden, anchorX) => this.onToolbarOverflow?.(hidden, anchorX),
    })
    const act = (fn: () => void) => () => {
      this.onBeforeAction?.()
      fn()
    }
    this.toolbar.setButtons([
      { label: "← 返回 Esc", onClick: act(() => this.onBack?.()) },
      { label: "文件↑ k", onClick: act(() => void this.moveSelection(-1)) },
      { label: "文件↓ j", onClick: act(() => void this.moveSelection(1)) },
      { label: "上页 PgUp", onClick: act(() => this.scrollViewport(-0.85)) },
      { label: "下页 PgDn", onClick: act(() => this.scrollViewport(0.85)) },
      { label: "顶部 g", onClick: act(() => this.scrollToTop()) },
      { label: "底部 G", onClick: act(() => this.scrollToBottom()) },
    ])
    this.content = new BoxRenderable(renderer, {
      id: "diff-body",
      width: "100%",
      flexGrow: 1,
      flexDirection: "row",
      backgroundColor: THEME.bg,
    })

    this.leftBox = new BoxRenderable(renderer, {
      id: "diff-files",
      width: 30,
      height: "100%",
      flexShrink: 0,
      border: true,
      borderStyle: "single",
      borderColor: THEME.border,
      backgroundColor: THEME.panel,
      title: " 变更文件 ",
      titleColor: THEME.accent,
      titleAlignment: "left",
    })
    this.fileScroll = new ScrollBoxRenderable(renderer, {
      id: "diff-file-scroll",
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
    this.fileScroll.focusable = false
    this.leftBox.add(this.fileScroll)

    this.rightBox = new BoxRenderable(renderer, {
      id: "diff-content",
      flexGrow: 1,
      height: "100%",
      border: true,
      borderStyle: "single",
      borderColor: THEME.border,
      backgroundColor: THEME.panel,
      title: " Diff ",
      titleColor: THEME.accent,
      titleAlignment: "left",
    })
    this.diffScroll = new ScrollBoxRenderable(renderer, {
      id: "diff-content-scroll",
      width: "100%",
      height: "100%",
      scrollY: true,
      scrollX: false,
      backgroundColor: THEME.panel,
      viewportOptions: { backgroundColor: THEME.panel },
      contentOptions: { backgroundColor: THEME.panel },
      scrollbarOptions: {
        trackOptions: { foregroundColor: THEME.border, backgroundColor: THEME.panel },
      },
    })
    this.diffScroll.focusable = false
    this.diffText = new TextRenderable(renderer, {
      id: "diff-text",
      content: "",
      fg: THEME.text,
      bg: THEME.panel,
      selectable: false,
      width: "100%",
      wrapMode: "word",
    })
    this.diffScroll.add(this.diffText)
    this.rightBox.add(this.diffScroll)

    this.content.add(this.leftBox)
    this.content.add(this.rightBox)
    this.box.add(this.toolbar.box)
    this.box.add(this.content)
  }

  get currentFile(): ChangedFile | undefined {
    return this.files[this.selected]
  }

  get currentRepoInfo(): RepoInfo | null {
    return this.repo
  }

  get selectedFileIndex(): number {
    return this.selected
  }

  fileScreenPosition(): { x: number; y: number } {
    const el = this.fileEls[this.selected]
    return { x: el?.screenX ?? 2, y: el?.screenY ?? 4 }
  }

  /** 终端坐标命中的变更文件索引（左侧文件面板内），供右键菜单跟随指针重新定位 */
  fileIndexAtScreen(x: number, y: number): number | null {
    if (!this.repo) return null
    const bx = this.leftBox.screenX
    const by = this.leftBox.screenY
    const bw = this.leftBox.width
    const bh = this.leftBox.height
    if (x <= bx || x >= bx + bw - 1 || y <= by || y >= by + bh - 1) return null
    const sy = this.fileScroll.screenY
    const sh = this.fileScroll.height
    if (y < sy || y >= sy + sh) return null
    for (let i = 0; i < this.fileEls.length; i++) {
      const el = this.fileEls[i]
      if (!el || el.visible === false) continue
      if (el.screenY === y) return i
    }
    return null
  }

  async open(repo: RepoInfo, fileIndex = 0): Promise<void> {
    this.loadSeq++
    this.cache.clear()
    this.loadingKey = null
    this.repo = repo
    this.files = [...repo.changes]
    this.hoveredFile = -1
    this.box.visible = true
    this.toolbar.resetHover()
    this.setWidth(this.renderer.terminalWidth)
    this.buildFileList()
    if (this.files.length === 0) {
      this.leftBox.title = " 变更文件 (0) "
      this.rightBox.title = " Diff "
      this.diffText.content = new StyledText([fg(THEME.green)("\n 该仓库没有未提交的变更文件\n")])
      this.diffScroll.scrollTo(0)
      return
    }
    await this.selectFile(fileIndex)
  }

  close(): void {
    this.loadSeq++
    this.loadingKey = null
    this.cache.clear()
    this.box.visible = false
  }

  async moveSelection(delta: number): Promise<void> {
    if (this.files.length === 0) return
    const next = Math.max(0, Math.min(this.files.length - 1, this.selected + delta))
    if (next === this.selected) return
    await this.selectFile(next)
  }

  scrollViewport(delta: number): void {
    this.diffScroll.scrollBy(delta, "viewport")
  }

  scrollToTop(): void {
    this.diffScroll.scrollTo(0)
  }

  scrollToBottom(): void {
    this.diffScroll.scrollTo(Infinity)
  }

  setWidth(width: number): void {
    this.totalWidth = Math.max(40, Math.floor(width))
    this.toolbar.setWidth(this.totalWidth)
    this.leftWidth = Math.max(24, Math.min(42, Math.floor(this.totalWidth * 0.3)))
    this.leftBox.width = this.leftWidth
    this.innerFileWidth = Math.max(12, this.leftWidth - 6)
    this.paintFileList()
  }

  resize(): void {
    this.setWidth(this.renderer.terminalWidth)
  }

  private async selectFile(index: number): Promise<void> {
    if (this.files.length === 0) return
    this.selected = Math.max(0, Math.min(this.files.length - 1, index))
    this.paintFileList()
    const el = this.fileEls[this.selected]
    if (el) this.fileScroll.scrollChildIntoView(el, { align: "nearest" })

    const repo = this.repo
    const file = this.files[this.selected]
    if (!repo || !file) return
    this.diffScroll.scrollTo(0)
    this.rightBox.title = ` Diff · ${truncateDisplay(file.path, Math.max(10, this.totalWidth - this.leftWidth - 8))} `

    const key = fileKey(repo.absPath, file)
    const cached = this.cache.get(key)
    if (cached) {
      this.renderDiff(cached)
      return
    }
    const seq = ++this.loadSeq
    this.loadingKey = key
    this.rightBox.title = ` Diff · ${truncateDisplay(file.path, Math.max(10, this.totalWidth - this.leftWidth - 16))} · 加载中… `
    this.diffText.content = new StyledText([fg(THEME.yellow)("\n 正在加载 diff…\n")])
    const diff = await loadFileDiff(repo.absPath, file)
    if (seq !== this.loadSeq) return
    this.cache.set(key, diff)
    this.loadingKey = null
    if (this.repo?.absPath !== repo.absPath || this.currentFile !== file) return
    this.renderDiff(diff)
  }

  private buildFileList(): void {
    for (const el of this.fileEls) {
      this.fileScroll.remove(el)
      el.destroy()
    }
    this.fileEls = []
    this.hoveredFile = -1
    this.leftBox.title = ` 变更文件 (${this.files.length}) `
    for (let i = 0; i < this.files.length; i++) {
      const el = new TextRenderable(this.renderer, {
        id: `diff-file-${i}`,
        content: "",
        fg: THEME.text,
        bg: THEME.panel,
        selectable: false,
        wrapMode: "none",
        onMouseOver: () => this.setHoveredFile(i),
        onMouseMove: () => this.setHoveredFile(i),
        onMouseOut: () => this.clearHoveredFile(i),
        onMouseDown: (event) => {
          if (event.button === 0) void this.selectFile(i)
          else if (event.button === 2 && this.repo) this.onFileContextMenu?.(this.repo, i, event.x, event.y)
        },
      })
      this.fileEls.push(el)
      this.fileScroll.add(el)
    }
    this.selected = 0
    this.paintFileList()
  }

  private setHoveredFile(index: number): void {
    if (this.hoveredFile === index) return
    const prev = this.hoveredFile
    this.hoveredFile = index
    if (prev >= 0) this.paintFileRow(prev)
    this.paintFileRow(index)
  }

  private clearHoveredFile(index: number): void {
    if (this.hoveredFile !== index) return
    this.hoveredFile = -1
    this.paintFileRow(index)
  }

  private paintFileList(): void {
    for (let i = 0; i < this.files.length; i++) this.paintFileRow(i)
  }

  private paintFileRow(index: number): void {
    const file = this.files[index]
    const el = this.fileEls[index]
    if (!file || !el) return
    const isCursor = index === this.selected
    const isHovered = index === this.hoveredFile
    const rowBg = isCursor ? THEME.cursorBg : isHovered ? THEME.hoverBg : THEME.panel
    const pathText = padDisplay(truncateDisplay(file.path, this.innerFileWidth), this.innerFileWidth)
    const marker = isCursor ? "▸" : isHovered ? "›" : " "
    el.content = new StyledText([
      fg(isCursor || isHovered ? THEME.accent : THEME.dim)(` ${marker} `),
      fg(xyColor(file.xy))(file.xy.padEnd(3)),
      fg(isCursor || isHovered ? THEME.bright : THEME.text)(pathText),
    ])
    el.bg = rowBg
  }

  private renderDiff(diff: FileDiff): void {
    const chunks: TextChunk[] = []
    const push = (...items: TextChunk[]) => chunks.push(...items)

    push(fg(THEME.bright)(bold(` ${diff.file.path}\n`)))
    push(fg(xyColor(diff.file.xy))(` ${diff.file.xy}`))
    push(fg(THEME.muted)("   "))
    push(fg(THEME.green)(`+${diff.added}`))
    push(fg(THEME.muted)(" "))
    push(fg(THEME.red)(`-${diff.removed}`))
    if (diff.binary) push(fg(THEME.yellow)("   [二进制文件]"))
    if (diff.truncated) push(fg(THEME.yellow)("   [内容过长，已截断]"))
    push(fg(THEME.muted)(`   ${diff.lines.length} 行\n`))
    push(fg(THEME.border)(` ${"─".repeat(Math.max(12, Math.min(80, this.totalWidth - this.leftWidth - 8)))}\n`))

    if (diff.error) {
      push(fg(THEME.red)(`\n 加载失败: ${diff.error}\n`))
    } else {
      for (const line of diff.lines) push(...this.formatLine(line))
    }

    this.diffText.content = new StyledText(chunks)
    this.diffScroll.scrollTo(0)
  }

  private formatLine(line: DiffLine): TextChunk[] {
    const text = `${line.text}\n`
    switch (line.kind) {
      case "add":
        return [fg(THEME.green)(text)]
      case "del":
        return [fg(THEME.red)(text)]
      case "hunk":
        return [fg(THEME.accent)(text)]
      case "meta":
        return [fg(THEME.muted)(text)]
      case "context":
        return [fg(THEME.text)(text)]
      default:
        return [fg(THEME.muted)(text)]
    }
  }
}
