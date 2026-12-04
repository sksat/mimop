#!/bin/sh
set -eu
DEST=${1:?usage: fetch-riscv-tests.sh DEST}
git init "$DEST"
git -C "$DEST" remote add origin https://github.com/riscv-software-src/riscv-tests.git
git -C "$DEST" fetch origin 9117a35d5a906a1380d50d4d6b87be5e6d29be82
git -C "$DEST" checkout --detach 9117a35d5a906a1380d50d4d6b87be5e6d29be82
git -C "$DEST" submodule update --init env
test "$(git -C "$DEST/env" rev-parse HEAD)" = 6de71edb142be36319e380ce782c3d1830c65d68
