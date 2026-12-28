import type { ListRow, LoadProgress, RepoInfo, SortField, SortState } from "../types"
import { loadRepos, type DiscoverOptions } from "./discover"
import { loadRemote, readRepoStatus } from "./git"
import { mapPool } from "./pool"

export interface StoreStats {
  total: number
  dirty: number
  selected: number
  shown: number
}

export const SORT_MODES: { field: SortField; label: string; desc: boolean }[] = [
  { field: "path", label: "路径", desc: false },
  { field: "status", label: "状态", desc: true },
  { field: "changes", label: "改动数", desc: true },
  { field: "behind", label: "落后", desc: true },
  { field: "ahead", label: "领先", desc: true },
  { field: "recent", label: "最近提交", desc: true },
]

export function sortLabel(state: SortState): string {
  const mode = SORT_MODES.find((item) => item.field === state.field)
  return `${mode?.label ?? state.field}${state.desc ? "↓" : "↑"}`
}

interface DirNode {
  dirs: Map<string, DirNode>
  repos: RepoInfo[]
}

function changeTotal(repo: RepoInfo): number {
  return repo.staged + repo.unstaged + repo.untracked
}

function isDirtyRepo(repo: RepoInfo): boolean {
  return repo.dirty || Boolean(repo.error)
}

function compareRepos(field: SortField, desc: boolean) {
  const dir = desc ? -1 : 1
  if (field === "path") {
    return (a: RepoInfo, b: RepoInfo) => dir * a.path.localeCompare(b.path)
  }
  if (field === "status") {
    return (a: RepoInfo, b: RepoInfo) => {
      const da = isDirtyRepo(a) ? 1 : 0
      const db = isDirtyRepo(b) ? 1 : 0
      if (da !== db) return dir * (da - db)
      const ca = changeTotal(a)
      const cb = changeTotal(b)
      if (ca !== cb) return dir * (ca - cb)
      return a.path.localeCompare(b.path)
    }
  }
  if (field === "changes") {
    return (a: RepoInfo, b: RepoInfo) => {
      const c = changeTotal(a) - changeTotal(b)
      if (c !== 0) return dir * c
      return a.path.localeCompare(b.path)
    }
  }
  if (field === "behind") {
    return (a: RepoInfo, b: RepoInfo) => {
      if (a.behind !== b.behind) return dir * (a.behind - b.behind)
      if (a.ahead !== b.ahead) return dir * (a.ahead - b.ahead)
      return a.path.localeCompare(b.path)
    }
  }
  if (field === "ahead") {
    return (a: RepoInfo, b: RepoInfo) => {
      if (a.ahead !== b.ahead) return dir * (a.ahead - b.ahead)
      if (a.behind !== b.behind) return dir * (a.behind - b.behind)
      return a.path.localeCompare(b.path)
    }
  }
  return (a: RepoInfo, b: RepoInfo) => {
    if (a.lastCommitTs !== b.lastCommitTs) return dir * (a.lastCommitTs - b.lastCommitTs)
    return a.path.localeCompare(b.path)
  }
}

function dirMetric(field: SortField, repos: RepoInfo[]): number {
  if (field === "status") return repos.filter(isDirtyRepo).length
  if (field === "changes") return repos.reduce((sum, repo) => sum + changeTotal(repo), 0)
  if (field === "behind") return repos.reduce((max, repo) => Math.max(max, repo.behind), 0)
  if (field === "ahead") return repos.reduce((max, repo) => Math.max(max, repo.ahead), 0)
  if (field === "recent") return repos.reduce((max, repo) => Math.max(max, repo.lastCommitTs), 0)
  return 0
}

function collectDirPaths(repos: RepoInfo[]): Set<string> {
  const dirs = new Set<string>()
  for (const repo of repos) {
    const parts = repo.path.split("/")
    for (let i = 1; i < parts.length; i++) {
      dirs.add(parts.slice(0, i).join("/"))
    }
  }
  return dirs
}

export class RepoStore {
  readonly root: string
  private opts: DiscoverOptions
  repos: RepoInfo[] = []
  filter = ""
  dirScope: string | null = null
  selection = new Set<string>()
  sort: SortState = { field: "path", desc: false }
  dirtyOnly = false
  private collapsed = new Set<string>()
  private pendingRemote = new Map<string, Promise<void>>()

  constructor(root: string, opts: DiscoverOptions = {}) {
    this.root = root
    this.opts = opts
  }

  async load(concurrency = 24, onProgress?: (progress: LoadProgress) => void): Promise<number> {
    const start = Date.now()
    const repos = await loadRepos(this.root, this.opts, concurrency, onProgress)
    this.repos = repos
    const existing = new Set(repos.map((repo) => repo.absPath))
    for (const key of [...this.selection]) {
      if (!existing.has(key)) this.selection.delete(key)
    }
    const validDirs = collectDirPaths(repos)
    for (const dir of [...this.collapsed]) {
      if (!validDirs.has(dir)) this.collapsed.delete(dir)
    }
    return Date.now() - start
  }

  async refresh(targets: RepoInfo[], onProgress?: (done: number, total: number) => void): Promise<void> {
    let lastTick = 0
    await mapPool(
      targets,
      24,
      async (repo) => {
        const fresh = await readRepoStatus(this.root, repo.absPath)
        fresh.remote = repo.remote
        fresh.remoteLoaded = repo.remoteLoaded
        Object.assign(repo, fresh)
      },
      (done, total) => {
        const now = Date.now()
        if (done === total || now - lastTick > 50) {
          lastTick = now
          onProgress?.(done, total)
        }
      },
    )
  }

  async ensureRemote(repo: RepoInfo): Promise<void> {
    if (repo.remoteLoaded) return
    const pending = this.pendingRemote.get(repo.absPath)
    if (pending) return pending
    const task = loadRemote(repo)
      .catch(() => {
        repo.remote = "(无法读取 remote)"
        repo.remoteLoaded = true
      })
      .finally(() => {
        this.pendingRemote.delete(repo.absPath)
      })
    this.pendingRemote.set(repo.absPath, task)
    await task
  }

  setFilter(query: string): void {
    this.filter = query.trim().toLowerCase()
  }

  get hasFilter(): boolean {
    return this.filter.length > 0
  }

  get filterActive(): boolean {
    return this.hasFilter || this.dirtyOnly || this.dirScope !== null
  }

  setDirScope(dir: string | null): void {
    this.dirScope = dir
  }

  cycleSort(): SortState {
    const index = SORT_MODES.findIndex((item) => item.field === this.sort.field)
    const next = SORT_MODES[(index + 1) % SORT_MODES.length]!
    this.sort = { field: next.field, desc: next.desc }
    return this.sort
  }

  setSort(field: SortField, desc?: boolean): SortState {
    if (desc !== undefined) {
      this.sort = { field, desc }
      return this.sort
    }
    if (field === this.sort.field) return this.sort
    const mode = SORT_MODES.find((item) => item.field === field)
    this.sort = { field, desc: mode?.desc ?? false }
    return this.sort
  }

  toggleDirtyOnly(): boolean {
    this.dirtyOnly = !this.dirtyOnly
    return this.dirtyOnly
  }

  get totalDirs(): number {
    return collectDirPaths(this.repos).size
  }

  toggleSortDir(): SortState {
    this.sort = { field: this.sort.field, desc: !this.sort.desc }
    return this.sort
  }

  isCollapsed(dir: string): boolean {
    if (this.filterActive) return false
    return this.collapsed.has(dir)
  }

  toggleCollapse(dir: string): boolean {
    if (this.filterActive) return false
    if (this.collapsed.has(dir)) {
      this.collapsed.delete(dir)
      return false
    }
    this.collapsed.add(dir)
    return true
  }

  collapseAll(): void {
    if (this.filterActive) return
    this.collapsed = collectDirPaths(this.repos)
  }

  expandAll(): void {
    this.collapsed.clear()
  }

  get collapsedCount(): number {
    return this.filterActive ? 0 : this.collapsed.size
  }

  parentDirOfPath(relPath: string): string | undefined {
    const idx = relPath.lastIndexOf("/")
    if (idx <= 0) return undefined
    return relPath.slice(0, idx)
  }

  visibleRepos(): RepoInfo[] {
    const tokens = this.filter.split(/\s+/).filter(Boolean)
    let base = this.repos
    if (this.dirtyOnly) base = base.filter((repo) => isDirtyRepo(repo))
    if (this.dirScope !== null) {
      const scope = this.dirScope
      base = base.filter((repo) => repo.path === scope || repo.path.startsWith(`${scope}/`))
    }
    if (tokens.length === 0) return base
    const testSpecial = (token: string, repo: RepoInfo): boolean | null => {
      switch (token) {
        case "@dirty":
          return isDirtyRepo(repo)
        case "@clean":
          return !isDirtyRepo(repo)
        case "@ahead":
          return repo.ahead > 0
        case "@behind":
          return repo.behind > 0
        case "@error":
          return Boolean(repo.error)
        case "@staged":
          return repo.staged > 0
        case "@unstaged":
          return repo.unstaged > 0
        case "@untracked":
          return repo.untracked > 0
        case "@selected":
          return this.selection.has(repo.absPath)
        default:
          return null
      }
    }
    return base.filter((repo) => {
      const haystack =
        `${repo.path} ${repo.name} ${repo.branch} ${repo.group} ${repo.upstream} ${repo.lastCommit}`.toLowerCase()
      for (const token of tokens) {
        if (token.length > 1 && token.startsWith("-")) {
          if (haystack.includes(token.slice(1))) return false
          continue
        }
        if (token.startsWith("@")) {
          const special = testSpecial(token, repo)
          if (special !== null) {
            if (!special) return false
            continue
          }
        }
        if (!haystack.includes(token)) return false
      }
      return true
    })
  }

  buildRows(): ListRow[] {
    const visible = this.visibleRepos()
    const filterActive = this.filterActive
    const root: DirNode = { dirs: new Map(), repos: [] }

    for (const repo of visible) {
      const parts = repo.path.split("/")
      let node = root
      for (let i = 0; i < parts.length - 1; i++) {
        const name = parts[i]!
        let child = node.dirs.get(name)
        if (!child) {
          child = { dirs: new Map(), repos: [] }
          node.dirs.set(name, child)
        }
        node = child
      }
      node.repos.push(repo)
    }

    const repoCompare = compareRepos(this.sort.field, this.sort.desc)
    const dirCompare = (a: [string, RepoInfo[]], b: [string, RepoInfo[]]): number => {
      if (this.sort.field !== "path") {
        const diff = dirMetric(this.sort.field, b[1]) - dirMetric(this.sort.field, a[1])
        if (diff !== 0) return this.sort.desc ? diff : -diff
      }
      return a[0].localeCompare(b[0])
    }

    const rows: ListRow[] = []
    const emit = (node: DirNode, parentPath: string, depth: number): void => {
      const children: [string, RepoInfo[]][] = []
      for (const [name, child] of node.dirs) {
        const repos: RepoInfo[] = []
        const gather = (n: DirNode): void => {
          for (const repo of n.repos) repos.push(repo)
          for (const sub of n.dirs.values()) gather(sub)
        }
        gather(child)
        children.push([name, repos])
      }
      children.sort(dirCompare)

      for (const [name, repos] of children) {
        const dir = parentPath ? `${parentPath}/${name}` : name
        const collapsed = !filterActive && this.collapsed.has(dir)
        rows.push({ kind: "dir", key: `dir:${dir}`, dir, label: name, depth, collapsed, repos })
        if (!collapsed) {
          const child = node.dirs.get(name)!
          emit(child, dir, depth + 1)
        }
      }

      const repos = [...node.repos].sort(repoCompare)
      for (const repo of repos) {
        rows.push({ kind: "repo", key: `repo:${repo.absPath}`, repo, depth })
      }
    }

    emit(root, "", 0)
    return rows
  }

  fallbackKeyFor(row: ListRow | undefined, rows: ListRow[]): string | undefined {
    if (!row) return undefined
    const keys = new Set(rows.map((r) => r.key))
    const path = row.kind === "dir" ? row.dir : row.repo.path
    const parts = path.split("/")
    const candidates: string[] = []
    if (row.kind === "dir") candidates.push(`dir:${path}`)
    for (let i = parts.length; i >= 1; i--) {
      const prefix = parts.slice(0, i).join("/")
      const key = `dir:${prefix}`
      if (!candidates.includes(key)) candidates.push(key)
    }
    for (const key of candidates) {
      if (keys.has(key)) return key
    }
    return undefined
  }

  isSelected(repo: RepoInfo): boolean {
    return this.selection.has(repo.absPath)
  }

  toggleSelect(absPath: string): void {
    if (this.selection.has(absPath)) this.selection.delete(absPath)
    else this.selection.add(absPath)
  }

  toggleGroup(repos: RepoInfo[]): void {
    const all = repos.length > 0 && repos.every((repo) => this.selection.has(repo.absPath))
    for (const repo of repos) {
      if (all) this.selection.delete(repo.absPath)
      else this.selection.add(repo.absPath)
    }
  }

  selectAll(): void {
    for (const repo of this.visibleRepos()) this.selection.add(repo.absPath)
  }

  clearSelection(): void {
    this.selection.clear()
  }

  targetsFor(row: ListRow | undefined): RepoInfo[] {
    if (this.selection.size > 0) {
      return this.repos.filter((repo) => this.selection.has(repo.absPath))
    }
    if (!row) return []
    return row.kind === "repo" ? [row.repo] : row.repos
  }

  stats(shown: number): StoreStats {
    let dirty = 0
    for (const repo of this.repos) {
      if (isDirtyRepo(repo)) dirty++
    }
    return { total: this.repos.length, dirty, selected: this.selection.size, shown }
  }
}
