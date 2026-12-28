/** 终端显示宽度工具：中文/全角字符占 2 列，避免按 JS 字符串长度对齐导致错位 */

function charWidth(code: number): number {
  if (code === 0) return 0
  if (code < 32 || (code >= 0x7f && code < 0xa0)) return 0
  if (
    (code >= 0x0300 && code <= 0x036f) ||
    (code >= 0x1ab0 && code <= 0x1aff) ||
    (code >= 0x1dc0 && code <= 0x1dff) ||
    (code >= 0x20d0 && code <= 0x20ff) ||
    (code >= 0xfe20 && code <= 0xfe2f)
  ) {
    return 0
  }
  if (
    (code >= 0x1100 && code <= 0x115f) ||
    (code >= 0x2e80 && code <= 0x303e) ||
    (code >= 0x3041 && code <= 0x33ff) ||
    (code >= 0x3400 && code <= 0x4dbf) ||
    (code >= 0x4e00 && code <= 0x9fff) ||
    (code >= 0xa000 && code <= 0xa4cf) ||
    (code >= 0xac00 && code <= 0xd7a3) ||
    (code >= 0xf900 && code <= 0xfaff) ||
    (code >= 0xfe30 && code <= 0xfe4f) ||
    (code >= 0xff00 && code <= 0xff60) ||
    (code >= 0xffe0 && code <= 0xffe6) ||
    (code >= 0x1f300 && code <= 0x1faff) ||
    (code >= 0x20000 && code <= 0x3fffd)
  ) {
    return 2
  }
  return 1
}

export function displayWidth(text: string): number {
  let width = 0
  for (const ch of text) width += charWidth(ch.codePointAt(0) ?? 0)
  return width
}

/** 按显示宽度截断，超出时末尾加省略号 */
export function truncateDisplay(text: string, maxWidth: number): string {
  if (maxWidth <= 0) return ""
  if (displayWidth(text) <= maxWidth) return text
  if (maxWidth === 1) return "…"
  let out = ""
  let used = 0
  const limit = maxWidth - 1
  for (const ch of text) {
    const w = charWidth(ch.codePointAt(0) ?? 0)
    if (used + w > limit) break
    out += ch
    used += w
  }
  return out + "…"
}

/** 从左侧截断（保留尾部），超出时开头加省略号，用于路径 */
export function truncateDisplayLeft(text: string, maxWidth: number): string {
  if (maxWidth <= 0) return ""
  if (displayWidth(text) <= maxWidth) return text
  if (maxWidth === 1) return "…"
  let out = ""
  let used = 0
  const limit = maxWidth - 1
  for (let i = text.length - 1; i >= 0; i--) {
    const ch = text[i]!
    const w = charWidth(ch.codePointAt(0) ?? 0)
    if (used + w > limit) break
    out = ch + out
    used += w
  }
  return "…" + out
}

/** 按显示宽度补空格 */
export function padDisplay(text: string, width: number, align: "left" | "right" = "left"): string {
  const diff = width - displayWidth(text)
  if (diff <= 0) return text
  return align === "right" ? " ".repeat(diff) + text : text + " ".repeat(diff)
}

/** 用空格填满到指定显示宽度（内容过长时先截断） */
export function fitDisplay(text: string, width: number, align: "left" | "right" = "left"): string {
  return padDisplay(truncateDisplay(text, width), width, align)
}
