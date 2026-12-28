import { access, readdir, realpath, stat } from "node:fs/promises"
import type { LoadProgress, RepoInfo } from "../types"
import { readRepoStatus } from "./git"
import { mapPool } from "./pool"

const SKIP_DIRS = new Set([
  ".repo",
  "node_modules",
  "out",
  ".git",
  ".sisyphus",
  ".agents",
  ".codex",
  ".qoder",
  "ccache",
  ".gradle",
  ".idea",
  "__pycache__",
])

export interface DiscoverOptions {
  maxDepth?: number
  nestedDepth?: number
  followSymlinks?: boolean
  ignore?: Set<string>
}

async function isValidGitMarker(dir: string): Promise<boolean> {
  try {
    const info = await stat(`${dir}/.git`)
    if (info.isFile()) return true
    if (!info.isDirectory()) return false
    await access(`${dir}/.git/HEAD`)
    return true
  } catch {
    return false
  }
}

export async function discoverRepos(rootAbs: string, opts: DiscoverOptions = {}): Promise<string[]> {
  const maxDepth = opts.maxDepth ?? 12
  const nestedDepth = opts.nestedDepth ?? 2
  const followSymlinks = opts.followSymlinks ?? true
  const ignore = opts.ignore ?? new Set<string>()
  const found: string[] = []
  const visited = new Set<string>()

  const walk = async (dir: string, depth: number, limit: number): Promise<void> => {
    if (depth > limit) return
    let real: string
    try {
      real = await realpath(dir)
    } catch {
      return
    }
    if (visited.has(real)) return
    visited.add(real)

    let entries
    try {
      entries = await readdir(dir, { withFileTypes: true })
    } catch {
      return
    }

    if (entries.some((entry) => entry.name === ".git") && (await isValidGitMarker(dir))) {
      found.push(dir)
      limit = Math.min(limit, depth + nestedDepth)
    }

    const symlinkDirs: string[] = []
    for (const entry of entries) {
      const name = entry.name
      if (name === ".git" || SKIP_DIRS.has(name) || ignore.has(name)) continue
      const full = `${dir}/${name}`
      if (entry.isDirectory()) {
        await walk(full, depth + 1, limit)
      } else if (entry.isSymbolicLink() && followSymlinks) {
        symlinkDirs.push(full)
      }
    }
    for (const full of symlinkDirs) {
      try {
        if ((await stat(full)).isDirectory()) await walk(full, depth + 1, limit)
      } catch {}
    }
  }

  await walk(rootAbs, 0, maxDepth)
  found.sort()
  return found
}

export async function loadRepos(
  rootAbs: string,
  opts: DiscoverOptions = {},
  concurrency = 24,
  onProgress?: (progress: LoadProgress) => void,
): Promise<RepoInfo[]> {
  const paths = await discoverRepos(rootAbs, opts)
  const results: RepoInfo[] = new Array(paths.length)
  let lastTick = 0

  await mapPool(
    paths,
    concurrency,
    async (abs, index) => {
      results[index] = await readRepoStatus(rootAbs, abs)
    },
    (done, total) => {
      const now = Date.now()
      if (done === total || now - lastTick > 50) {
        lastTick = now
        onProgress?.({ done, total })
      }
    },
  )

  return results
}
