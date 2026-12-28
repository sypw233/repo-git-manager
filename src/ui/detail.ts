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
import type { ListRow, RepoInfo } from "../types"
import { THEME } from "./theme"
import { displayWidth, truncateDisplay } from "./text"

const MAX_FILES = 200

function kv(label: string, value: string, valueColor: string = THEME.text): TextChunk[] {
  const pad = Math.max(1, 10 - displayWidth(label))
  return [fg(THEME.muted)(` ${label}${" ".repeat(pad)}`), fg(valueColor)(`${value}\n`)]
}

export class DetailView {
  readonly box: BoxRenderable
  /** 点击变更文件行：打开对应仓库的 diff 并定位到该文件 */
  onFileClick?: (repo: RepoInfo, fileIndex: number) => void
  /** 右键变更文件行：弹出文件级上下文菜单 */
  onFileContextMenu?: (repo: RepoInfo, fileIndex: number, x: number, y: number) => void
  private scroll: ScrollBoxRenderable
  private text: TextRenderable
  private fileEls: TextRenderable[] = []
  private currentRepo: RepoInfo | null = null
  private innerWidth: number

  constructor(private renderer: CliRenderer) {
    this.innerWidth = Math.max(10, Math.floor((renderer.terminalWidth * 42) / 100) - 4)
    this.box = new BoxRenderable(renderer, {
      id: "detail",
      flexGrow: 1,
      height: "100%",
      border: true,
      borderStyle: "single",
      borderColor: THEME.border,
      backgroundColor: THEME.panel,
      title: " 详情 ",
      titleColor: THEME.accent,
      titleAlignment: "left",
    })
    this.scroll = new ScrollBoxRenderable(renderer, {
      id: "detail-scroll",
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
    this.scroll.focusable = false
    this.text = new TextRenderable(renderer, {
      id: "detail-text",
      content: "",
      fg: THEME.text,
      bg: THEME.panel,
      selectable: false,
      width: "100%",
      wrapMode: "word",
    })
    this.scroll.add(this.text)
    this.box.add(this.scroll)
  }

  setWidth(width: number): void {
    const next = Math.max(10, Math.floor(width) - 4)
    if (next === this.innerWidth) return
    this.innerWidth = next
  }

  private rule(): string {
    return "─".repeat(this.innerWidth)
  }

  private clearFileEls(): void {
    for (const el of this.fileEls) {
      this.scroll.remove(el)
      el.destroy()
    }
    this.fileEls = []
  }

  /** 详情当前展示的仓库（目录行时为 null） */
  get currentRepoInfo(): RepoInfo | null {
    return this.currentRepo
  }

  /** 终端坐标命中的变更文件索引，供右键菜单跟随指针重新定位 */
  fileIndexAtScreen(x: number, y: number): number | null {
    if (!this.currentRepo) return null
    const bx = this.box.screenX
    const by = this.box.screenY
    const bw = this.box.width
    const bh = this.box.height
    if (x <= bx || x >= bx + bw - 1 || y <= by || y >= by + bh - 1) return null
    const sy = this.scroll.screenY
    const sh = this.scroll.height
    if (y < sy || y >= sy + sh) return null
    for (let i = 0; i < this.fileEls.length; i++) {
      const el = this.fileEls[i]
      if (!el || el.visible === false) continue
      if (el.screenY === y) return i
    }
    return null
  }

  render(row: ListRow | undefined, isSelected: (repo: RepoInfo) => boolean, emptyText = " 没有匹配的仓库"): void {
    this.clearFileEls()
    this.currentRepo = null
    if (!row) {
      this.text.content = new StyledText([fg(THEME.muted)(`\n ${emptyText.trim()}`)])
      this.scroll.scrollTo(0)
      return
    }
    if (row.kind === "dir") {
      this.renderDir(row, isSelected)
      return
    }
    this.currentRepo = row.repo
    this.renderRepo(row.repo, isSelected(row.repo))
    this.scroll.scrollTo(0)
  }

  private renderDir(
    row: Extract<ListRow, { kind: "dir" }>,
    isSelected: (repo: RepoInfo) => boolean,
  ): void {
    const repos = row.repos
    const dirty = repos.filter((repo) => repo.dirty || repo.error).length
    const selected = repos.filter((repo) => isSelected(repo)).length
    const ahead = repos.filter((repo) => repo.ahead > 0).length
    const behind = repos.filter((repo) => repo.behind > 0).length
    const chunks: TextChunk[] = []
    const push = (...items: TextChunk[]) => chunks.push(...items)

    push(fg(THEME.bright)(bold(` ${row.dir}\n`)))
    push(fg(THEME.border)(` ${this.rule()}\n`))
    push(...kv("类型", "目录"))
    push(...kv("仓库数", `${repos.length}（含子目录）`))
    push(...kv("有改动", String(dirty), dirty > 0 ? THEME.yellow : THEME.green))
    push(...kv("领先/落后", `${ahead} 领先 · ${behind} 落后`, behind > 0 ? THEME.red : THEME.muted))
    push(...kv("已勾选", String(selected), selected > 0 ? THEME.accent : THEME.dim))
    push(...kv("折叠状态", row.collapsed ? "已折叠" : "已展开", row.collapsed ? THEME.yellow : THEME.green))
    push(fg(THEME.border)(` ${this.rule()}\n`))
    push(fg(THEME.muted)("\n ←/→ 或 h/l 折叠/展开 · z 切换当前目录 · Z/X 全部折叠/展开（也可点箭头/双击/工具栏）\n"))
    push(fg(THEME.muted)(" Space 或点击 [ ] 勾选整组 · Enter 或工具栏 [批量] 对目录下所有仓库执行操作\n"))
    this.text.content = new StyledText(chunks)
    this.scroll.scrollTo(0)
  }

  private renderRepo(repo: RepoInfo, selected: boolean): void {
    const chunks: TextChunk[] = []
    const push = (...items: TextChunk[]) => chunks.push(...items)

    push(fg(THEME.bright)(bold(` ${repo.path}\n`)))
    push(fg(THEME.border)(` ${this.rule()}\n`))
    push(...kv("branch", repo.branch))
    push(...kv("head", repo.head || "(无提交)"))
    push(...kv("upstream", repo.upstream || "(未设置)"))

    const sync = [repo.ahead ? `+${repo.ahead} ahead` : "", repo.behind ? `-${repo.behind} behind` : ""]
      .filter(Boolean)
      .join("  ") || "已同步"
    const syncColor = repo.behind > 0 ? THEME.red : repo.ahead > 0 ? THEME.green : THEME.muted
    push(...kv("sync", sync, syncColor))

    const changes = `staged ${repo.staged} · unstaged ${repo.unstaged} · untracked ${repo.untracked}`
    push(...kv("changes", changes, repo.dirty ? THEME.yellow : THEME.green))
    push(...kv("selected", selected ? "是（批量操作将包含）" : "否", selected ? THEME.accent : THEME.dim))
    push(...kv("remote", repo.remoteLoaded ? repo.remote || "(无 remote)" : "加载中…"))
    push(...kv("last", repo.lastCommit || "(无提交)"))
    if (repo.lastCommitAuthor) {
      push(...kv("author", `${repo.lastCommitAuthor} · ${repo.lastCommitDate}`))
    }

    if (repo.error) {
      push(fg(THEME.red)(`\n 错误: ${repo.error}\n`))
    }

    push(fg(THEME.border)(`\n ${this.rule()}\n`))
    const totalChanges = repo.staged + repo.unstaged + repo.untracked
    if (totalChanges > 0) {
      push(fg(THEME.bright)(bold(` 变更文件 (${totalChanges})`)))
      push(fg(THEME.muted)("  · 点击文件查看 diff"))
      this.text.content = new StyledText(chunks)
      this.renderFileRows(repo)
      this.scroll.scrollTo(0)
      return
    } else if (!repo.error) {
      push(fg(THEME.green)(" 工作区干净\n"))
    }

    this.text.content = new StyledText(chunks)
    this.scroll.scrollTo(0)
  }

  private renderFileRows(repo: RepoInfo): void {
    const files = repo.changes.slice(0, MAX_FILES)
    for (let i = 0; i < files.length; i++) {
      const file = files[i]!
      const color = file.xy === "??" ? THEME.muted : file.xy[0] !== "." ? THEME.green : THEME.yellow
      const maxLabel = Math.max(10, this.innerWidth)
      const label = truncateDisplay(` ${file.xy.padEnd(3)}${file.path}`, maxLabel)
      const hoverLabel = truncateDisplay(`▸${file.xy.padEnd(3)}${file.path}`, maxLabel)
      const normalContent = new StyledText([fg(color)(label)])
      const hoverContent = new StyledText([fg(THEME.accent)("▸"), fg(THEME.bright)(hoverLabel.slice(1))])
      const el = new TextRenderable(this.renderer, {
        id: `detail-file-${i}`,
        content: normalContent,
        fg: color,
        bg: THEME.panel,
        selectable: false,
        wrapMode: "none",
        onMouseOver: () => {
          el.bg = THEME.hoverBg
          el.content = hoverContent
        },
        onMouseOut: () => {
          el.bg = THEME.panel
          el.content = normalContent
        },
        onMouseDown: (event) => {
          if (event.button === 0) this.onFileClick?.(repo, i)
          else if (event.button === 2) this.onFileContextMenu?.(repo, i, event.x, event.y)
        },
      })
      this.fileEls.push(el)
      this.scroll.add(el)
    }
    const totalChanges = repo.staged + repo.unstaged + repo.untracked
    if (totalChanges > MAX_FILES) {
      const omitted = new TextRenderable(this.renderer, {
        id: "detail-files-omitted",
        content: new StyledText([fg(THEME.muted)(` … 其余 ${totalChanges - MAX_FILES} 项已省略`)]),
        fg: THEME.muted,
        bg: THEME.panel,
        selectable: false,
        wrapMode: "none",
      })
      this.fileEls.push(omitted)
      this.scroll.add(omitted)
    }
  }
}
