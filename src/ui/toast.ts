import { BoxRenderable, StyledText, TextRenderable, bold, fg, type CliRenderer } from "@opentui/core"
import { THEME } from "./theme"
import { displayWidth, fitDisplay, truncateDisplay } from "./text"

function iconFor(color: string): string {
  if (color === THEME.green) return "✓"
  if (color === THEME.red) return "✕"
  if (color === THEME.yellow) return "!"
  if (color === THEME.accent) return "•"
  return "•"
}

/** 底部右侧小弹窗提示：不触发页头/列表重绘，自动消失，点击可关闭 */
export class ToastView {
  readonly box: BoxRenderable
  private text: TextRenderable
  private timer: ReturnType<typeof setTimeout> | null = null
  private message = ""
  private color: string = THEME.accent
  private duration = 2400
  private hovered = false

  constructor(private renderer: CliRenderer) {
    this.box = new BoxRenderable(renderer, {
      id: "toast",
      position: "absolute",
      left: 1,
      top: 1,
      width: 30,
      height: 3,
      visible: false,
      zIndex: 60,
      border: true,
      borderStyle: "single",
      borderColor: THEME.accent,
      backgroundColor: THEME.overlayBg,
      onMouseOver: () => this.setHovered(true),
      onMouseOut: () => this.setHovered(false),
      onMouseDown: () => this.hide(),
    })
    this.text = new TextRenderable(renderer, {
      id: "toast-text",
      content: "",
      fg: THEME.text,
      bg: THEME.overlayBg,
      selectable: false,
      wrapMode: "none",
      height: 1,
      width: 10,
      onMouseOver: () => this.setHovered(true),
      onMouseOut: () => this.setHovered(false),
      onMouseDown: () => this.hide(),
    })
    this.box.add(this.text)
  }

  get isOpen(): boolean {
    return this.box.visible
  }

  show(message: string, color: string = THEME.accent, duration = 2400): void {
    this.message = message
    this.color = color
    this.duration = duration
    this.hovered = false
    this.paint()
    this.box.visible = true
    if (this.timer) clearTimeout(this.timer)
    this.timer = setTimeout(() => {
      this.timer = null
      this.box.visible = false
    }, duration)
  }

  hide(): void {
    if (this.timer) {
      clearTimeout(this.timer)
      this.timer = null
    }
    this.box.visible = false
  }

  reposition(): void {
    if (this.box.visible) this.paint()
  }

  private setHovered(hovered: boolean): void {
    if (this.hovered === hovered) return
    this.hovered = hovered
    const bgColor = hovered ? THEME.hoverBg : THEME.overlayBg
    this.box.backgroundColor = bgColor
    this.text.bg = bgColor
  }

  private paint(): void {
    const termW = Math.max(20, this.renderer.terminalWidth)
    const termH = Math.max(8, this.renderer.terminalHeight)
    const icon = iconFor(this.color)
    const full = `${icon} ${this.message}`
    const maxText = Math.max(8, termW - 8)
    const shown = truncateDisplay(full, maxText)
    const innerWidth = Math.max(8, displayWidth(shown) + 2)
    const boxWidth = Math.min(termW - 2, innerWidth + 2)
    const boxHeight = 3
    const x = Math.max(1, termW - boxWidth - 1)
    const y = Math.max(1, termH - 2 - boxHeight - 1)
    this.box.left = x
    this.box.top = y
    this.box.width = boxWidth
    this.box.height = boxHeight
    this.box.borderColor = this.color
    this.text.width = Math.max(1, boxWidth - 2)
    this.text.content = new StyledText([
      fg(this.color)(` ${icon} `),
      fg(this.color === THEME.muted ? THEME.text : THEME.bright)(bold(fitDisplay(this.message, Math.max(1, boxWidth - 5)))),
    ])
  }
}
