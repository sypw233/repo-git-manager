import { mkdirSync } from "node:fs"
import { resolve } from "node:path"

const root = import.meta.dir
const outfile = resolve(root, "dist/repo-git-manager")
const emptyAsset = resolve(root, "build/empty-asset.bin")

// 去掉不用的跨平台/语法高亮资源，缩小可执行文件体积
const trimAssetsPlugin: Bun.BunPlugin = {
  name: "trim-opentui-assets",
  setup(build) {
    build.onResolve({ filter: /^@opentui\/core-linux-x64-musl$/ }, () => ({
      path: "opentui-musl-stub",
      namespace: "opentui-stub",
    }))
    build.onLoad({ filter: /.*/, namespace: "opentui-stub" }, () => ({
      contents: "export default ''",
      loader: "js",
    }))
    build.onResolve({ filter: /^@opentui\/core\/parser\.worker$/ }, () => ({ path: emptyAsset }))
    build.onResolve({ filter: /(tree-sitter[^/]*\.wasm|highlights[^/]*\.scm|injections[^/]*\.scm)$/ }, (args) => {
      if (!args.importer.includes("@opentui")) return undefined
      return { path: emptyAsset }
    })
  },
}

mkdirSync(resolve(root, "dist"), { recursive: true })
const result = await Bun.build({
  entrypoints: [resolve(root, "src/main.ts")],
  target: "bun",
  minify: true,
  compile: {
    outfile,
    autoloadDotenv: false,
    autoloadBunfig: false,
  },
  plugins: [trimAssetsPlugin],
})
if (!result.success) {
  for (const log of result.logs) console.error(log)
  process.exit(1)
}
console.log(`built ${outfile}`)
