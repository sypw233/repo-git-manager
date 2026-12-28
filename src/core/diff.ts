import { readFile, stat } from "node:fs/promises"
import type { ChangedFile, DiffLine, FileDiff } from "../types"
import { git } from "./git"

const MAX_DIFF_LINES = 3000
const MAX_UNTRACKED_BYTES = 512 * 1024

function classify(line: string): DiffLine["kind"] {
  if (
    line.startsWith("diff --git ") ||
    line.startsWith("index ") ||
    line.startsWith("--- ") ||
    line.startsWith("+++ ") ||
    line.startsWith("new file mode") ||
    line.startsWith("deleted file mode") ||
    line.startsWith("old mode") ||
    line.startsWith("new mode") ||
    line.startsWith("similarity index") ||
    line.startsWith("dissimilarity index") ||
    line.startsWith("rename from") ||
    line.startsWith("rename to") ||
    line.startsWith("copy from") ||
    line.startsWith("copy to") ||
    line.startsWith("Binary files") ||
    line.startsWith("GIT binary patch") ||
    line.startsWith("\\ No newline")
  ) {
    return "meta"
  }
  if (line.startsWith("@@")) return "hunk"
  if (line.startsWith("+")) return "add"
  if (line.startsWith("-")) return "del"
  if (line.startsWith(" ")) return "context"
  return "plain"
}

function parseDiffOutput(output: string): { lines: DiffLine[]; added: number; removed: number; truncated: boolean } {
  const raw = output.split("\n")
  if (raw.length > 0 && raw[raw.length - 1] === "") raw.pop()
  const truncated = raw.length > MAX_DIFF_LINES
  const kept = truncated ? raw.slice(0, MAX_DIFF_LINES) : raw
  const lines: DiffLine[] = []
  let added = 0
  let removed = 0
  for (const text of raw) {
    const kind = classify(text)
    if (kind === "add") added++
    else if (kind === "del") removed++
    if (lines.length < MAX_DIFF_LINES) lines.push({ kind, text })
  }
  return { lines, added, removed, truncated }
}

function isBinaryBuffer(buffer: Uint8Array): boolean {
  const limit = Math.min(buffer.length, 8192)
  for (let i = 0; i < limit; i++) {
    if (buffer[i] === 0) return true
  }
  return false
}

async function loadUntrackedDiff(repoAbs: string, file: ChangedFile): Promise<FileDiff> {
  const full = `${repoAbs}/${file.path}`
  try {
    const info = await stat(full)
    if (!info.isFile()) {
      return {
        file,
        lines: [{ kind: "meta", text: "(不是普通文件，无法预览)" }],
        added: 0,
        removed: 0,
        binary: false,
        truncated: false,
      }
    }
    if (info.size > MAX_UNTRACKED_BYTES) {
      return {
        file,
        lines: [
          { kind: "meta", text: `未跟踪文件过大（${(info.size / 1024).toFixed(0)} KB），已省略预览` },
        ],
        added: 0,
        removed: 0,
        binary: false,
        truncated: true,
      }
    }
    const buffer = await readFile(full)
    if (isBinaryBuffer(buffer)) {
      return {
        file,
        lines: [{ kind: "meta", text: "Binary file（二进制文件，无法预览）" }],
        added: 0,
        removed: 0,
        binary: true,
        truncated: false,
      }
    }
    const text = buffer.toString("utf8")
    const raw = text.split("\n")
    if (raw.length > 0 && raw[raw.length - 1] === "") raw.pop()
    const truncated = raw.length > MAX_DIFF_LINES
    const kept = truncated ? raw.slice(0, MAX_DIFF_LINES) : raw
    const lines: DiffLine[] = [
      { kind: "meta", text: `diff --git a/${file.path} b/${file.path}` },
      { kind: "meta", text: "new file mode 100644" },
      { kind: "meta", text: "--- /dev/null" },
      { kind: "meta", text: `+++ b/${file.path}` },
    ]
    for (const line of kept) lines.push({ kind: "add", text: `+${line}` })
    return { file, lines, added: kept.length, removed: 0, binary: false, truncated }
  } catch (err) {
    return {
      file,
      lines: [],
      added: 0,
      removed: 0,
      binary: false,
      truncated: false,
      error: err instanceof Error ? err.message : String(err),
    }
  }
}

export async function loadFileDiff(repoAbs: string, file: ChangedFile): Promise<FileDiff> {
  if (file.xy === "??") return loadUntrackedDiff(repoAbs, file)

  let res = await git(repoAbs, ["diff", "--no-color", "--no-ext-diff", "HEAD", "--", file.path], 20_000)
  let output = ""
  if (res.ok) {
    output = res.stdout
  } else {
    const [unstaged, staged] = await Promise.all([
      git(repoAbs, ["diff", "--no-color", "--no-ext-diff", "--", file.path], 20_000),
      git(repoAbs, ["diff", "--cached", "--no-color", "--no-ext-diff", "--", file.path], 20_000),
    ])
    if (!unstaged.ok && !staged.ok) {
      const reason = res.stderr.trim() || unstaged.stderr.trim() || "git diff 失败"
      return {
        file,
        lines: [],
        added: 0,
        removed: 0,
        binary: false,
        truncated: false,
        error: reason,
      }
    }
    output = [staged.stdout, unstaged.stdout].filter((part) => part.trim().length > 0).join("\n")
  }

  if (!output.trim()) {
    return {
      file,
      lines: [{ kind: "meta", text: "(没有可显示的差异文本，可能仅涉及模式/重命名等元数据变更)" }],
      added: 0,
      removed: 0,
      binary: false,
      truncated: false,
    }
  }

  const parsed = parseDiffOutput(output)
  const binary = parsed.lines.some((line) => line.text.startsWith("Binary files") || line.text.startsWith("GIT binary patch"))
  return {
    file,
    lines: parsed.lines,
    added: parsed.added,
    removed: parsed.removed,
    binary,
    truncated: parsed.truncated,
  }
}
