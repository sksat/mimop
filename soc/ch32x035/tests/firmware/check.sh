#!/bin/sh
set -eu
cd "$(dirname "$0")"
target=../../../../target
arch=riscv32imc-unknown-none-elf
cargo build -j4 --locked --offline --target "$arch" --target-dir "$target"
# Tests of several processes run this script at the same time.
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
for name in blinky uart_tx uart_echo exti xiao; do
    elf="$target/$arch/debug/$name"
    sha256sum "$elf"
    readelf -h -l -A "$elf" | tee "$out/headers"
    grep -q 'Machine:.*RISC-V' "$out/headers"
    grep -q 'Entry point address:.*0x0$' "$out/headers"
    grep -q 'LOAD.*0x00000000.*R E' "$out/headers"
    grep -q 'LOAD.*0x20000000' "$out/headers"
    llvm-objdump -d "$elf" > "$out/asm"
    grep -q 'csrw.*mtvec' "$out/asm"
    grep -q 'csrw.*0x804' "$out/asm"
done
