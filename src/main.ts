#!/usr/bin/env bun
import { resolve } from "node:path"
import { createCliRenderer } from "@opentui/core"
import { App } from "./app"
import type { DiscoverOptions } from "./core/discover"
import { THEME } from "./ui/theme"

function parseArgs(argv: string[]): { root: string; opts: DiscoverOptions } {
  let rootArg: string | undefined
  const ignore = new Set<string>()
  for (let i = 0; i < argv.length; i++) {
    const item = argv[i]!
    if (item === "--ignore" || item === "-i") {
      const value = argv[++i]
      if (value) ignore.add(value)
    } else if (item.startsWith("--ignore=")) {
      const value = item.slice("--ignore=".length)
      if (value) ignore.add(value)
    } else if (!item.startsWith("-") && !rootArg) {
      rootArg = item
    }
  }
  return {
    root: rootArg ? resolve(process.cwd(), rootArg) : process.cwd(),
    opts: ignore.size > 0 ? { ignore } : {},
  }
}

async function main(): Promise<void> {
  const { root, opts } = parseArgs(process.argv.slice(2))
  const renderer = await createCliRenderer({
    exitOnCtrlC: false,
    targetFps: 30,
    useKittyKeyboard: { events: true, allKeysAsEscapes: true },
    useMouse: true,
    enableMouseMovement: false,
  })
  renderer.setBackgroundColor(THEME.bg)
  const app = new App(renderer, root, opts)
  await app.start()
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
