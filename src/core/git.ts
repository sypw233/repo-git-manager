import type { ChangedFile, RepoInfo } from "../types"

export interface GitResult {
  ok: boolean
  code: number
  stdout: string
  stderr: string
  timedOut: boolean
}

export interface StatusData {
  branch: string
  head: string
  upstream: string
  ahead: number
  behind: number
  staged: number
  unstaged: number
  untracked: number
  changes: ChangedFile[]
}

const MAX_CHANGES = 200

const STRIPPED_GIT_ENV = new Set([
  "GIT_DIR",
  "GIT_WORK_TREE",
  "GIT_INDEX_FILE",
  "GIT_COMMON_DIR",
  "GIT_OBJECT_DIRECTORY",
  "GIT_ALTERNATE_OBJECT_DIRECTORIES",
  "GIT_PREFIX",
  "GIT_NAMESPACE",
])

const GIT_ENV: Record<string, string | undefined> = (() => {
  const env: Record<string, string | undefined> = {}
  for (const [key, value] of Object.entries(process.env)) {
    if (!STRIPPED_GIT_ENV.has(key)) env[key] = value
  }
  env.GIT_TERMINAL_PROMPT = "0"
  env.GIT_OPTIONAL_LOCKS = "0"
  env.LC_ALL = "C"
  return env
})()

const activeProcs = new Set<ReturnType<typeof Bun.spawn>>()

export function killActiveGitProcesses(): void {
  for (const proc of activeProcs) {
    try {
      proc.kill("SIGKILL")
    } catch {}
  }
  activeProcs.clear()
}

export async function git(cwd: string, args: string[], timeoutMs = 15_000): Promise<GitResult> {
  let proc: ReturnType<typeof Bun.spawn>
  try {
    proc = Bun.spawn(["git", "-C", cwd, ...args], {
      stdout: "pipe",
      stderr: "pipe",
      stdin: "ignore",
      env: GIT_ENV,
    })
  } catch (err) {
    return { ok: false, code: -1, stdout: "", stderr: String(err), timedOut: false }
  }
  activeProcs.add(proc)

  const stdoutPromise = new Response(proc.stdout as ReadableStream<Uint8Array>).text()
  const stderrPromise = new Response(proc.stderr as ReadableStream<Uint8Array>).text()
  let timedOut = false
  let killTimer: ReturnType<typeof setTimeout> | undefined
  const timer = setTimeout(() => {
    timedOut = true
    try {
      proc.kill()
    } catch {}
    killTimer = setTimeout(() => {
      try {
        proc.kill("SIGKILL")
      } catch {}
    }, 1500)
  }, timeoutMs)

  const code = await proc.exited
  activeProcs.delete(proc)
  clearTimeout(timer)
  if (killTimer) clearTimeout(killTimer)
  const [stdout, stderr] = await Promise.all([stdoutPromise, stderrPromise])
  return { ok: !timedOut && code === 0, code, stdout, stderr, timedOut }
}

export function parseStatusV2(output: string): StatusData {
  let branch = "(detached)"
  let head = ""
  let upstream = ""
  let ahead = 0
  let behind = 0
  let staged = 0
  let unstaged = 0
  let untracked = 0
  const changes: ChangedFile[] = []

  const records = output.includes("\0") ? output.split("\0") : output.split("\n")
  for (let i = 0; i < records.length; i++) {
    const line = records[i]
    if (!line) continue

    if (line.startsWith("# ")) {
      const rest = line.slice(2)
      if (rest.startsWith("branch.oid ")) {
        const oid = rest.slice("branch.oid ".length).trim()
        head = oid === "(initial)" ? "" : oid.slice(0, 8)
      } else if (rest.startsWith("branch.head ")) {
        branch = rest.slice("branch.head ".length).trim()
      } else if (rest.startsWith("branch.upstream ")) {
        upstream = rest.slice("branch.upstream ".length).trim()
      } else if (rest.startsWith("branch.ab ")) {
        const match = rest.match(/\+(\d+)\s+-(\d+)/)
        if (match) {
          ahead = Number(match[1])
          behind = Number(match[2])
        }
      }
      continue
    }

    const type = line[0]
    if (type === "?") {
      untracked++
      if (changes.length < MAX_CHANGES) changes.push({ xy: "??", path: line.slice(2) })
      continue
    }

    const parts = line.split(" ")
    if (type === "1" || type === "2") {
      const xy = parts[1] ?? ".."
      if (xy[0] !== ".") staged++
      if (xy[1] !== ".") unstaged++
      if (changes.length < MAX_CHANGES) {
        const start = type === "2" ? 9 : 8
        const path = parts.slice(start).join(" ")
        changes.push({ xy, path })
      }
      if (type === "2" && output.includes("\0")) i++ // 跳过 rename 的原始路径记录
    } else if (type === "u") {
      const xy = parts[1] ?? "UU"
      staged++
      unstaged++
      if (changes.length < MAX_CHANGES) changes.push({ xy, path: parts.slice(10).join(" ") })
    }
  }

  return { branch, head, upstream, ahead, behind, staged, unstaged, untracked, changes }
}

export function relPath(rootAbs: string, absPath: string): string {
  return absPath === rootAbs ? "." : absPath.slice(rootAbs.length + 1)
}

export function groupOf(rel: string): string {
  if (rel === "." || rel === "") return "<root>"
  const parts = rel.split("/")
  if (parts.length <= 1) return "<root>"
  return parts.slice(0, Math.min(2, parts.length - 1)).join("/")
}

export async function readRepoStatus(rootAbs: string, absPath: string): Promise<RepoInfo> {
  const rel = relPath(rootAbs, absPath)
  const name = absPath.slice(absPath.lastIndexOf("/") + 1) || absPath
  const base = { absPath, path: rel, name, group: groupOf(rel), remote: "", remoteLoaded: false }

  const [statusRes, logRes] = await Promise.all([
    git(absPath, ["status", "--porcelain=v2", "--branch", "--untracked-files=normal", "-z"]),
    git(absPath, ["log", "-1", "--pretty=format:%h%x1f%an%x1f%ar%x1f%at%x1f%s"]),
  ])

  if (!statusRes.ok) {
    const reason = statusRes.stderr.trim() || (statusRes.timedOut ? "git status 超时" : "git status 失败")
    return {
      ...base,
      branch: "(error)",
      head: "",
      upstream: "",
      ahead: 0,
      behind: 0,
      staged: 0,
      unstaged: 0,
      untracked: 0,
      dirty: false,
      changes: [],
      lastCommit: "",
      lastCommitAuthor: "",
      lastCommitDate: "",
      lastCommitTs: 0,
      error: reason,
    }
  }

  const status = parseStatusV2(statusRes.stdout)
  let lastCommit = ""
  let lastCommitAuthor = ""
  let lastCommitDate = ""
  let lastCommitTs = 0
  if (logRes.ok && logRes.stdout) {
    const [hash, author, date, ts, subject] = logRes.stdout.split("\x1f")
    lastCommit = `${hash ?? ""} ${subject ?? ""}`.trim()
    lastCommitAuthor = author ?? ""
    lastCommitDate = date ?? ""
    lastCommitTs = Number(ts) || 0
  }

  return {
    ...base,
    ...status,
    dirty: status.staged + status.unstaged + status.untracked > 0,
    lastCommit,
    lastCommitAuthor,
    lastCommitDate,
    lastCommitTs,
  }
}

export async function loadRemote(repo: RepoInfo): Promise<void> {
  const res = await git(repo.absPath, ["remote", "-v"], 10_000)
  if (!res.ok) {
    repo.remote = "(无法读取 remote)"
    repo.remoteLoaded = true
    return
  }
  const seen = new Map<string, string>()
  for (const line of res.stdout.split("\n")) {
    const match = line.match(/^(\S+)\t(.+)\s+\(fetch\)$/)
    if (match && !seen.has(match[1]!)) seen.set(match[1]!, match[2]!)
  }
  repo.remote = [...seen.entries()].map(([name, url]) => `${name} → ${url}`).join("; ") || "(无 remote)"
  repo.remoteLoaded = true
}
