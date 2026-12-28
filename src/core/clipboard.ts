export interface CopyResult {
  ok: boolean
  method: string
}

async function runWithTimeout(cmd: string[], text: string, timeoutMs: number): Promise<boolean> {
  let proc: ReturnType<typeof Bun.spawn> | undefined
  let timer: ReturnType<typeof setTimeout> | undefined
  try {
    proc = Bun.spawn(cmd, { stdin: "pipe", stdout: "ignore", stderr: "ignore" })
    const stdin = proc.stdin
    if (stdin && typeof stdin !== "number") {
      stdin.write(text)
      stdin.end()
    }
    const timeout = new Promise<"timeout">((resolve) => {
      timer = setTimeout(() => resolve("timeout"), timeoutMs)
    })
    const result = await Promise.race([proc.exited, timeout])
    if (result === "timeout") {
      try {
        proc.kill()
      } catch {}
      return false
    }
    return result === 0
  } catch {
    return false
  } finally {
    if (timer) clearTimeout(timer)
  }
}

/** 复制文本到系统剪贴板：优先外部命令（带超时），否则回退 OSC 52 终端序列 */
export async function copyText(text: string): Promise<CopyResult> {
  const candidates: { cmd: string; args: string[] }[] = [
    { cmd: "wl-copy", args: [] },
    { cmd: "xclip", args: ["-selection", "clipboard"] },
    { cmd: "xsel", args: ["--clipboard", "--input"] },
    { cmd: "pbcopy", args: [] },
  ]
  for (const { cmd, args } of candidates) {
    const bin = Bun.which(cmd)
    if (!bin) continue
    if (await runWithTimeout([bin, ...args], text, 600)) return { ok: true, method: cmd }
  }
  try {
    const seq = `\x1b]52;c;${Buffer.from(text, "utf8").toString("base64")}\x07`
    if (process.env.TMUX) {
      const escaped = seq.replace(/\x1b/g, "\x1b\x1b")
      process.stdout.write(`\x1bPtmux;${escaped}\x1b\\`)
    } else {
      process.stdout.write(seq)
    }
    return { ok: true, method: "OSC 52" }
  } catch {
    return { ok: false, method: "none" }
  }
}
