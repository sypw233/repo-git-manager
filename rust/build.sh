#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
# 去掉构建机本地路径（源码路径与 cargo 依赖路径）
REMAP_FLAGS="--remap-path-prefix=$HOME/.cargo=/cargo --remap-path-prefix=$PWD=/build"
# 静态链接 Linux x86_64 单文件（无 glibc 版本依赖）
RUSTFLAGS="-C target-feature=+crt-static $REMAP_FLAGS" cargo build --release --target x86_64-unknown-linux-gnu
mkdir -p ../dist
cp target/x86_64-unknown-linux-gnu/release/repo-git-manager ../dist/.repo-git-manager.new
chmod +x ../dist/.repo-git-manager.new
mv -f ../dist/.repo-git-manager.new ../dist/repo-git-manager
# 可选：交叉编译 Windows x86_64（需要 x86_64-w64-mingw32-gcc 与 rust target）
# 如果交叉编译器不在 PATH 中，可通过 MINGW_PREFIX 指定其 bin 目录，例如：
#   MINGW_PREFIX=/opt/mingw/bin ./build.sh
if [ -n "${MINGW_PREFIX:-}" ] && [ -x "$MINGW_PREFIX/x86_64-w64-mingw32-gcc" ]; then
  export PATH="$MINGW_PREFIX:$PATH"
  export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="$MINGW_PREFIX/x86_64-w64-mingw32-gcc"
fi
if command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
  RUSTFLAGS="$REMAP_FLAGS" cargo build --release --target x86_64-pc-windows-gnu
  cp target/x86_64-pc-windows-gnu/release/repo-git-manager.exe ../dist/.repo-git-manager.exe.new
  mv -f ../dist/.repo-git-manager.exe.new ../dist/repo-git-manager.exe
fi
ls -lh ../dist/repo-git-manager ../dist/repo-git-manager.exe 2>/dev/null || true
