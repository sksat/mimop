#!/usr/bin/env bash
# Build WASM package using wasm-pack.
#
# Prerequisites:
#   cargo install wasm-pack
#   pacman -S binaryen  (or equivalent for your OS)
#
# wasm-opt flags are configured in Cargo.toml:
#   [package.metadata.wasm-pack.profile.release]
#   wasm-opt = ["-O3", "--enable-bulk-memory-opt"]
#
# Usage:
#   ./build-wasm.sh           # release build (web + nodejs targets)
#   ./build-wasm.sh --debug   # dev build (no wasm-opt)

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PKG_DIR="$SCRIPT_DIR/pkg"
PKG_NODE_DIR="$SCRIPT_DIR/pkg-node"

if [[ "${1:-}" == "--debug" ]]; then
  wasm-pack build --target web --dev --out-dir "$PKG_DIR" "$SCRIPT_DIR"
  wasm-pack build --target nodejs --dev --out-dir "$PKG_NODE_DIR" "$SCRIPT_DIR"
else
  wasm-pack build --target web --out-dir "$PKG_DIR" "$SCRIPT_DIR"
  wasm-pack build --target nodejs --out-dir "$PKG_NODE_DIR" "$SCRIPT_DIR"
fi
