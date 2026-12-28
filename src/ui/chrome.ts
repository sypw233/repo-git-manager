import { BoxRenderable, TextRenderable, type CliRenderer, type StyledText } from "@opentui/core"
import { THEME } from "./theme"
import { displayWidth, truncateDisplay } from "./text"
import { attachHover, type HoverBinding } from "./hover"

export class HeaderBar {
  readonly box: BoxRenderable
  private text: TextRenderable
  private width: number
  private raw = ""
  private rawCompact = ""

  constructor(renderer: CliRenderer) {
    this.width = renderer.terminalWidth
    this.box = new BoxRenderable(renderer, {
      id: "header",
      width: "100%",
      height: 1,
      flexShrink: 0,
      backgroundColor: THEME.panelAlt,
      paddingLeft: 0,
      paddingRight: 0,
    })
    this.text = new TextRenderable(renderer, {
      id: "header-text",
      content: "",
      fg: THEME.text,
      bg: THEME.panelAlt,
      selectable: false,
      wrapMode: "none",
      width: "100%",
      height: 1,
    })
    this.box.add(this.text)
  }

  setWidth(width: number): void {
    this.width = width
    this.apply()
  }

  set(content: string | StyledText, compact?: string): void {
    if (typeof content === "string") {
      this.raw = content
      this.rawCompact = compact ?? ""
      this.apply()
    } else {
      this.text.content = content
    }
  }

  private apply(): void {
    const max = Math.max(10, this.width)
    const text =
      this.rawCompact && displayWidth(this.raw) > max ? this.rawCompact : this.raw
    this.text.content = truncateDisplay(text, max)
  }
}

export class FooterBar {
  readonly box: BoxRenderable
  private statusText: TextRenderable
  private hintText: TextRenderable
  private width: number
  private rawStatus = ""
  private rawStatusColor: string = THEME.muted
  private rawHint = ""
  private compactHint = ""
  private shortHint = ""

  constructor(renderer: CliRenderer) {
    this.width = renderer.terminalWidth
    this.box = new BoxRenderable(renderer, {
      id: "footer",
      width: "100%",
      height: 2,
      flexShrink: 0,
      flexDirection: "column",
      backgroundColor: THEME.panelAlt,
      paddingLeft: 1,
      paddingRight: 1,
    })
    this.statusText = new TextRenderable(renderer, {
      id: "footer-status",
      content: "",
      fg: THEME.muted,
      bg: THEME.panelAlt,
      selectable: false,
      wrapMode: "none",
      height: 1,
    })
    this.hintText = new TextRenderable(renderer, {
      id: "footer-hint",
      content: "",
      fg: THEME.dim,
      bg: THEME.panelAlt,
      selectable: false,
      wrapMode: "none",
      height: 1,
    })
    this.box.add(this.statusText)
    this.box.add(this.hintText)
  }

  setWidth(width: number): void {
    this.width = width
    this.apply()
  }

  setStatus(message: string, color: string = THEME.muted): void {
    this.rawStatus = message
    this.rawStatusColor = color
    this.apply()
  }

  setHints(message: string, compact?: string, short?: string): void {
    this.rawHint = message
    this.compactHint = compact ?? ""
    this.shortHint = short ?? ""
    this.apply()
  }

  private apply(): void {
    const max = Math.max(10, this.width - 2)
    this.statusText.fg = this.rawStatusColor
    this.statusText.content = truncateDisplay(this.rawStatus, max)
    const candidates = [this.rawHint, this.compactHint, this.shortHint]
    const hint = candidates.find((text) => text && displayWidth(text) <= max) ?? this.rawHint
    this.hintText.content = truncateDisplay(hint, max)
  }
}

export interface ButtonDef {
  id?: string
  label: string
  onClick: () => void
  fg?: string
  bg?: string
  active?: boolean
  danger?: boolean
  pinRight?: boolean
}

/** 一行可点击按钮栏，用于给所有键盘操作提供鼠标入口 */
export class ButtonBar {
  readonly box: BoxRenderable
  private buttons: TextRenderable[] = []
  private hovers: HoverBinding[] = []
  private renderer: CliRenderer
  private barBg: string

  constructor(
    renderer: CliRenderer,
    opts: { id: string; bg?: string; paddingLeft?: number; paddingRight?: number },
  ) {
    this.renderer = renderer
    this.barBg = opts.bg ?? THEME.panelAlt
    this.box = new BoxRenderable(renderer, {
      id: opts.id,
      width: "100%",
      height: 1,
      flexShrink: 0,
      flexDirection: "row",
      backgroundColor: this.barBg,
      paddingLeft: opts.paddingLeft ?? 0,
      paddingRight: opts.paddingRight ?? 0,
    })
  }

  setButtons(buttons: ButtonDef[]): void {
    for (const el of this.buttons) {
      this.box.remove(el)
      el.destroy()
    }
    this.buttons = []
    this.hovers = []
    buttons.forEach((def, index) => {
      const fgColor = def.fg ?? THEME.accent
      const bgColor = def.bg ?? THEME.buttonBg
      const el = new TextRenderable(this.renderer, {
        id: `${this.box.id}-btn-${index}`,
        content: ` ${def.label} `,
        fg: fgColor,
        bg: bgColor,
        selectable: false,
        wrapMode: "none",
        height: 1,
        flexShrink: 0,
        marginRight: 1,
        onMouseDown: (event) => {
          if (event.button === 0) def.onClick()
        },
      })
      this.hovers.push(
        attachHover(
          el,
          { fg: fgColor, bg: bgColor },
          { fg: THEME.bright, bg: THEME.hoverButtonBg },
        ),
      )
      this.buttons.push(el)
      this.box.add(el)
    })
  }

  resetHover(): void {
    for (const binding of this.hovers) binding.reset()
  }
}

export interface ResponsiveButtonBarOptions {
  id: string
  bg?: string
  paddingLeft?: number
  paddingRight?: number
  onOverflow: (hidden: ButtonDef[], anchorX: number) => void
}

/**
 * 单行自适应工具栏：按终端宽度与字符显示宽度决定显示哪些按钮，
 * 放不下的按钮收进「更多 ▾」；pinRight 的按钮始终固定在右侧。
 */
export class ResponsiveButtonBar {
  readonly box: BoxRenderable
  private renderer: CliRenderer
  private barBg: string
  private paddingLeft: number
  private paddingRight: number
  private width: number
  private defs: ButtonDef[] = []
  private children: (BoxRenderable | TextRenderable)[] = []
  private hovers: HoverBinding[] = []
  private positions = new Map<string, { x: number; width: number }>()

  constructor(renderer: CliRenderer, private opts: ResponsiveButtonBarOptions) {
    this.renderer = renderer
    this.barBg = opts.bg ?? THEME.panelAlt
    this.paddingLeft = opts.paddingLeft ?? 1
    this.paddingRight = opts.paddingRight ?? 1
    this.width = renderer.terminalWidth
    this.box = new BoxRenderable(renderer, {
      id: opts.id,
      width: "100%",
      height: 1,
      flexShrink: 0,
      flexDirection: "row",
      backgroundColor: this.barBg,
      paddingLeft: this.paddingLeft,
      paddingRight: this.paddingRight,
    })
  }

  setWidth(width: number): void {
    this.width = width
    this.layout()
  }

  setButtons(defs: ButtonDef[]): void {
    this.defs = defs
    this.layout()
  }

  getButtonX(id: string): number | undefined {
    return this.positions.get(id)?.x
  }

  getButtonWidth(id: string): number | undefined {
    return this.positions.get(id)?.width
  }

  resetHover(): void {
    for (const binding of this.hovers) binding.reset()
  }

  private itemWidth(label: string): number {
    return displayWidth(label) + 2
  }

  private clear(): void {
    for (const el of this.children) {
      this.box.remove(el)
      el.destroy()
    }
    this.children = []
    this.hovers = []
    this.positions.clear()
  }

  private addButton(def: ButtonDef, id: string, marginRight: number): TextRenderable {
    const active = def.active === true
    const normalFg = active ? "#04101f" : def.danger ? THEME.bright : THEME.text
    const normalBg = active ? THEME.accent : def.danger ? THEME.dangerBg : def.bg ?? THEME.buttonBg
    const hoverFg = active ? "#04101f" : THEME.bright
    const hoverBg = active ? THEME.hoverAccentBg : def.danger ? THEME.hoverDangerBg : THEME.hoverButtonBg
    const el = new TextRenderable(this.renderer, {
      id: `${this.box.id}-${id}`,
      content: ` ${def.label} `,
      fg: normalFg,
      bg: normalBg,
      selectable: false,
      wrapMode: "none",
      height: 1,
      flexShrink: 0,
      marginRight,
      onMouseDown: (event) => {
        if (event.button === 0) def.onClick()
      },
    })
    this.hovers.push(attachHover(el, { fg: normalFg, bg: normalBg }, { fg: hoverFg, bg: hoverBg }))
    this.children.push(el)
    return el
  }

  private layout(): void {
    this.clear()
    const avail = Math.max(0, this.width - this.paddingLeft - this.paddingRight)
    const pinned = this.defs.filter((def) => def.pinRight)
    const normal = this.defs.filter((def) => !def.pinRight)
    const gap = 1
    const pinnedWidth =
      pinned.length === 0
        ? 0
        : pinned.reduce((sum, def) => sum + this.itemWidth(def.label), 0) + gap * (pinned.length - 1)

    const moreLabel = "更多 ▾"
    const moreWidth = this.itemWidth(moreLabel)
    const normalTotal =
      normal.length === 0
        ? 0
        : normal.reduce((sum, def) => sum + this.itemWidth(def.label) + gap, 0)

    let visible: ButtonDef[] = []
    let hidden: ButtonDef[] = []
    if (normalTotal + pinnedWidth <= avail) {
      visible = normal
    } else {
      const moreReserve = moreWidth + gap
      let used = 0
      let overflowed = false
      for (const def of normal) {
        if (overflowed) {
          hidden.push(def)
          continue
        }
        const w = this.itemWidth(def.label) + gap
        if (used + w + moreReserve + pinnedWidth <= avail) {
          visible.push(def)
          used += w
        } else {
          overflowed = true
          hidden.push(def)
        }
      }
    }

    let cursorX = this.paddingLeft
    let normalConsumed = 0
    visible.forEach((def, index) => {
      const id = def.id ?? `btn-${index}`
      const el = this.addButton(def, id, gap)
      this.box.add(el)
      const w = this.itemWidth(def.label)
      this.positions.set(id, { x: cursorX, width: w })
      cursorX += w + gap
      normalConsumed += w + gap
    })

    if (hidden.length > 0) {
      const el = this.addButton(
        {
          label: moreLabel,
          onClick: () => {
            const x = this.positions.get("__more")?.x ?? this.paddingLeft
            this.opts.onOverflow(hidden, x)
          },
        },
        "__more",
        gap,
      )
      this.box.add(el)
      this.positions.set("__more", { x: cursorX, width: moreWidth })
      cursorX += moreWidth + gap
      normalConsumed += moreWidth + gap
    }

    if (pinned.length > 0) {
      const spacer = new BoxRenderable(this.renderer, {
        id: `${this.box.id}-spacer`,
        flexGrow: 1,
        minWidth: 0,
        height: 1,
        backgroundColor: this.barBg,
      })
      this.children.push(spacer)
      this.box.add(spacer)
      const pinnedStart = this.paddingLeft + Math.max(normalConsumed, avail - pinnedWidth)
      let px = pinnedStart
      pinned.forEach((def, index) => {
        const id = def.id ?? `pin-${index}`
        const margin = index === pinned.length - 1 ? 0 : gap
        const el = this.addButton(def, id, margin)
        this.box.add(el)
        const w = this.itemWidth(def.label)
        this.positions.set(id, { x: px, width: w })
        px += w + gap
      })
    }
  }
}
