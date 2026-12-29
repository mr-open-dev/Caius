#!/usr/bin/env bash
# Builds the preview: the Rust crates and the Leptos pages as one WebAssembly file, compressed.
# Needs: rustup target add wasm32-unknown-unknown, and wasm-bindgen-cli in the version of Cargo.lock.
set -euo pipefail
cd "$(dirname "$0")"
OUT=web
TARGET="${CARGO_TARGET_DIR:-target}"
cargo build --profile preview --target wasm32-unknown-unknown -p caius-lab
"${WASM_BINDGEN:-wasm-bindgen}" --target web --out-dir "$OUT" --out-name caius_lab "$TARGET/wasm32-unknown-unknown/preview/caius_lab.wasm"
# wasm-opt makes the file smaller. It is optional.
if [ -n "${WASM_OPT:-}" ]; then
  "$WASM_OPT" -Os --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types --enable-multivalue "$OUT/caius_lab_bg.wasm" -o "$OUT/caius_lab_bg.wasm"
fi
gzip -9 -c "$OUT/caius_lab_bg.wasm" > "$OUT/caius_lab.wasm.gz"
echo "$(wc -c < "$OUT/caius_lab_bg.wasm") bytes, $(wc -c < "$OUT/caius_lab.wasm.gz") compressed"
rm -f "$OUT/caius_lab_bg.wasm" "$OUT/caius_lab_bg.wasm.d.ts"
