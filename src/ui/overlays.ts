import {
  BoxRenderable,
  InputRenderable,
  ScrollBoxRenderable,
  StyledText,
  TextRenderable,
  bold,
  fg,
  type CliRenderer,
  type TextChunk,
} from "@opentui/core"
import { actionCommand, type ActionDef } from "../core/actions"
import type { BatchResult, RepoInfo } from "../types"
import { ResponsiveButtonBar, type ButtonDef } from "./chrome"
import { attachHover, type HoverBinding } from "./hover"
import { THEME } from "./theme"
import { displayWidth, padDisplay } from "./text"

export interface BatchMenuItem {
  action: ActionDef
  enabled: boolean
  reason?: string
  hint?: string
}

export interface BatchMenuHandlers {
  onSelect: (action: ActionDef) => void
  onBack: () => void
}

export class BatchMenuView {
  readonly box: BoxRenderable
  private scroll: ScrollBoxRenderable
  private header: TextRenderable
  private actionRows: TextRenderable[] = []
  private back: TextRenderable
  private renderer: CliRenderer
  private items: BatchMenuItem[] = []
  private hoveredIndex = -1

  constructor(renderer: CliRenderer, private handlers: BatchMenuHandlers) {
    this.renderer = renderer
    this.box = new BoxRenderable(renderer, {
      id: "batch-menu",
      flexGrow: 1,
      width: "100%",
      height: "100%",
      visible: false,
      border: true,
      borderStyle: "single",
      borderColor: THEME.accent,
      backgroundColor: THEME.overlayBg,
      title: " 批量操作 ",
      titleColor: THEME.accent,
      titleAlignment: "left",
      padding: 1,
      flexDirection: "column",
    })
    this.scroll = new ScrollBoxRenderable(renderer, {
      id: "batch-scroll",
      width: "100%",
      height: "100%",
      scrollY: true,
      scrollX: false,
      viewportCulling: true,
      backgroundColor: THEME.overlayBg,
      viewportOptions: { backgroundColor: THEME.overlayBg },
      contentOptions: { backgroundColor: THEME.overlayBg },
      scrollbarOptions: {
        trackOptions: { foregroundColor: THEME.border, backgroundColor: THEME.overlayBg },
      },
    })
    this.scroll.focusable = false
    this.box.add(this.scroll)
    this.header = new TextRenderable(renderer, {
      id: "batch-menu-header",
      content: "",
      fg: THEME.text,
      bg: THEME.overlayBg,
      selectable: false,
      width: "100%",
    })
    this.back = new TextRenderable(renderer, {
      id: "batch-back",
      content: "",
      fg: THEME.muted,
      bg: THEME.overlayBg,
      selectable: false,
      width: "100%",
      marginTop: 1,
      onMouseOver: () => {
        this.back.bg = THEME.hoverBg
      },
      onMouseOut: () => {
        this.back.bg = THEME.overlayBg
      },
      onMouseDown: (event) => {
        if (event.button === 0) this.handlers.onBack()
      },
    })
    this.scroll.add(this.header)
    this.scroll.add(this.back)
  }

  show(items: BatchMenuItem[], targets: RepoInfo[], selectionCount: number, currentLabel: string): void {
    this.items = items
    this.hoveredIndex = -1
    this.back.bg = THEME.overlayBg
    this.header.content = new StyledText([
      fg(THEME.muted)(" 目标: "),
      fg(THEME.accent)(bold(`${targets.length} 个仓库`)),
      fg(THEME.muted)(selectionCount > 0 ? `（来自已勾选 ${selectionCount} 个）` : `（当前: ${currentLabel}）`),
    ])
    this.back.content = new StyledText([
      fg(THEME.accent)(" [Esc]"),
      fg(THEME.muted)(" 返回列表（可点击）"),
    ])

    this.clearActions()
    items.forEach((item, index) => {
      const { action } = item
      const row = new TextRenderable(this.renderer, {
        id: `batch-action-${index}`,
        content: this.formatAction(item, false),
        fg: item.enabled ? THEME.text : THEME.muted,
        bg: THEME.overlayBg,
        selectable: false,
        width: "100%",
        marginTop: index === 0 ? 1 : 0,
        onMouseOver: () => this.setHoveredAction(index),
        onMouseMove: () => this.setHoveredAction(index),
        onMouseOut: () => this.clearHoveredAction(index),
        onMouseDown: (event) => {
          if (event.button === 0 && item.enabled) this.handlers.onSelect(action)
        },
      })
      this.actionRows.push(row)
      this.scroll.add(row, index + 1)
    })
    this.scroll.scrollTo(0)
  }

  close(): void {
    this.box.visible = false
  }

  private setHoveredAction(index: number): void {
    const item = this.items[index]
    if (!item?.enabled || this.hoveredIndex === index) return
    const prev = this.hoveredIndex
    this.hoveredIndex = index
    if (prev >= 0) this.paintActionRow(prev)
    this.paintActionRow(index)
  }

  private clearHoveredAction(index: number): void {
    if (this.hoveredIndex !== index) return
    this.hoveredIndex = -1
    this.paintActionRow(index)
  }

  private paintActionRow(index: number): void {
    const item = this.items[index]
    const el = this.actionRows[index]
    if (!item || !el) return
    const hovered = index === this.hoveredIndex && item.enabled
    el.content = this.formatAction(item, hovered)
    el.bg = hovered ? THEME.hoverBg : THEME.overlayBg
  }

  private formatAction(item: BatchMenuItem, hovered: boolean): StyledText {
    const { action } = item
    const active = hovered && item.enabled
    const chunks: TextChunk[] = [
      fg(item.enabled ? THEME.accent : THEME.dim)(` [${action.key}]`.padEnd(6)),
      bold(fg(item.enabled ? THEME.bright : THEME.muted)(padDisplay(action.title, 14))),
      fg(item.enabled ? (active ? THEME.text : THEME.muted) : THEME.dim)(action.description),
    ]
    if (!item.enabled) {
      chunks.push(fg(THEME.yellow)(`  ✕ ${item.reason ?? "不可用"}`))
    } else {
      if (action.destructive) chunks.push(fg(THEME.red)("  ⚠ 不可逆"))
      if (item.hint) chunks.push(fg(THEME.accent)(`  [${item.hint}]`))
    }
    return new StyledText(chunks)
  }

  private clearActions(): void {
    for (const el of this.actionRows) {
      this.scroll.remove(el)
      el.destroy()
    }
    this.actionRows = []
    this.hoveredIndex = -1
  }
}

export class ResultView {
  readonly box: BoxRenderable
  onBack?: () => void
  onToolbarOverflow?: (hidden: ButtonDef[], anchorX: number) => void
  onBeforeAction?: () => void
  private header: TextRenderable
  private toolbar: ResponsiveButtonBar
  private scroll: ScrollBoxRenderable
  private elements: TextRenderable[] = []
  private renderer: CliRenderer

  constructor(renderer: CliRenderer) {
    this.renderer = renderer
    this.box = new BoxRenderable(renderer, {
      id: "result-view",
      flexGrow: 1,
      width: "100%",
      height: "100%",
      visible: false,
      border: true,
      borderStyle: "single",
      borderColor: THEME.border,
      backgroundColor: THEME.panel,
      title: " 执行结果 ",
      titleColor: THEME.accent,
      titleAlignment: "left",
      flexDirection: "column",
    })
    const headerBar = new BoxRenderable(renderer, {
      id: "result-header-bar",
      width: "100%",
      height: 1,
      flexShrink: 0,
      flexDirection: "row",
      backgroundColor: THEME.panel,
    })
    this.header = new TextRenderable(renderer, {
      id: "result-header",
      content: "",
      fg: THEME.text,
      bg: THEME.panel,
      selectable: false,
      flexGrow: 1,
      height: 1,
      wrapMode: "none",
    })
    headerBar.add(this.header)
    this.toolbar = new ResponsiveButtonBar(renderer, {
      id: "result-toolbar",
      bg: THEME.panelAlt,
      paddingLeft: 1,
      onOverflow: (hidden, anchorX) => this.onToolbarOverflow?.(hidden, anchorX),
    })
    const act = (fn: () => void) => () => {
      this.onBeforeAction?.()
      fn()
    }
    this.toolbar.setButtons([
      { id: "result-pgup", label: "上页 PgUp", onClick: act(() => this.scrollBy(-15)) },
      { id: "result-pgdn", label: "下页 PgDn", onClick: act(() => this.scrollBy(15)) },
      { id: "result-top", label: "顶部 g", onClick: act(() => this.scrollToTop()) },
      { id: "result-bottom", label: "底部 G", onClick: act(() => this.scrollToEnd()) },
      { id: "result-back", label: "← 返回列表 Esc", pinRight: true, onClick: act(() => this.onBack?.()) },
    ])
    this.scroll = new ScrollBoxRenderable(renderer, {
      id: "result-scroll",
      width: "100%",
      flexGrow: 1,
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
    this.scroll.focusable = false
    this.box.add(headerBar)
    this.box.add(this.toolbar.box)
    this.box.add(this.scroll)
  }

  setWidth(width: number): void {
    this.toolbar.setWidth(Math.max(10, width - 2))
  }

  show(title: string, results: BatchResult[]): void {
    this.setWidth(this.renderer.terminalWidth)
    this.toolbar.resetHover()
    const ok = results.filter((result) => result.ok && !result.skipped).length
    const fail = results.filter((result) => !result.ok && !result.skipped).length
    const skipped = results.filter((result) => result.skipped).length
    const headerChunks: TextChunk[] = [
      fg(THEME.bright)(bold(` ${title}  `)),
      fg(THEME.green)(`✓ ${ok}`),
      fg(THEME.muted)("   "),
      fail > 0 ? fg(THEME.red)(`✕ ${fail}`) : fg(THEME.muted)("✕ 0"),
    ]
    if (skipped > 0) {
      headerChunks.push(fg(THEME.muted)("   "))
      headerChunks.push(fg(THEME.yellow)(`⊘ ${skipped}`))
    }
    headerChunks.push(fg(THEME.muted)(`   共 ${results.length} 个仓库`))
    this.header.content = new StyledText(headerChunks)

    this.clear()
    results.forEach((result, index) => {
      const el = new TextRenderable(this.renderer, {
        id: `result-row-${index}`,
        content: this.formatResult(result),
        fg: THEME.text,
        bg: THEME.panel,
        selectable: false,
        width: "100%",
        wrapMode: "word",
      })
      this.elements.push(el)
      this.scroll.add(el)
    })
    this.scroll.scrollTo(0)
    this.box.visible = true
  }

  close(): void {
    this.box.visible = false
  }

  scrollBy(delta: number): void {
    this.scroll.scrollBy(delta)
  }

  scrollToTop(): void {
    this.scroll.scrollTo(0)
  }

  scrollToEnd(): void {
    this.scroll.scrollTo(Infinity)
  }

  private clear(): void {
    for (const el of this.elements) {
      this.scroll.remove(el)
      el.destroy()
    }
    this.elements = []
  }

  private formatResult(result: BatchResult): StyledText {
    if (result.skipped) {
      const skippedChunks: TextChunk[] = [
        fg(THEME.yellow)(" ⊘"),
        fg(THEME.bright)(` ${result.repo.path}`),
        fg(THEME.yellow)("  跳过\n"),
      ]
      for (const line of result.output.split("\n").slice(0, 3)) {
        skippedChunks.push(fg(THEME.muted)(`   ${line}\n`))
      }
      skippedChunks.push(fg(THEME.border)(" ────────────────────────────────────────\n"))
      return new StyledText(skippedChunks)
    }
    const chunks: TextChunk[] = [
      result.ok ? fg(THEME.green)(" ✓") : fg(THEME.red)(" ✕"),
      fg(THEME.bright)(` ${result.repo.path}`),
      fg(THEME.muted)(`  ${result.durationMs}ms\n`),
    ]
    const lines = result.output.split("\n")
    const maxLines = 12
    for (const line of lines.slice(0, maxLines)) {
      chunks.push(fg(result.ok ? THEME.text : THEME.red)(`   ${line}\n`))
    }
    if (lines.length > maxLines) {
      chunks.push(fg(THEME.muted)(`   … (${lines.length - maxLines} 行已省略)\n`))
    }
    chunks.push(fg(THEME.border)(" ────────────────────────────────────────\n"))
    return new StyledText(chunks)
  }
}

export interface ConfirmHandlers {
  onConfirm: () => void
  onCancel: () => void
}

export class ConfirmView {
  readonly box: BoxRenderable
  private text: TextRenderable
  private yesButton: TextRenderable
  private noButton: TextRenderable
  private yesHover: HoverBinding
  private noHover: HoverBinding

  constructor(renderer: CliRenderer, handlers: ConfirmHandlers) {
    this.box = new BoxRenderable(renderer, {
      id: "confirm-view",
      flexGrow: 1,
      width: "100%",
      height: "100%",
      visible: false,
      border: true,
      borderStyle: "double",
      borderColor: THEME.red,
      backgroundColor: THEME.overlayBg,
      title: " 确认操作 ",
      titleColor: THEME.red,
      titleAlignment: "left",
      padding: 1,
      flexDirection: "column",
      justifyContent: "center",
      alignItems: "center",
    })
    this.text = new TextRenderable(renderer, {
      id: "confirm-text",
      content: "",
      fg: THEME.text,
      bg: THEME.overlayBg,
      selectable: false,
    })
    const buttons = new BoxRenderable(renderer, {
      id: "confirm-buttons",
      flexDirection: "row",
      justifyContent: "center",
      alignItems: "center",
      marginTop: 1,
      backgroundColor: THEME.overlayBg,
    })
    this.yesButton = new TextRenderable(renderer, {
      id: "confirm-yes",
      content: "",
      fg: THEME.bright,
      bg: THEME.dangerBg,
      selectable: false,
      onMouseDown: (event) => {
        if (event.button === 0) handlers.onConfirm()
      },
    })
    this.yesHover = attachHover(
      this.yesButton,
      { fg: THEME.bright, bg: THEME.dangerBg },
      { fg: THEME.bright, bg: THEME.hoverDangerBg },
    )
    this.noButton = new TextRenderable(renderer, {
      id: "confirm-no",
      content: "",
      fg: THEME.bright,
      bg: THEME.buttonBg,
      selectable: false,
      marginLeft: 4,
      onMouseDown: (event) => {
        if (event.button === 0) handlers.onCancel()
      },
    })
    this.noHover = attachHover(
      this.noButton,
      { fg: THEME.bright, bg: THEME.buttonBg },
      { fg: THEME.bright, bg: THEME.hoverButtonBg },
    )
    buttons.add(this.yesButton)
    buttons.add(this.noButton)
    this.box.add(this.text)
    this.box.add(buttons)
  }

  show(action: ActionDef, arg: string, targets: RepoInfo[]): void {
    const command = actionCommand(action, arg)
    const scope =
      targets.length <= 5
        ? targets.map((repo) => repo.path).join(", ")
        : `${targets.slice(0, 5).map((repo) => repo.path).join(", ")} 等 ${targets.length} 个`
    const chunks: TextChunk[] = [
      fg(THEME.red)(bold(` ⚠ 即将对 ${targets.length} 个仓库执行不可逆操作\n\n`)),
      fg(THEME.muted)(" 命令: "),
      fg(THEME.bright)(command),
      fg(THEME.text)("\n"),
      fg(THEME.muted)(" 范围: "),
      fg(THEME.text)(scope),
    ]
    this.text.content = new StyledText(chunks)
    this.yesButton.content = new StyledText([bold(" [y] 确认执行 ")])
    this.noButton.content = new StyledText([bold(" [n / Esc] 取消 ")])
  }

  open(): void {
    this.yesHover.reset()
    this.noHover.reset()
    this.box.visible = true
  }

  close(): void {
    this.yesHover.reset()
    this.noHover.reset()
    this.box.visible = false
  }
}

export class InputBar {
  readonly box: BoxRenderable
  readonly input: InputRenderable
  onConfirm?: () => void
  onCancel?: () => void
  private labelText: TextRenderable
  private confirmButton: TextRenderable
  private cancelButton: TextRenderable
  private confirmHover: HoverBinding
  private cancelHover: HoverBinding
  private focusToken = 0

  constructor(renderer: CliRenderer) {
    this.box = new BoxRenderable(renderer, {
      id: "input-bar",
      width: "100%",
      height: 3,
      visible: false,
      flexShrink: 0,
      border: true,
      borderStyle: "single",
      borderColor: THEME.accent,
      backgroundColor: THEME.panel,
      title: " 输入 ",
      titleColor: THEME.accent,
      titleAlignment: "left",
      flexDirection: "row",
    })
    this.labelText = new TextRenderable(renderer, {
      id: "input-label",
      content: "",
      fg: THEME.bright,
      bg: THEME.panel,
      selectable: false,
      flexShrink: 0,
      wrapMode: "none",
    })
    this.input = new InputRenderable(renderer, {
      id: "input-field",
      flexGrow: 1,
      flexShrink: 1,
      minWidth: 4,
      backgroundColor: THEME.panel,
      focusedBackgroundColor: THEME.panel,
      textColor: THEME.bright,
      focusedTextColor: THEME.bright,
      placeholderColor: THEME.dim,
    })
    this.confirmButton = new TextRenderable(renderer, {
      id: "input-confirm",
      content: " 确认 Enter ",
      fg: THEME.bright,
      bg: THEME.accent,
      selectable: false,
      height: 1,
      flexShrink: 0,
      wrapMode: "none",
      marginLeft: 1,
      onMouseDown: (event) => {
        if (event.button === 0) this.onConfirm?.()
      },
    })
    this.confirmHover = attachHover(
      this.confirmButton,
      { fg: THEME.bright, bg: THEME.accent },
      { fg: "#04101f", bg: THEME.hoverAccentBg },
    )
    this.cancelButton = new TextRenderable(renderer, {
      id: "input-cancel",
      content: " 取消 Esc ",
      fg: THEME.text,
      bg: THEME.buttonBg,
      selectable: false,
      height: 1,
      flexShrink: 0,
      wrapMode: "none",
      marginLeft: 1,
      onMouseDown: (event) => {
        if (event.button === 0) this.onCancel?.()
      },
    })
    this.cancelHover = attachHover(
      this.cancelButton,
      { fg: THEME.text, bg: THEME.buttonBg },
      { fg: THEME.bright, bg: THEME.hoverButtonBg },
    )
    this.box.add(this.labelText)
    this.box.add(this.input)
    this.box.add(this.confirmButton)
    this.box.add(this.cancelButton)
    this.box.onMouseDown = (event) => {
      if (event.button === 0) this.input.focus()
    }
  }

  get isOpen(): boolean {
    return this.box.visible
  }

  refocus(): void {
    const token = ++this.focusToken
    setTimeout(() => {
      if (token === this.focusToken && this.box.visible) this.input.focus()
    }, 0)
  }

  open(label: string, placeholder: string, initial = "", cancelLabel = "取消 Esc"): void {
    this.labelText.content = ` ${label}: `
    this.cancelButton.content = ` ${cancelLabel} `
    this.input.placeholder = placeholder
    this.input.value = initial
    this.confirmHover.reset()
    this.cancelHover.reset()
    this.box.visible = true
    const token = ++this.focusToken
    setTimeout(() => {
      if (token === this.focusToken && this.box.visible) this.input.focus()
    }, 0)
  }

  close(): void {
    this.focusToken++
    this.input.blur()
    this.box.visible = false
  }
}

function helpLine(key: string, desc: string): TextChunk[] {
  return [fg(THEME.accent)(bold(` ${key.padEnd(24)}`)), fg(THEME.text)(`${desc}\n`)]
}

function helpTitle(title: string): TextChunk[] {
  return [
    fg(THEME.border)("\n ── "),
    fg(THEME.accent)(bold(title)),
    fg(THEME.border)(" ──────────────────────────────────────────\n"),
  ]
}

export class HelpView {
  readonly box: BoxRenderable
  onClose?: () => void
  onToolbarOverflow?: (hidden: ButtonDef[], anchorX: number) => void
  onBeforeAction?: () => void
  private toolbar: ResponsiveButtonBar
  private content: BoxRenderable
  private scroll: ScrollBoxRenderable

  constructor(private renderer: CliRenderer) {
    this.box = new BoxRenderable(renderer, {
      id: "help-view",
      flexGrow: 1,
      width: "100%",
      height: "100%",
      visible: false,
      border: true,
      borderStyle: "double",
      borderColor: THEME.accent,
      backgroundColor: THEME.overlayBg,
      title: " 帮助 · 快捷键 ",
      titleColor: THEME.accent,
      titleAlignment: "left",
      flexDirection: "column",
    })
    this.toolbar = new ResponsiveButtonBar(renderer, {
      id: "help-toolbar",
      bg: THEME.overlayBg,
      paddingLeft: 1,
      onOverflow: (hidden, anchorX) => this.onToolbarOverflow?.(hidden, anchorX),
    })
    const act = (fn: () => void) => () => {
      this.onBeforeAction?.()
      fn()
    }
    this.toolbar.setButtons([
      { id: "help-close", label: "← 关闭 Esc", onClick: act(() => this.onClose?.()) },
      { label: "上页 PgUp", onClick: act(() => this.scrollBy(-12)) },
      { label: "下页 PgDn", onClick: act(() => this.scrollBy(12)) },
      { label: "顶部 g", onClick: act(() => this.scrollToTop()) },
      { label: "底部 G", onClick: act(() => this.scrollToEnd()) },
    ])
    this.content = new BoxRenderable(renderer, {
      id: "help-body",
      width: "100%",
      flexGrow: 1,
      flexDirection: "column",
      backgroundColor: THEME.overlayBg,
    })
    this.scroll = new ScrollBoxRenderable(renderer, {
      id: "help-scroll",
      width: "100%",
      height: "100%",
      scrollY: true,
      scrollX: false,
      backgroundColor: THEME.overlayBg,
      viewportOptions: { backgroundColor: THEME.overlayBg },
      contentOptions: { backgroundColor: THEME.overlayBg },
      scrollbarOptions: {
        trackOptions: { foregroundColor: THEME.accent, backgroundColor: THEME.overlayBg },
      },
    })
    this.scroll.focusable = false
    const text = new TextRenderable(renderer, {
      id: "help-text",
      content: "",
      fg: THEME.text,
      bg: THEME.overlayBg,
      selectable: false,
      width: "100%",
      wrapMode: "word",
    })
    const chunks: TextChunk[] = []
    const push = (...items: TextChunk[]) => chunks.push(...items)

    push(...helpTitle("导航与选择"))
    push(...helpLine("↑ / ↓ 或 k / j", "移动光标（列表自动滚动）"))
    push(...helpLine("PgUp / PgDn", "翻页移动 10 行"))
    push(...helpLine("g / G 或 Home / End", "跳到顶部 / 底部"))
    push(...helpLine("Space 或 v", "勾选当前仓库 / 当前目录整组"))
    push(...helpLine("鼠标左键点击", "移动光标；点击 [ ] 勾选；双击快速勾选"))
    push(...helpLine("鼠标右键仓库/目录行", "打开上下文菜单（不改变勾选/折叠，目录行作用于其下全部仓库）"))
    push(...helpLine("Menu / Shift+F10 / m", "键盘打开当前行上下文菜单；菜单内 ↑↓/j/k、PgUp/PgDn、g/G、Enter、Esc"))
    push(...helpLine("右键详情/Diff 变更文件", "文件级菜单：查看 Diff、暂存、取消暂存、放弃改动、复制路径"))
    push(...helpLine("a / u", "全选当前可见仓库 / 清空选择"))
    push(...helpLine("鼠标滚轮 / 拖动滚动条", "滚动列表（不移动光标）"))
    push(...helpLine("工具栏按钮", "列表顶部单行自适应按钮；窄屏自动收进 [更多 ▾] 下拉菜单，排序按钮点击弹出下拉选择"))
    push(...helpLine("D 或工具栏 [仅改动]", "仅显示有改动/错误的仓库及其目录（可与过滤叠加，目录自动展开）"))
    push(...helpLine("工具栏 [全折叠]/[全展开]", "合并为一个切换按钮：当前有展开目录时显示 [全折叠]，全部折叠后变为 [全展开]"))
    push(...helpLine("输入框按钮", "输入框右侧 [确认 Enter] [取消/清除 Esc] 可点击提交或取消"))

    push(...helpTitle("目录树与折叠"))
    push(...helpLine("← 或 h", "折叠当前目录；若已折叠/在仓库上则跳到父目录"))
    push(...helpLine("→ 或 l", "展开当前目录；若已展开则进入首个子项"))
    push(...helpLine("z", "切换当前目录的折叠状态"))
    push(...helpLine("Z / X", "全部折叠 / 全部展开（也可点工具栏合并后的切换按钮）"))
    push(...helpLine("点击 ▸/▾ 或双击目录", "折叠 / 展开该目录"))

    push(...helpTitle("过滤（支持组合语法）"))
    push(...helpLine("/", "打开过滤输入框，输入实时生效"))
    push(...helpLine("空格分隔多词", "AND 组合，例如：sdk -hisilicon dirty"))
    push(...helpLine("-关键词", "排除匹配项，例如：-app_source"))
    push(...helpLine("@dirty / @clean", "有改动/错误的仓库 / 干净的仓库"))
    push(...helpLine("@ahead / @behind / @error", "领先 / 落后 / 读取失败的仓库"))
    push(...helpLine("@staged/@unstaged/@untracked", "含暂存 / 未暂存 / 未跟踪变更"))
    push(...helpLine("@selected", "仅显示已勾选的仓库"))
    push(...helpLine("Esc", "清除过滤（过滤时目录自动展开）"))

    push(...helpTitle("排序"))
    push(...helpLine("s", "切换排序字段：路径 → 状态 → 改动数 → 落后 → 领先 → 最近提交"))
    push(...helpLine("S", "切换当前排序字段的升序 / 降序"))
    push(...helpLine("点击 [排序] 按钮", "弹出下拉菜单，可直接点选排序字段（↑↓ + Enter / 数字键 1-6 也可选择）"))
    push(...helpLine("排序指示", "列表标题显示当前排序，如 [改动数↓]"))

    push(...helpTitle("查看 Diff"))
    push(...helpLine("d", "打开当前仓库（或目录下首个有改动的仓库）的 diff 视图"))
    push(...helpLine("点击详情中的变更文件", "直接打开该文件的 diff 并定位到该文件"))
    push(...helpLine("↑ / ↓ 或 k / j", "diff 视图中切换变更文件"))
    push(...helpLine("PgUp / PgDn", "滚动 diff 内容一页"))
    push(...helpLine("g / G", "diff 内容跳到顶部 / 底部"))
    push(...helpLine("鼠标点击 / 滚轮 / 拖动", "点击左侧文件查看 diff；滚轮/拖动滚动右侧内容"))
    push(...helpLine("Diff 工具栏", "可点击返回、切换文件、上/下页、顶部/底部"))
    push(...helpLine("Esc / d / q", "关闭 diff 视图返回列表"))

    push(...helpTitle("批量操作与刷新"))
    push(...helpLine("Enter", "打开批量操作菜单（已勾选时作用于已勾选仓库）"))
    push(...helpLine("右键菜单 / 批量操作", "支持 Fetch/Pull/Push/Status/Log/Add/Unstage/Commit/Stash/Discard/Clean/Checkout/Branch/Reset；不可用项灰显原因，多目标执行时自动跳过不适用仓库"))
    push(...helpLine("切换分支 / 重置提交", "右键菜单或批量菜单中 c / r 弹出选择器（列表模式 r 仍为刷新）：列出本地分支或最近 10 条提交，可 [加载更多] / [刷新] / [手动输入]；选择器内 ↑↓ 选择、Enter 确认、Esc 取消"))
    push(...helpLine("右键菜单操作", "菜单顶部显示目标摘要；↑↓/j/k 移动、PgUp/PgDn 翻页、Home/End 或 g/G 首尾、Enter 执行、Esc 关闭；鼠标悬停/点击/滚轮可用"))
    push(...helpLine("f", "重新扫描全部仓库"))
    push(...helpLine("r", "刷新当前仓库或目录下所有仓库的状态"))
    push(...helpLine("?", "打开 / 关闭本帮助"))
    push(...helpLine("q 或 Ctrl+C", "退出程序（也可点击列表工具栏 [退出]）"))
    push(...helpLine("结果 / 帮助视图", "顶部自适应按钮可点击返回、上/下页、顶部/底部；放不下时收进 [更多 ▾]；也可滚轮/拖动滚动条"))
    push(fg(THEME.muted)("\n 按 Esc / ? / q 或点击 [← 关闭] 关闭帮助；↑↓ / PgUp/PgDn / g/G 或按钮/滚轮可滚动\n"))

    text.content = new StyledText(chunks)
    this.scroll.add(text)
    this.content.add(this.scroll)
    this.box.add(this.toolbar.box)
    this.box.add(this.content)
  }

  open(): void {
    this.box.visible = true
    this.toolbar.resetHover()
    this.setWidth(this.renderer.terminalWidth)
    this.scroll.scrollTo(0)
  }

  setWidth(width: number): void {
    this.toolbar.setWidth(Math.max(10, width - 2))
  }

  close(): void {
    this.box.visible = false
  }

  scrollBy(delta: number): void {
    this.scroll.scrollBy(delta)
  }

  scrollToTop(): void {
    this.scroll.scrollTo(0)
  }

  scrollToEnd(): void {
    this.scroll.scrollTo(Infinity)
  }
}
