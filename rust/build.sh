#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
# 静态链接 Linux x86_64 单文件（无 glibc 版本依赖）
RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --target x86_64-unknown-linux-gnu
mkdir -p ../dist
cp target/x86_64-unknown-linux-gnu/release/repo-git-manager ../dist/.repo-git-manager.new
chmod +x ../dist/.repo-git-manager.new
mv -f ../dist/.repo-git-manager.new ../dist/repo-git-manager
# 可选：交叉编译 Windows x86_64（需要 x86_64-w64-mingw32-gcc 与 rust target）
if [ -x /opt/mingw/bin/x86_64-w64-mingw32-gcc ]; then
  export PATH="/tmp/mingw/root/usr/bin:$PATH"
  export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=/opt/mingw/bin/x86_64-w64-mingw32-gcc
fi
if command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
  cargo build --release --target x86_64-pc-windows-gnu
  cp target/x86_64-pc-windows-gnu/release/repo-git-manager.exe ../dist/.repo-git-manager.exe.new
  mv -f ../dist/.repo-git-manager.exe.new ../dist/repo-git-manager.exe
fi
ls -lh ../dist/repo-git-manager ../dist/repo-git-manager.exe 2>/dev/null || true
