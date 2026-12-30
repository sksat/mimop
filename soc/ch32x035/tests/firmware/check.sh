#!/bin/sh
set -eu
cd "$(dirname "$0")"
target=../../../../target
arch=riscv32imc-unknown-none-elf
cargo build -j4 --locked --offline --target "$arch" --target-dir "$target"
for name in blinky uart_tx uart_echo exti xiao; do
    elf="$target/$arch/debug/$name"
    sha256sum "$elf"
    readelf -h -l -A "$elf" | tee "$elf.headers"
    grep -q 'Machine:.*RISC-V' "$elf.headers"
    grep -q 'Entry point address:.*0x0$' "$elf.headers"
    grep -q 'LOAD.*0x00000000.*R E' "$elf.headers"
    grep -q 'LOAD.*0x20000000' "$elf.headers"
    llvm-objdump -d "$elf" > "$elf.asm"
    grep -q 'csrw.*mtvec' "$elf.asm"
    grep -q 'csrw.*0x804' "$elf.asm"
done
