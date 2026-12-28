import {
  BoxRenderable,
  ScrollBoxRenderable,
  StyledText,
  TextRenderable,
  bg,
  bold,
  fg,
  type CliRenderer,
  type TextChunk,
} from "@opentui/core"
import { THEME } from "./theme"
import { displayWidth, fitDisplay } from "./text"

export interface ContextMenuItem {
  id: string
  label: string
  group?: string
  hint?: string
  enabled: boolean
  reason?: string
  danger?: boolean
  active?: boolean
  onSelect: () => void
}

export interface ContextMenuOpenOptions {
  title?: string
  summary: string
  items: ContextMenuItem[]
  x: number
  y: number
}

interface DisplayRow {
  kind: "separator" | "item"
  text?: string
  itemIndex?: number
}

function chunk(text: string, color: string, bgColor?: string): TextChunk {
  const styled = fg(color)(text)
  return bgColor ? bg(bgColor)(styled) : styled
}

/** 右键/上下文菜单：分组、禁用原因、危险高亮、自动避让边缘、超长可滚动，支持键盘与鼠标 */
export class ContextMenuView {
  readonly backdrop: BoxRenderable
  readonly box: BoxRenderable
  onClose?: () => void
  /** 菜单打开时在空白处右键：传入终端坐标，由 App 决定命中新目标或关闭 */
  onBackdropRightClick?: (x: number, y: number) => void
  private renderer: CliRenderer
  private summaryText: TextRenderable
  private scroll: ScrollBoxRenderable
  private rows: TextRenderable[] = []
  private items: ContextMenuItem[] = []
  private displayRows: DisplayRow[] = []
  private selected = -1
  private innerWidth = 28
  private boxWidth = 32
  private boxHeight = 8

  constructor(renderer: CliRenderer) {
    this.renderer = renderer
    this.backdrop = new BoxRenderable(renderer, {
      id: "context-backdrop",
      position: "absolute",
      left: 0,
      top: 0,
      width: "100%",
      height: "100%",
      visible: false,
      zIndex: 20,
      onMouseDown: (event) => {
        if (event.button === 0) this.onClose?.()
        else if (event.button === 2) {
          if (this.onBackdropRightClick) this.onBackdropRightClick(event.x, event.y)
          else this.onClose?.()
        }
      },
    })
    this.box = new BoxRenderable(renderer, {
      id: "context-menu",
      position: "absolute",
      left: 1,
      top: 1,
      width: 32,
      height: 8,
      visible: false,
      zIndex: 30,
      border: true,
      borderStyle: "single",
      borderColor: THEME.accent,
      backgroundColor: THEME.overlayBg,
      title: " 操作菜单 ",
      titleColor: THEME.accent,
      titleAlignment: "left",
      flexDirection: "column",
      onMouseDown: (event) => {
        if (event.button === 2) this.reposition(event.x, event.y)
      },
    })
    this.summaryText = new TextRenderable(renderer, {
      id: "context-summary",
      content: "",
      fg: THEME.text,
      bg: THEME.panelAlt,
      selectable: false,
      wrapMode: "none",
      height: 1,
      flexShrink: 0,
      width: 10,
      onMouseDown: (event) => {
        if (event.button === 2) this.reposition(event.x, event.y)
      },
    })
    this.scroll = new ScrollBoxRenderable(renderer, {
      id: "context-scroll",
      width: "100%",
      height: 4,
      scrollY: true,
      scrollX: false,
      viewportCulling: true,
      backgroundColor: THEME.overlayBg,
      viewportOptions: { backgroundColor: THEME.overlayBg },
      contentOptions: { backgroundColor: THEME.overlayBg },
      scrollbarOptions: {
        trackOptions: { foregroundColor: THEME.accent, backgroundColor: THEME.overlayBg },
      },
    })
    this.scroll.focusable = false
    this.box.add(this.summaryText)
    this.box.add(this.scroll)
  }

  get isOpen(): boolean {
    return this.box.visible
  }

  get selectedItem(): ContextMenuItem | undefined {
    return this.items[this.selected]
  }

  open(opts: ContextMenuOpenOptions): void {
    this.clearRows()
    this.items = opts.items
    this.displayRows = []
    let lastGroup: string | undefined
    this.items.forEach((item, index) => {
      if (item.group && item.group !== lastGroup) {
        this.displayRows.push({ kind: "separator", text: `── ${item.group} ──` })
        lastGroup = item.group
      }
      this.displayRows.push({ kind: "item", itemIndex: index })
    })
    if (this.displayRows.length === 0) {
      this.displayRows.push({ kind: "separator", text: "（无可用操作）" })
    }

    const termW = Math.max(20, this.renderer.terminalWidth)
    const termH = Math.max(8, this.renderer.terminalHeight)
    let maxLabel = 8
    let maxHint = 0
    for (const item of this.items) {
      maxLabel = Math.max(maxLabel, displayWidth(item.label))
      const hint = item.enabled ? item.hint ?? "" : item.reason ?? item.hint ?? "不可用"
      maxHint = Math.max(maxHint, displayWidth(hint))
    }
    const summaryW = displayWidth(opts.summary) + 2
    const rowW = 2 + maxLabel + (maxHint > 0 ? maxHint + 2 : 0)
    const desiredContent = Math.max(24, summaryW, rowW)
    const maxContent = Math.max(20, termW - 6)
    this.boxWidth = Math.min(desiredContent, maxContent) + 4
    this.innerWidth = this.boxWidth - 4

    const maxVisible = Math.max(1, termH - 5)
    const visibleRows = Math.min(this.displayRows.length, maxVisible)
    this.boxHeight = visibleRows + 3

    this.box.left = Math.floor(opts.x)
    this.box.top = Math.floor(opts.y)
    this.box.width = this.boxWidth
    this.box.height = this.boxHeight
    this.reposition(opts.x, opts.y)
    this.box.title = ` ${opts.title ?? "操作菜单"} `
    this.summaryText.width = this.innerWidth
    this.summaryText.content = new StyledText([
      bg(THEME.panelAlt)(bold(fg(THEME.accent)(fitDisplay(` ${opts.summary}`, this.innerWidth)))),
    ])
    this.scroll.height = visibleRows

    this.displayRows.forEach((row, rowIndex) => {
      if (row.kind === "separator") {
        const el = new TextRenderable(this.renderer, {
          id: `context-sep-${rowIndex}`,
          content: "",
          fg: THEME.dim,
          bg: THEME.overlayBg,
          selectable: false,
          wrapMode: "none",
          height: 1,
          width: this.innerWidth,
          onMouseScroll: (event) => this.handleRowWheel(event),
          onMouseDown: (event) => {
            if (event.button === 2) this.reposition(event.x, event.y)
          },
        })
        el.content = new StyledText([fg(THEME.dim)(fitDisplay(` ${row.text ?? ""}`, this.innerWidth))])
        this.rows.push(el)
        this.scroll.add(el)
        return
      }
      const itemIndex = row.itemIndex ?? 0
      const item = this.items[itemIndex]!
      const el = new TextRenderable(this.renderer, {
        id: `context-item-${itemIndex}`,
        content: "",
        fg: THEME.text,
        bg: THEME.overlayBg,
        selectable: false,
        wrapMode: "none",
        height: 1,
        width: this.innerWidth,
        onMouseScroll: (event) => this.handleRowWheel(event),
        onMouseMove: () => this.setSelected(itemIndex),
        onMouseDown: (event) => {
          if (event.button === 0 && item.enabled) {
            this.setSelected(itemIndex)
            item.onSelect()
          } else if (event.button === 2) {
            this.reposition(event.x, event.y)
          }
        },
      })
      this.rows.push(el)
      this.scroll.add(el)
    })

    const firstEnabled = this.items.findIndex((item) => item.enabled)
    this.selected = firstEnabled >= 0 ? firstEnabled : 0
    this.box.visible = true
    this.backdrop.visible = true
    this.scroll.scrollTo(0)
    this.paint()
    this.scrollSelectedIntoView()
  }

  /** 把菜单左上角移动到指定终端坐标（自动避让边缘），用于跟随鼠标指针 */
  reposition(x: number, y: number): void {
    const termW = Math.max(20, this.renderer.terminalWidth)
    const termH = Math.max(8, this.renderer.terminalHeight)
    let nx = Math.floor(x)
    let ny = Math.floor(y)
    if (nx + this.boxWidth > termW - 1) nx = Math.max(1, termW - this.boxWidth - 1)
    if (nx < 1) nx = 1
    if (ny + this.boxHeight > termH - 1) ny = Math.max(1, termH - this.boxHeight - 1)
    if (ny < 1) ny = 1
    this.box.left = nx
    this.box.top = ny
  }

  close(): void {
    this.clearRows()
    this.items = []
    this.displayRows = []
    this.selected = -1
    this.box.visible = false
    this.backdrop.visible = false
  }

  move(delta: number): void {
    const enabledIndices = this.enabledIndices()
    if (enabledIndices.length === 0) return
    const currentPos = enabledIndices.indexOf(this.selected)
    let nextPos: number
    if (currentPos < 0) {
      nextPos = delta >= 0 ? 0 : enabledIndices.length - 1
    } else {
      nextPos = Math.max(0, Math.min(enabledIndices.length - 1, currentPos + delta))
    }
    const next = enabledIndices[nextPos]!
    if (next === this.selected) return
    this.selected = next
    this.paint()
    this.scrollSelectedIntoView()
  }

  movePage(delta: number): void {
    this.move(delta * 5)
  }

  moveToStart(): void {
    const enabledIndices = this.enabledIndices()
    if (enabledIndices.length === 0) return
    const next = enabledIndices[0]!
    if (next === this.selected) return
    this.selected = next
    this.paint()
    this.scrollSelectedIntoView()
  }

  moveToEnd(): void {
    const enabledIndices = this.enabledIndices()
    if (enabledIndices.length === 0) return
    const next = enabledIndices[enabledIndices.length - 1]!
    if (next === this.selected) return
    this.selected = next
    this.paint()
    this.scrollSelectedIntoView()
  }

  private handleRowWheel(event: { scroll?: { direction?: string }; stopPropagation: () => void }): void {
    const dir = event.scroll?.direction
    if (dir === "up" || dir === "down") {
      this.move(dir === "up" ? -1 : 1)
      event.stopPropagation()
    }
  }

  setSelected(index: number): void {
    if (index < 0 || index >= this.items.length || index === this.selected) return
    const item = this.items[index]
    if (!item?.enabled) return
    this.selected = index
    this.paint()
    this.scrollSelectedIntoView()
  }

  private isSelectedVisible(): boolean {
    const displayIndex = this.displayRows.findIndex((row) => row.kind === "item" && row.itemIndex === this.selected)
    if (displayIndex < 0) return false
    const top = this.scroll.scrollTop
    const height = this.scroll.height
    return displayIndex >= top && displayIndex < top + height
  }

  confirm(): void {
    const item = this.items[this.selected]
    if (!item?.enabled) return
    if (!this.isSelectedVisible()) {
      this.scrollSelectedIntoView()
      return
    }
    item.onSelect()
  }

  private enabledIndices(): number[] {
    const result: number[] = []
    this.items.forEach((item, index) => {
      if (item.enabled) result.push(index)
    })
    return result
  }

  private rowElementForItem(itemIndex: number): TextRenderable | undefined {
    const displayIndex = this.displayRows.findIndex((row) => row.kind === "item" && row.itemIndex === itemIndex)
    return displayIndex >= 0 ? this.rows[displayIndex] : undefined
  }

  private scrollSelectedIntoView(): void {
    const el = this.rowElementForItem(this.selected)
    if (el) this.scroll.scrollChildIntoView(el, { align: "nearest" })
  }

  private paint(): void {
    this.displayRows.forEach((row, rowIndex) => {
      const el = this.rows[rowIndex]
      if (!el) return
      if (row.kind === "separator") return
      const itemIndex = row.itemIndex ?? 0
      const item = this.items[itemIndex]
      if (!item) return
      const isSel = itemIndex === this.selected
      const rowBg = isSel ? THEME.cursorBg : THEME.overlayBg
      const marker = isSel ? "▸ " : item.active ? "● " : "  "
      const markerColor = isSel ? THEME.bright : item.active ? THEME.accent : THEME.dim
      const hint = item.enabled ? item.hint ?? "" : item.reason ?? item.hint ?? "不可用"
      const hintW = hint ? Math.min(displayWidth(hint), Math.max(4, this.innerWidth - 10)) : 0
      const labelW = Math.max(4, this.innerWidth - 2 - (hintW > 0 ? hintW + 1 : 0))
      const labelText = fitDisplay(item.label, labelW)
      let labelColor: string
      if (!item.enabled) labelColor = THEME.dim
      else if (item.danger) labelColor = THEME.red
      else if (item.active) labelColor = THEME.accent
      else labelColor = THEME.text
      if (isSel && item.enabled) labelColor = THEME.bright

      const chunks: TextChunk[] = [
        chunk(marker, markerColor, rowBg),
        isSel && item.enabled
          ? bg(rowBg)(bold(fg(THEME.bright)(labelText)))
          : chunk(labelText, labelColor, rowBg),
      ]
      if (hintW > 0) {
        const hintText = fitDisplay(hint, hintW)
        const hintColor = !item.enabled ? THEME.red : THEME.muted
        chunks.push(chunk(" ", THEME.muted, rowBg))
        chunks.push(chunk(hintText, hintColor, rowBg))
      }
      const used = 2 + labelW + (hintW > 0 ? 1 + hintW : 0)
      if (used < this.innerWidth) chunks.push(chunk(" ".repeat(this.innerWidth - used), THEME.text, rowBg))
      el.content = new StyledText(chunks)
      el.bg = rowBg
    })
  }

  private clearRows(): void {
    for (const el of this.rows) {
      this.scroll.remove(el)
      el.destroy()
    }
    this.rows = []
  }
}
