export interface ChangedFile {
  xy: string
  path: string
}

export interface RepoInfo {
  absPath: string
  path: string
  name: string
  group: string
  branch: string
  head: string
  upstream: string
  ahead: number
  behind: number
  staged: number
  unstaged: number
  untracked: number
  dirty: boolean
  changes: ChangedFile[]
  lastCommit: string
  lastCommitAuthor: string
  lastCommitDate: string
  lastCommitTs: number
  remote: string
  remoteLoaded: boolean
  error?: string
}

export type SortField = "path" | "status" | "changes" | "behind" | "ahead" | "recent"

export interface SortState {
  field: SortField
  desc: boolean
}

export type ListRow =
  | {
      kind: "dir"
      key: string
      dir: string
      label: string
      depth: number
      collapsed: boolean
      repos: RepoInfo[]
    }
  | { kind: "repo"; key: string; repo: RepoInfo; depth: number }

export type BatchActionId =
  | "fetch"
  | "pull"
  | "push"
  | "status"
  | "log"
  | "stash"
  | "stash-pop"
  | "add-all"
  | "unstage-all"
  | "commit"
  | "discard"
  | "checkout"
  | "branch"
  | "reset-hard"
  | "clean"
  | "stage-file"
  | "unstage-file"
  | "discard-file"
  | "clean-file"

export interface BatchResult {
  repo: RepoInfo
  action: BatchActionId
  ok: boolean
  skipped?: boolean
  output: string
  durationMs: number
}

export interface LoadProgress {
  done: number
  total: number
}

export type DiffLineKind = "add" | "del" | "hunk" | "meta" | "context" | "plain"

export interface DiffLine {
  kind: DiffLineKind
  text: string
}

export interface FileDiff {
  file: ChangedFile
  lines: DiffLine[]
  added: number
  removed: number
  binary: boolean
  truncated: boolean
  error?: string
}
