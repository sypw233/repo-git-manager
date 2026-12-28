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
import { attachHover } from "./hover"

export interface PickerItem {
  id: string
  label: string
  hint?: string
  active?: boolean
  disabled?: boolean
  reason?: string
  onSelect: () => void
}

export interface PickerButton {
  id: string
  label: string
  onClick: () => void
  danger?: boolean
  primary?: boolean
}

export interface PickerOpenOptions {
  title: string
  summary: string
  items: PickerItem[]
  buttons: PickerButton[]
  loading?: boolean
  emptyText?: string
}

export interface PickerUpdateOptions {
  summary?: string
  items?: PickerItem[]
  buttons?: PickerButton[]
  loading?: boolean
  emptyText?: string
}

function chunk(text: string, color: string, bgColor?: string): TextChunk {
  const styled = fg(color)(text)
  return bgColor ? bg(bgColor)(styled) : styled
}

/** 分支/提交选择器：模态浮层，支持键盘、鼠标点击/悬停/滚轮、滚动条与底部按钮 */
export class PickerView {
  readonly backdrop: BoxRenderable
  readonly box: BoxRenderable
  onClose?: () => void
  private renderer: CliRenderer
  private summaryText: TextRenderable
  private scroll: ScrollBoxRenderable
  private buttonBar: BoxRenderable
  private rows: TextRenderable[] = []
  private rowForItem: (TextRenderable | undefined)[] = []
  private buttonEls: TextRenderable[] = []
  private items: PickerItem[] = []
  private buttons: PickerButton[] = []
  private selected = -1
  private loading = false
  private emptyText = "（无数据）"
  private summaryRaw = ""
  private innerWidth = 60
  private boxWidth = 64
  private boxHeight = 12

  constructor(renderer: CliRenderer) {
    this.renderer = renderer
    this.backdrop = new BoxRenderable(renderer, {
      id: "picker-backdrop",
      position: "absolute",
      left: 0,
      top: 0,
      width: "100%",
      height: "100%",
      visible: false,
      zIndex: 22,
      onMouseDown: (event) => {
        if (event.button === 0) this.onClose?.()
      },
    })
    this.box = new BoxRenderable(renderer, {
      id: "picker-view",
      position: "absolute",
      left: 2,
      top: 2,
      width: 64,
      height: 12,
      visible: false,
      zIndex: 32,
      border: true,
      borderStyle: "single",
      borderColor: THEME.accent,
      backgroundColor: THEME.overlayBg,
      title: " 选择 ",
      titleColor: THEME.accent,
      titleAlignment: "left",
      flexDirection: "column",
    })
    this.summaryText = new TextRenderable(renderer, {
      id: "picker-summary",
      content: "",
      fg: THEME.text,
      bg: THEME.panelAlt,
      selectable: false,
      wrapMode: "none",
      height: 1,
      flexShrink: 0,
      width: 60,
    })
    this.scroll = new ScrollBoxRenderable(renderer, {
      id: "picker-scroll",
      width: "100%",
      height: 6,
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
    this.buttonBar = new BoxRenderable(renderer, {
      id: "picker-buttons",
      width: "100%",
      height: 1,
      flexShrink: 0,
      flexDirection: "row",
      backgroundColor: THEME.overlayBg,
      paddingLeft: 1,
    })
    this.box.add(this.summaryText)
    this.box.add(this.scroll)
    this.box.add(this.buttonBar)
  }

  get isOpen(): boolean {
    return this.box.visible
  }

  get selectedItem(): PickerItem | undefined {
    return this.items[this.selected]
  }

  get selectedItemId(): string | undefined {
    return this.selectedItem?.id
  }

  get itemCount(): number {
    return this.items.length
  }

  open(opts: PickerOpenOptions): void {
    this.items = []
    this.buttons = []
    this.selected = -1
    this.loading = opts.loading ?? false
    this.emptyText = opts.emptyText ?? "（无数据）"
    this.box.title = ` ${opts.title} `
    this.rebuildButtons(opts.buttons)
    this.rebuildRows(opts.items, opts.summary, true)
    this.box.visible = true
    this.backdrop.visible = true
    this.layout()
    this.paint()
    this.scrollSelectedIntoView()
  }

  update(opts: PickerUpdateOptions): void {
    const prevId = this.selectedItemId
    if (opts.loading !== undefined) this.loading = opts.loading
    if (opts.emptyText !== undefined) this.emptyText = opts.emptyText
    if (opts.buttons) this.rebuildButtons(opts.buttons)
    this.rebuildRows(opts.items ?? this.items, opts.summary, false, prevId)
    this.layout()
    this.paint()
    this.scrollSelectedIntoView()
  }

  close(): void {
    this.clearRows()
    this.clearButtons()
    this.items = []
    this.buttons = []
    this.selected = -1
    this.box.visible = false
    this.backdrop.visible = false
  }

  layout(width = this.renderer.terminalWidth, height = this.renderer.terminalHeight): void {
    const termW = Math.max(30, width)
    const termH = Math.max(10, height)
    this.boxWidth = Math.max(28, Math.min(96, termW - 4))
    this.innerWidth = this.boxWidth - 4
    const visibleRows = Math.max(1, Math.min(Math.max(this.items.length, 1), 12))
    this.boxHeight = Math.max(7, Math.min(termH - 2, visibleRows + 4))
    this.box.left = Math.max(0, Math.floor((termW - this.boxWidth) / 2))
    this.box.top = Math.max(0, Math.floor((termH - this.boxHeight) / 2))
    this.box.width = this.boxWidth
    this.box.height = this.boxHeight
    this.summaryText.width = this.innerWidth
    this.scroll.height = Math.max(1, this.boxHeight - 4)
    this.paintSummary()
    for (const el of this.rows) el.width = this.innerWidth
    this.paint()
  }

  move(delta: number): void {
    const enabled = this.enabledIndices()
    if (enabled.length === 0) return
    const pos = enabled.indexOf(this.selected)
    let nextPos: number
    if (pos < 0) nextPos = delta >= 0 ? 0 : enabled.length - 1
    else nextPos = Math.max(0, Math.min(enabled.length - 1, pos + delta))
    const next = enabled[nextPos]!
    if (next === this.selected) return
    this.selected = next
    this.paint()
    this.scrollSelectedIntoView()
  }

  movePage(delta: number): void {
    this.move(delta * 8)
  }

  moveToStart(): void {
    const enabled = this.enabledIndices()
    if (enabled.length === 0) return
    const next = enabled[0]!
    if (next === this.selected) return
    this.selected = next
    this.paint()
    this.scrollSelectedIntoView()
  }

  moveToEnd(): void {
    const enabled = this.enabledIndices()
    if (enabled.length === 0) return
    const next = enabled[enabled.length - 1]!
    if (next === this.selected) return
    this.selected = next
    this.paint()
    this.scrollSelectedIntoView()
  }

  setSelected(index: number): void {
    if (index < 0 || index >= this.items.length || index === this.selected) return
    if (this.items[index]?.disabled) return
    this.selected = index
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

  private isSelectedVisible(): boolean {
    if (this.selected < 0) return false
    const top = this.scroll.scrollTop
    const height = this.scroll.height
    return this.selected >= top && this.selected < top + height
  }

  confirm(): void {
    const item = this.items[this.selected]
    if (!item || item.disabled) return
    if (!this.isSelectedVisible()) {
      this.scrollSelectedIntoView()
      return
    }
    item.onSelect()
  }

  triggerButton(id: string): boolean {
    const button = this.buttons.find((btn) => btn.id === id)
    if (!button) return false
    button.onClick()
    return true
  }

  private enabledIndices(): number[] {
    const result: number[] = []
    this.items.forEach((item, index) => {
      if (!item.disabled) result.push(index)
    })
    return result
  }

  private rebuildButtons(buttons: PickerButton[]): void {
    this.buttons = buttons
    this.clearButtons()
    buttons.forEach((button, index) => {
      const normalFg = button.primary ? "#04101f" : THEME.bright
      const normalBg = button.primary ? THEME.accent : button.danger ? THEME.dangerBg : THEME.buttonBg
      const hoverFg = button.primary ? "#04101f" : THEME.bright
      const hoverBg = button.primary ? THEME.hoverAccentBg : button.danger ? THEME.hoverDangerBg : THEME.hoverButtonBg
      const el = new TextRenderable(this.renderer, {
        id: `picker-btn-${button.id || index}`,
        content: ` ${button.label} `,
        fg: normalFg,
        bg: normalBg,
        selectable: false,
        wrapMode: "none",
        height: 1,
        flexShrink: 0,
        marginRight: 1,
        onMouseDown: (event) => {
          if (event.button === 0) button.onClick()
        },
      })
      attachHover(el, { fg: normalFg, bg: normalBg }, { fg: hoverFg, bg: hoverBg })
      this.buttonEls.push(el)
      this.buttonBar.add(el)
    })
  }

  private rebuildRows(items: PickerItem[], summary: string | undefined, resetSelection: boolean, prevId?: string): void {
    const currentId = prevId ?? (resetSelection ? undefined : this.selectedItemId)
    this.items = items
    this.clearRows()
    this.rowForItem = []
    if (summary !== undefined) this.summaryRaw = summary
    if (items.length === 0) {
      const text = this.loading ? " 正在加载…" : ` ${this.emptyText}`
      const el = new TextRenderable(this.renderer, {
        id: "picker-info",
        content: new StyledText([fg(this.loading ? THEME.yellow : THEME.muted)(fitDisplay(text, this.innerWidth))]),
        fg: THEME.muted,
        bg: THEME.overlayBg,
        selectable: false,
        wrapMode: "none",
        height: 1,
        width: this.innerWidth,
        onMouseScroll: (event) => this.handleRowWheel(event),
      })
      this.rows.push(el)
      this.scroll.add(el)
      this.selected = -1
      this.scroll.scrollTo(0)
      return
    }
    items.forEach((item, index) => {
      const el = new TextRenderable(this.renderer, {
        id: `picker-item-${index}`,
        content: "",
        fg: THEME.text,
        bg: THEME.overlayBg,
        selectable: false,
        wrapMode: "none",
        height: 1,
        width: this.innerWidth,
        onMouseScroll: (event) => this.handleRowWheel(event),
        onMouseOver: () => this.setSelected(index),
        onMouseMove: () => this.setSelected(index),
        onMouseDown: (event) => {
          if (event.button === 0 && !item.disabled) {
            this.setSelected(index)
            item.onSelect()
          }
        },
      })
      this.rows.push(el)
      this.rowForItem[index] = el
      this.scroll.add(el)
    })
    const prevIndex = currentId ? items.findIndex((item) => item.id === currentId) : -1
    if (prevIndex >= 0 && !items[prevIndex]!.disabled) {
      this.selected = prevIndex
    } else {
      const firstEnabled = items.findIndex((item) => !item.disabled)
      this.selected = firstEnabled >= 0 ? firstEnabled : 0
    }
    this.scroll.scrollTo(0)
  }

  private paintSummary(): void {
    this.summaryText.content = new StyledText([
      bg(THEME.panelAlt)(bold(fg(THEME.accent)(fitDisplay(` ${this.summaryRaw}`, this.innerWidth)))),
    ])
  }

  private scrollSelectedIntoView(): void {
    const el = this.rowForItem[this.selected]
    if (el) this.scroll.scrollChildIntoView(el, { align: "nearest" })
  }

  private paint(): void {
    this.items.forEach((item, index) => {
      const el = this.rowForItem[index]
      if (!el) return
      const isSel = index === this.selected
      const rowBg = isSel ? THEME.cursorBg : THEME.overlayBg
      const marker = isSel ? "▸ " : item.active ? "● " : "  "
      const markerColor = isSel ? THEME.bright : item.active ? THEME.accent : THEME.dim
      const hint = item.disabled ? item.reason ?? item.hint ?? "" : item.hint ?? ""
      const hintW = hint ? Math.min(displayWidth(hint), Math.max(4, this.innerWidth - 14)) : 0
      const labelW = Math.max(4, this.innerWidth - 2 - (hintW > 0 ? hintW + 1 : 0))
      const labelText = fitDisplay(item.label, labelW)
      let labelColor: string
      if (item.disabled) labelColor = THEME.dim
      else if (item.active) labelColor = THEME.accent
      else labelColor = THEME.text
      if (isSel && !item.disabled) labelColor = THEME.bright
      const chunks: TextChunk[] = [
        chunk(marker, markerColor, rowBg),
        isSel && !item.disabled
          ? bg(rowBg)(bold(fg(THEME.bright)(labelText)))
          : chunk(labelText, labelColor, rowBg),
      ]
      if (hintW > 0) {
        const hintText = fitDisplay(hint, hintW)
        const hintColor = THEME.muted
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
    this.rowForItem = []
  }

  private clearButtons(): void {
    for (const el of this.buttonEls) {
      this.buttonBar.remove(el)
      el.destroy()
    }
    this.buttonEls = []
  }
}
