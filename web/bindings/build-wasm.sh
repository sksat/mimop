#!/usr/bin/env bash
# Build WASM package using wasm-pack.
#
# Prerequisites:
#   cargo install wasm-pack
#
# wasm-opt is disabled in Cargo.toml ([package.metadata.wasm-pack.profile.release]);
# see the measurement note there.
#
# Usage:
#   ./build-wasm.sh           # release build (web + nodejs targets)
#   ./build-wasm.sh --debug   # dev build

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PKG_DIR="$SCRIPT_DIR/pkg"
PKG_NODE_DIR="$SCRIPT_DIR/pkg-node"
SCENARIO_DIR="$SCRIPT_DIR/pkg-scenario"
SCENARIO_NODE_DIR="$SCRIPT_DIR/pkg-scenario-node"

if [[ "${1:-}" == "--debug" ]]; then
  wasm-pack build --target web --dev --out-dir "$PKG_DIR" "$SCRIPT_DIR" -- --locked
  wasm-pack build --target nodejs --dev --out-dir "$PKG_NODE_DIR" "$SCRIPT_DIR" -- --locked
  wasm-pack build --target web --dev --out-dir "$SCENARIO_DIR" --out-name mimop_wasm_scenario "$SCRIPT_DIR" -- --locked --features scenario
  wasm-pack build --target nodejs --dev --out-dir "$SCENARIO_NODE_DIR" --out-name mimop_wasm_scenario "$SCRIPT_DIR" -- --locked --features scenario
else
  wasm-pack build --target web --out-dir "$PKG_DIR" "$SCRIPT_DIR" -- --locked
  wasm-pack build --target nodejs --out-dir "$PKG_NODE_DIR" "$SCRIPT_DIR" -- --locked
  wasm-pack build --target web --out-dir "$SCENARIO_DIR" --out-name mimop_wasm_scenario "$SCRIPT_DIR" -- --locked --features scenario
  wasm-pack build --target nodejs --out-dir "$SCENARIO_NODE_DIR" --out-name mimop_wasm_scenario "$SCRIPT_DIR" -- --locked --features scenario
fi

