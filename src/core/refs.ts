import { git } from "./git"

export interface BranchInfo {
  name: string
  current: boolean
  upstream: string
  date: string
}

export interface CommitInfo {
  hash: string
  short: string
  subject: string
  author: string
  date: string
}

export async function listBranches(repoAbs: string): Promise<{ branches: BranchInfo[]; error?: string }> {
  const res = await git(
    repoAbs,
    [
      "for-each-ref",
      "--sort=-committerdate",
      "--format=%(refname:short)%09%(HEAD)%09%(upstream:short)%09%(committerdate:relative)",
      "refs/heads",
    ],
    15_000,
  )
  if (!res.ok) return { branches: [], error: res.stderr.trim() || "读取分支失败" }
  const branches: BranchInfo[] = []
  for (const line of res.stdout.split("\n")) {
    if (!line.trim()) continue
    const [name, head, upstream, date] = line.split("\t")
    if (!name) continue
    branches.push({ name, current: head === "*", upstream: upstream ?? "", date: date ?? "" })
  }
  branches.sort((a, b) => Number(b.current) - Number(a.current))
  return { branches }
}

export async function listCommits(
  repoAbs: string,
  skip = 0,
  limit = 10,
): Promise<{ commits: CommitInfo[]; hasMore: boolean; error?: string }> {
  const res = await git(
    repoAbs,
    ["log", `--skip=${skip}`, `-n${limit + 1}`, "--format=%H%x1f%h%x1f%s%x1f%an%x1f%ar"],
    15_000,
  )
  if (!res.ok) return { commits: [], hasMore: false, error: res.stderr.trim() || "读取提交失败" }
  const lines = res.stdout.split("\n").filter(Boolean)
  const hasMore = lines.length > limit
  const commits: CommitInfo[] = []
  for (const line of lines.slice(0, limit)) {
    const [hash, short, subject, author, date] = line.split("\x1f")
    if (!hash) continue
    commits.push({
      hash,
      short: short || hash.slice(0, 8),
      subject: subject ?? "",
      author: author ?? "",
      date: date ?? "",
    })
  }
  return { commits, hasMore }
}
