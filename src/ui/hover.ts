import type { TextRenderable } from "@opentui/core"

export interface HoverColors {
  fg?: string
  bg?: string
}

export interface HoverBinding {
  reset: () => void
}

/** 为可点击文本元素绑定悬停高亮：移入切换为 hover 配色，移出恢复 normal 配色 */
export function attachHover(
  el: TextRenderable,
  normal: HoverColors,
  hover: HoverColors,
  onChange?: (hovered: boolean) => void,
): HoverBinding {
  let hovered = false
  const apply = (next: boolean) => {
    hovered = next
    if (normal.fg !== undefined || hover.fg !== undefined) el.fg = next ? hover.fg ?? normal.fg : normal.fg
    if (normal.bg !== undefined || hover.bg !== undefined) el.bg = next ? hover.bg ?? normal.bg : normal.bg
    onChange?.(next)
  }
  el.onMouseOver = () => {
    if (!hovered) apply(true)
  }
  el.onMouseOut = () => {
    if (hovered) apply(false)
  }
  return {
    reset: () => {
      if (hovered) apply(false)
    },
  }
}
