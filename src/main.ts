#!/usr/bin/env bun
import { existsSync, statSync } from "node:fs"
import { homedir } from "node:os"
import { resolve } from "node:path"
import { createCliRenderer } from "@opentui/core"
import { App } from "./app"
import type { DiscoverOptions } from "./core/discover"
import { THEME } from "./ui/theme"

const VERSION = "0.7.0"

export interface CliOptions {
  root: string
  opts: DiscoverOptions
  help: boolean
  version: boolean
}

function expandHome(input: string): string {
  if (input === "~") return homedir()
  if (input.startsWith("~/")) return resolve(homedir(), input.slice(2))
  return input
}

function optionValue(argv: string[], index: number, name: string): { value: string; next: number } {
  const item = argv[index]!
  const eq = item.indexOf("=")
  if (eq >= 0) return { value: item.slice(eq + 1), next: index }
  const value = argv[index + 1]
  if (value === undefined) throw new Error(`参数 ${name} 缺少目录值`)
  return { value, next: index + 1 }
}

export function parseArgs(argv: string[], cwd: string = process.cwd(), env: NodeJS.ProcessEnv = process.env): CliOptions {
  let rootArg: string | undefined
  let help = false
  let version = false
  const ignore = new Set<string>()

  for (let i = 0; i < argv.length; i++) {
    const item = argv[i]!
    if (item === "-h" || item === "--help") {
      help = true
    } else if (item === "-v" || item === "--version") {
      version = true
    } else if (item === "-d" || item === "--dir" || item === "--root") {
      const parsed = optionValue(argv, i, item)
      i = parsed.next
      if (!parsed.value) throw new Error(`参数 ${item} 缺少目录值`)
      rootArg = parsed.value
    } else if (item.startsWith("--dir=") || item.startsWith("--root=")) {
      const value = item.slice(item.indexOf("=") + 1)
      if (!value) throw new Error(`参数 ${item.slice(0, item.indexOf("="))} 缺少目录值`)
      rootArg = value
    } else if (item === "--ignore" || item === "-i") {
      const parsed = optionValue(argv, i, item)
      i = parsed.next
      if (parsed.value) ignore.add(parsed.value)
    } else if (item.startsWith("--ignore=")) {
      const value = item.slice("--ignore=".length)
      if (value) ignore.add(value)
    } else if (item === "--") {
      const rest = argv.slice(i + 1)
      if (rest.length > 0) {
        if (rootArg) throw new Error(`只能指定一个目录，多余参数：${rest.join(" ")}`)
        rootArg = rest[0]
        if (rest.length > 1) throw new Error(`只能指定一个目录，多余参数：${rest.slice(1).join(" ")}`)
      }
      break
    } else if (item.startsWith("-") && item !== "-") {
      throw new Error(`未知参数：${item}`)
    } else if (!rootArg) {
      rootArg = item
    } else {
      throw new Error(`只能指定一个目录，多余参数：${item}`)
    }
  }

  const rawRoot = rootArg ?? env.REPO_MANAGER_ROOT ?? cwd
  return {
    root: resolve(cwd, expandHome(rawRoot)),
    opts: ignore.size > 0 ? { ignore } : {},
    help,
    version,
  }
}

function helpText(): string {
  return [
    `repo-git-manager ${VERSION} — TUI Git 仓库批量管理工具`,
    "",
    "用法：",
    "  repo-git-manager [目录] [选项]",
    "  repo-git-manager --dir <目录> [选项]",
    "",
    "目录选择：",
    "  不传目录参数时直接使用当前工作目录；支持相对路径、绝对路径与 ~/ 开头路径。",
    "  也可通过环境变量 REPO_MANAGER_ROOT 指定默认目录（优先级低于命令行目录参数）。",
    "",
    "选项：",
    "  -d, --dir <目录>        指定要扫描的根目录（等价于位置参数）",
    "      --root <目录>       同 --dir",
    "  -i, --ignore <名称>     忽略扫描目录（可重复，如 --ignore build --ignore dist）",
    "  -h, --help              显示帮助",
    "  -v, --version           显示版本",
    "",
    "示例：",
    "  repo-git-manager",
    "  repo-git-manager /path/to/projects",
    "  repo-git-manager --dir ../projects --ignore node_modules",
    "",
  ].join("\n")
}

function validateRoot(root: string): string | null {
  if (!existsSync(root)) return `目录不存在：${root}`
  try {
    if (!statSync(root).isDirectory()) return `不是目录：${root}`
  } catch (err) {
    return `无法访问目录：${root}（${err instanceof Error ? err.message : String(err)}）`
  }
  return null
}

async function main(): Promise<void> {
  let parsed: CliOptions
  try {
    parsed = parseArgs(process.argv.slice(2))
  } catch (err) {
    console.error(`错误：${err instanceof Error ? err.message : String(err)}`)
    console.error("使用 --help 查看用法")
    process.exit(1)
  }
  if (parsed.help) {
    console.log(helpText())
    return
  }
  if (parsed.version) {
    console.log(VERSION)
    return
  }
  const invalid = validateRoot(parsed.root)
  if (invalid) {
    console.error(`错误：${invalid}`)
    process.exit(1)
  }

  const renderer = await createCliRenderer({
    exitOnCtrlC: false,
    targetFps: 30,
    useKittyKeyboard: { events: true, allKeysAsEscapes: true },
    useMouse: true,
    enableMouseMovement: false,
  })
  renderer.setBackgroundColor(THEME.bg)
  const app = new App(renderer, parsed.root, parsed.opts)
  await app.start()
}

if (import.meta.main) {
  main().catch((err) => {
    console.error(err)
    process.exit(1)
  })
}
