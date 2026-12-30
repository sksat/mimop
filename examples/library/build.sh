#!/bin/sh
set -eu
cd "$(dirname "$0")"
fixtures=../../mimop/tests/fixtures/scenario
arm-none-eabi-gcc -mcpu=cortex-m0plus -mthumb -nostdlib -ffreestanding -Os \
    -T ../../soc/rp2040/tests/firmware/minimal.ld \
    "$fixtures/_startup.s" "$fixtures/s1.c" -o s1.elf
