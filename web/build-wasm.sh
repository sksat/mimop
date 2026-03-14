#!/usr/bin/env bash
# Build WASM package using cargo + wasm-bindgen-cli + wasm-opt.
# Replaces wasm-pack with individual tools for better control.
#
# Prerequisites:
#   cargo install wasm-bindgen-cli@0.2.114
#   pacman -S binaryen  (or equivalent for your OS)
#
# Usage:
#   ./build-wasm.sh           # release build with wasm-opt
#   ./build-wasm.sh --debug   # debug build, no wasm-opt

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
PKG_DIR="$SCRIPT_DIR/pkg"
TARGET=wasm32-unknown-unknown

DEBUG=false
if [[ "${1:-}" == "--debug" ]]; then
  DEBUG=true
fi

if $DEBUG; then
  PROFILE=dev
  PROFILE_DIR=debug
else
  PROFILE=release
  PROFILE_DIR=release
fi

WASM_FILE="$PROJECT_ROOT/target/$TARGET/$PROFILE_DIR/essiun_wasm.wasm"

echo "==> cargo build --target $TARGET --profile $PROFILE"
cargo build \
  --manifest-path "$SCRIPT_DIR/Cargo.toml" \
  --target "$TARGET" \
  --profile "$PROFILE"

echo "==> wasm-bindgen --target web"
wasm-bindgen \
  --target web \
  --out-dir "$PKG_DIR" \
  "$WASM_FILE"

if ! $DEBUG && command -v wasm-opt &>/dev/null; then
  BEFORE=$(wc -c <"$PKG_DIR/essiun_wasm_bg.wasm")
  echo "==> wasm-opt -O3"
  wasm-opt -O3 --enable-bulk-memory-opt \
    "$PKG_DIR/essiun_wasm_bg.wasm" \
    -o "$PKG_DIR/essiun_wasm_bg.wasm"
  AFTER=$(wc -c <"$PKG_DIR/essiun_wasm_bg.wasm")
  echo "    ${BEFORE} → ${AFTER} bytes ($(( (BEFORE - AFTER) * 100 / BEFORE ))% reduction)"
elif ! $DEBUG; then
  echo "    wasm-opt not found, skipping optimization"
fi

echo "==> done: $PKG_DIR"
