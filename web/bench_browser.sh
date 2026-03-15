#!/usr/bin/env bash
# Browser benchmark: measures emulation speed in real Chromium via Playwright.
# Requires: pnpm dev running on localhost:5173, WASM built (web/build-wasm.sh)
set -euo pipefail

cd "$(dirname "$0")/frontend"
exec pnpm exec playwright test e2e/bench.spec.ts
