import type { BatchActionId, BatchResult, RepoInfo } from "../types"
import { git } from "./git"
import { mapPool } from "./pool"

export interface PromptSpec {
  label: string
  placeholder: string
  validate?: (arg: string) => string | null
}

export function validateBranchName(name: string): string | null {
  const value = name.trim()
  if (!value) return "分支名不能为空"
  if (value.startsWith("-")) return "分支名不能以 - 开头"
  if (value === "@" || value === "HEAD") return "非法分支名"
  if (/[\s~^:?*[\\\x00-\x1f\x7f]/.test(value)) return "分支名包含非法字符"
  if (value.includes("..") || value.includes("@{") || value.includes("//")) return "分支名格式非法"
  if (value.startsWith("/") || value.endsWith("/") || value.endsWith(".")) return "分支名格式非法"
  if (value.split("/").some((seg) => seg.startsWith(".") || seg.endsWith(".lock"))) return "分支名格式非法"
  return null
}

export function validateResetRef(arg: string): string | null {
  const value = arg.trim()
  if (!value) return null
  if (value.startsWith("-")) return "ref 不能以 - 开头"
  if (/[\s\x00-\x1f\x7f]/.test(value)) return "ref 不能包含空白或控制字符"
  return null
}

export function validateActionArg(actionId: string, arg: string): string | null {
  if (actionId === "checkout" || actionId === "branch") return validateBranchName(arg)
  if (actionId === "reset-hard") return validateResetRef(arg)
  return null
}

export interface ActionDef {
  id: BatchActionId
  key: string
  title: string
  description: string
  args: (arg: string) => string[]
  /** 多步命令：任一步失败即停止，用于 commit（先 add -A 再 commit） */
  steps?: (arg: string) => string[][]
  prompt?: PromptSpec
  destructive?: boolean
  timeoutMs: number
  concurrency: number
}

export const ACTIONS: ActionDef[] = [
  {
    id: "fetch",
    key: "f",
    title: "fetch",
    description: "git fetch --all --prune",
    args: () => ["fetch", "--all", "--prune"],
    timeoutMs: 120_000,
    concurrency: 6,
  },
  {
    id: "pull",
    key: "p",
    title: "pull",
    description: "git pull --ff-only",
    args: () => ["pull", "--ff-only"],
    timeoutMs: 120_000,
    concurrency: 6,
  },
  {
    id: "push",
    key: "P",
    title: "push",
    description: "git push",
    args: () => ["push"],
    timeoutMs: 120_000,
    concurrency: 4,
  },
  {
    id: "status",
    key: "s",
    title: "status",
    description: "git status -sb",
    args: () => ["status", "-sb"],
    timeoutMs: 15_000,
    concurrency: 12,
  },
  {
    id: "log",
    key: "l",
    title: "log",
    description: "git log -5 --oneline",
    args: () => ["log", "-5", "--oneline"],
    timeoutMs: 15_000,
    concurrency: 12,
  },
  {
    id: "stash",
    key: "t",
    title: "stash",
    description: "git stash push -u",
    args: () => ["stash", "push", "-u", "-m", "repo-git-manager"],
    timeoutMs: 30_000,
    concurrency: 6,
  },
  {
    id: "stash-pop",
    key: "o",
    title: "stash pop",
    description: "git stash pop",
    args: () => ["stash", "pop"],
    timeoutMs: 30_000,
    concurrency: 6,
  },
  {
    id: "add-all",
    key: "A",
    title: "add -A",
    description: "git add -A（暂存全部改动）",
    args: () => ["add", "-A"],
    timeoutMs: 30_000,
    concurrency: 12,
  },
  {
    id: "unstage-all",
    key: "U",
    title: "unstage",
    description: "git reset -q（取消全部暂存）",
    args: () => ["reset", "-q"],
    timeoutMs: 30_000,
    concurrency: 12,
  },
  {
    id: "commit",
    key: "m",
    title: "commit",
    description: "git add -A && git commit -m <msg>（提交全部改动）",
    args: (arg) => ["commit", "-m", arg],
    steps: (arg) => [
      ["add", "-A"],
      ["commit", "-m", arg],
    ],
    prompt: { label: "提交信息", placeholder: "commit message" },
    timeoutMs: 30_000,
    concurrency: 4,
  },
  {
    id: "discard",
    key: "x",
    title: "discard",
    description: "git checkout -- .（放弃未暂存改动）",
    args: () => ["checkout", "--", "."],
    destructive: true,
    timeoutMs: 30_000,
    concurrency: 6,
  },
  {
    id: "checkout",
    key: "c",
    title: "checkout",
    description: "git checkout <branch>",
    args: (arg) => ["checkout", arg],
    prompt: { label: "切换到分支", placeholder: "branch name", validate: validateBranchName },
    timeoutMs: 30_000,
    concurrency: 6,
  },
  {
    id: "branch",
    key: "b",
    title: "branch",
    description: "git checkout -b <name>",
    args: (arg) => ["checkout", "-b", arg],
    prompt: { label: "新建分支名", placeholder: "new branch name", validate: validateBranchName },
    timeoutMs: 30_000,
    concurrency: 6,
  },
  {
    id: "reset-hard",
    key: "r",
    title: "reset --hard",
    description: "git reset --hard <ref>（默认 HEAD）",
    args: (arg) => ["reset", "--hard", arg || "HEAD"],
    prompt: { label: "重置到 ref（留空 = HEAD）", placeholder: "HEAD 或 commit hash", validate: validateResetRef },
    destructive: true,
    timeoutMs: 30_000,
    concurrency: 6,
  },
  {
    id: "clean",
    key: "C",
    title: "clean -fd",
    description: "git clean -fd（删除未跟踪文件/目录）",
    args: () => ["clean", "-fd"],
    destructive: true,
    timeoutMs: 30_000,
    concurrency: 12,
  },
]

export const FILE_ACTIONS: ActionDef[] = [
  {
    id: "stage-file",
    key: "",
    title: "暂存文件",
    description: "git add -- <path>",
    args: (arg) => ["add", "--", arg],
    timeoutMs: 30_000,
    concurrency: 1,
  },
  {
    id: "unstage-file",
    key: "",
    title: "取消暂存文件",
    description: "git reset -q HEAD -- <path>",
    args: (arg) => ["reset", "-q", "HEAD", "--", arg],
    timeoutMs: 30_000,
    concurrency: 1,
  },
  {
    id: "discard-file",
    key: "",
    title: "放弃文件改动",
    description: "git checkout -- <path>（放弃该文件未暂存改动）",
    args: (arg) => ["checkout", "--", arg],
    destructive: true,
    timeoutMs: 30_000,
    concurrency: 1,
  },
  {
    id: "clean-file",
    key: "",
    title: "删除未跟踪文件",
    description: "git clean -fd -- <path>（删除未跟踪文件）",
    args: (arg) => ["clean", "-fd", "--", arg],
    destructive: true,
    timeoutMs: 30_000,
    concurrency: 1,
  },
]

export function findActionByKey(key: string): ActionDef | undefined {
  return ACTIONS.find((action) => action.key === key)
}

export function findFileAction(id: BatchActionId): ActionDef | undefined {
  return FILE_ACTIONS.find((action) => action.id === id)
}

export function actionSteps(action: ActionDef, arg: string): string[][] {
  return action.steps ? action.steps(arg) : [action.args(arg)]
}

function shellQuoteArg(arg: string): string {
  if (arg === "") return "''"
  if (/^[A-Za-z0-9_@%+=:,./-]+$/.test(arg)) return arg
  return `'${arg.replace(/'/g, `'\\''`)}'`
}

export function actionCommand(action: ActionDef, arg: string): string {
  return `git ${actionSteps(action, arg)
    .map((step) => step.map(shellQuoteArg).join(" "))
    .join(" && ")}`
}

export function hasRemote(repo: RepoInfo): boolean {
  if (!repo.remoteLoaded) return true
  return Boolean(repo.remote) && repo.remote !== "(无 remote)" && repo.remote !== "(无法读取 remote)"
}

/** 右键菜单与批量执行共用的前置条件判断；返回 null 表示可执行，否则返回禁用原因 */
export function unavailableReason(actionId: BatchActionId, repo: RepoInfo): string | null {
  if (actionId === "stage-file" || actionId === "unstage-file" || actionId === "discard-file" || actionId === "clean-file") {
    return null
  }
  if (repo.error) return "仓库读取失败"
  switch (actionId) {
    case "fetch":
      return hasRemote(repo) ? null : "无 remote"
    case "pull":
    case "push":
      if (!hasRemote(repo)) return "无 remote"
      if (repo.branch === "(detached)") return "detached HEAD"
      if (!repo.upstream) return "无 upstream"
      return null
    case "status":
      return null
    case "log":
      return repo.lastCommit ? null : "无提交"
    case "stash":
    case "add-all":
    case "commit":
      return repo.dirty ? null : "工作区干净"
    case "stash-pop":
      return null
    case "unstage-all":
      return repo.staged > 0 ? null : "无暂存改动"
    case "discard":
      return repo.unstaged > 0 ? null : "无未暂存改动"
    case "checkout":
    case "branch":
      return null
    case "reset-hard":
      return repo.lastCommit ? null : "无提交"
    case "clean":
      return repo.untracked > 0 ? null : "无未跟踪文件"
    default:
      return null
  }
}

export async function runBatch(
  targets: RepoInfo[],
  action: ActionDef,
  arg: string,
  onProgress?: (done: number, total: number) => void,
  skip?: (repo: RepoInfo) => string | null,
): Promise<BatchResult[]> {
  const results: BatchResult[] = new Array(targets.length)
  let lastTick = 0

  await mapPool(
    targets,
    action.concurrency,
    async (repo, index) => {
      const start = Date.now()
      const skipReason = skip?.(repo)
      if (skipReason) {
        results[index] = {
          repo,
          action: action.id,
          ok: false,
          skipped: true,
          output: `跳过：${skipReason}`,
          durationMs: 0,
        }
        return
      }
      const outputs: string[] = []
      let ok = true
      let timedOut = false
      const steps = actionSteps(action, arg)
      for (let stepIndex = 0; stepIndex < steps.length; stepIndex++) {
        const stepArgs = steps[stepIndex]!
        const res = await git(repo.absPath, stepArgs, action.timeoutMs)
        const text = [res.stdout.trim(), res.stderr.trim()].filter(Boolean).join("\n")
        if (text) outputs.push(text)
        if (!res.ok) {
          ok = false
          timedOut = res.timedOut
          if (stepIndex > 0) {
            const applied = steps
              .slice(0, stepIndex)
              .map((step) => `git ${step.map(shellQuoteArg).join(" ")}`)
              .join(" && ")
            outputs.push(
              action.id === "commit"
                ? "注意：add -A 已执行，改动已暂存但 commit 失败（可执行 unstage 取消暂存）"
                : `注意：前置步骤已执行（${applied}），改动已生效但后续步骤失败`,
            )
          }
          break
        }
      }
      const output = outputs.join("\n") || (timedOut ? "超时，已终止" : "(无输出)")
      results[index] = { repo, action: action.id, ok, output, durationMs: Date.now() - start }
    },
    (done, total) => {
      const now = Date.now()
      if (done === total || now - lastTick > 50) {
        lastTick = now
        onProgress?.(done, total)
      }
    },
  )

  return results
}
