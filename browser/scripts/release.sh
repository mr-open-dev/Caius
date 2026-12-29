#!/usr/bin/env bash
# Makes programs that run on other computers. Needs zig and cargo-zigbuild: pip install ziglang cargo-zigbuild
#   scripts/release.sh linux     one file each for x86_64 and arm64, glibc 2.17 or newer
#   scripts/release.sh windows   x86_64
# macOS programs have to be built on a Mac: cargo build --profile dist -p caius-browser
set -euo pipefail
cd "$(dirname "$0")/.."
TARGET="${CARGO_TARGET_DIR:-target}"
mkdir -p release
build() {
  rustup target add "$1"
  cargo zigbuild --profile dist --target "$1$2" -p caius-browser
  cp "$TARGET/$1/dist/caius-browser${4:-}" "release/caius-browser-$3${4:-}"
}
case "${1:-linux}" in
  linux)
    build x86_64-unknown-linux-gnu .2.17 linux-x86_64
    build aarch64-unknown-linux-gnu .2.17 linux-arm64
    ;;
  windows) build x86_64-pc-windows-gnu "" windows-x86_64 .exe ;;
  *) echo "linux or windows" >&2; exit 1 ;;
esac
ls -l release
