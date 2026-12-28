import {
  BoxRenderable,
  StyledText,
  TextRenderable,
  bg,
  bold,
  fg,
  type CliRenderer,
  type TextChunk,
} from "@opentui/core"
import { THEME } from "./theme"
import { displayWidth, fitDisplay, padDisplay } from "./text"

export interface PopupItem {
  id: string
  label: string
  hint?: string
  active?: boolean
  onSelect: () => void
}

export interface PopupOpenOptions {
  title: string
  items: PopupItem[]
  x: number
  y: number
  width: number
  selectedIndex?: number
}

function chunk(text: string, color: string, bgColor?: string): TextChunk {
  const styled = fg(color)(text)
  return bgColor ? bg(bgColor)(styled) : styled
}

/** 浮层下拉菜单：绝对定位在触发按钮下方，支持鼠标点击/键盘上下选择/数字直选 */
export class PopupMenuView {
  readonly backdrop: BoxRenderable
  readonly box: BoxRenderable
  onClose?: () => void
  onHighlight?: (index: number) => void
  private rows: TextRenderable[] = []
  private items: PopupItem[] = []
  private selected = 0
  private innerWidth = 20
  private scrollTop = 0
  private visibleCount = 0

  constructor(private renderer: CliRenderer) {
    this.backdrop = new BoxRenderable(renderer, {
      id: "popup-backdrop",
      position: "absolute",
      left: 0,
      top: 2,
      width: "100%",
      height: 10,
      visible: false,
      zIndex: 5,
      onMouseDown: (event) => {
        if (event.button === 0 || event.button === 2) this.onClose?.()
      },
    })
    this.box = new BoxRenderable(renderer, {
      id: "popup-menu",
      position: "absolute",
      left: 1,
      top: 2,
      width: 24,
      height: 3,
      visible: false,
      zIndex: 10,
      border: true,
      borderStyle: "single",
      borderColor: THEME.accent,
      backgroundColor: THEME.overlayBg,
      title: " 菜单 ",
      titleColor: THEME.accent,
      titleAlignment: "left",
      flexDirection: "column",
    })
  }

  get isOpen(): boolean {
    return this.box.visible
  }

  get selectedIndex(): number {
    return this.selected
  }

  get itemCount(): number {
    return this.items.length
  }

  open(opts: PopupOpenOptions): void {
    this.clearRows()
    this.items = opts.items
    this.selected = Math.max(0, Math.min(opts.items.length - 1, opts.selectedIndex ?? 0))
    this.innerWidth = Math.max(8, opts.width - 2)
    const termH = Math.max(6, this.renderer.terminalHeight)
    const boxHeight = Math.min(Math.max(opts.items.length, 1), Math.max(1, termH - 3)) + 2
    const top = Math.max(0, Math.min(opts.y, termH - boxHeight))
    this.visibleCount = boxHeight - 2
    this.scrollTop = 0
    this.ensureSelectedVisible()
    this.box.left = opts.x
    this.box.top = top
    this.box.width = opts.width
    this.box.height = boxHeight
    this.box.title = ` ${opts.title} `
    this.backdrop.top = top
    this.backdrop.height = Math.max(1, termH - top)
    this.box.visible = true
    this.backdrop.visible = true
    for (let rowIndex = 0; rowIndex < this.visibleCount; rowIndex++) {
      const row = new TextRenderable(this.renderer, {
        id: `popup-row-${rowIndex}`,
        content: "",
        fg: THEME.text,
        bg: THEME.overlayBg,
        selectable: false,
        wrapMode: "none",
        height: 1,
        width: this.innerWidth,
        onMouseScroll: (event) => {
          const dir = event.scroll?.direction
          if (dir === "up" || dir === "down") {
            this.move(dir === "up" ? -1 : 1)
            event.stopPropagation()
          }
        },
        onMouseOver: () => this.setSelected(this.scrollTop + rowIndex),
        onMouseMove: () => this.setSelected(this.scrollTop + rowIndex),
        onMouseDown: (event) => {
          if (event.button === 0) this.chooseIndex(this.scrollTop + rowIndex)
        },
      })
      this.rows.push(row)
      this.box.add(row)
    }
    this.paint()
  }

  private ensureSelectedVisible(): void {
    if (this.visibleCount <= 0) return
    if (this.selected < this.scrollTop) this.scrollTop = this.selected
    else if (this.selected >= this.scrollTop + this.visibleCount) {
      this.scrollTop = this.selected - this.visibleCount + 1
    }
    this.scrollTop = Math.max(0, Math.min(Math.max(0, this.items.length - this.visibleCount), this.scrollTop))
  }

  close(): void {
    this.clearRows()
    this.items = []
    this.box.visible = false
    this.backdrop.visible = false
  }

  move(delta: number): void {
    if (this.items.length === 0) return
    const next = Math.max(0, Math.min(this.items.length - 1, this.selected + delta))
    if (next === this.selected) return
    this.selected = next
    this.ensureSelectedVisible()
    this.paint()
    this.onHighlight?.(next)
  }

  setSelected(index: number): void {
    if (this.items.length === 0) return
    const next = Math.max(0, Math.min(this.items.length - 1, index))
    if (next === this.selected) return
    this.selected = next
    this.ensureSelectedVisible()
    this.paint()
    this.onHighlight?.(next)
  }

  confirm(): void {
    const item = this.items[this.selected]
    if (item) item.onSelect()
  }

  chooseIndex(index: number): void {
    const item = this.items[index]
    if (item) item.onSelect()
  }

  private paint(): void {
    const rowBgFor = (index: number) => (index === this.selected ? THEME.cursorBg : THEME.overlayBg)
    this.rows.forEach((row, rowIndex) => {
      const index = this.scrollTop + rowIndex
      const item = this.items[index]
      if (!item) {
        row.content = new StyledText([fg(THEME.text)(padDisplay("", this.innerWidth))])
        row.bg = THEME.overlayBg
        return
      }
      const isSel = index === this.selected
      const rowBg = rowBgFor(index)
      const marker = isSel ? "▸ " : item.active ? "● " : "○ "
      const markerColor = isSel ? THEME.bright : item.active ? THEME.accent : THEME.dim
      const hint = item.hint ?? ""
      const hintW = displayWidth(hint)
      const labelW = Math.max(4, this.innerWidth - 2 - (hintW > 0 ? hintW + 1 : 0))
      const labelText = fitDisplay(item.label, labelW)
      const chunks: TextChunk[] = [
        chunk(marker, markerColor, rowBg),
        isSel ? bg(rowBg)(bold(fg(THEME.bright)(labelText))) : chunk(labelText, item.active ? THEME.accent : THEME.text, rowBg),
      ]
      if (hintW > 0) {
        chunks.push(chunk(" ", THEME.muted, rowBg))
        chunks.push(chunk(padDisplay(hint, hintW, "right"), THEME.muted, rowBg))
      }
      const used = 2 + labelW + (hintW > 0 ? 1 + hintW : 0)
      if (used < this.innerWidth) chunks.push(chunk(" ".repeat(this.innerWidth - used), THEME.text, rowBg))
      row.content = new StyledText(chunks)
      row.bg = rowBg
    })
  }

  private clearRows(): void {
    for (const row of this.rows) {
      this.box.remove(row)
      row.destroy()
    }
    this.rows = []
  }
}
