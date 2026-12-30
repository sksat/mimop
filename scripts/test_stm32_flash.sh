#!/usr/bin/env bash
# Run from the workspace root with the three Thumb targets installed.
set -eu
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build -j4 --locked --offline -p mimop-cli
for board in nucleo-g071rb nucleo-f411re nucleo-f446re blue-pill nucleo-l476rg; do
    case "$board" in
        nucleo-g071rb) target=thumbv6m-none-eabi ;;
        blue-pill) target=thumbv7m-none-eabi ;;
        *) target=thumbv7em-none-eabihf ;;
    esac
    (
        cd "board/$board/tests/firmware-hal"
        # Keep the debug image below page 10, which the upstream example erases.
        if [ "$board" = nucleo-g071rb ]; then export CARGO_PROFILE_DEV_OPT_LEVEL=s; fi
        cargo build -j4 --locked --offline --bin flash
    )
    elf="$CARGO_TARGET_DIR/$target/debug/flash"
    if [ "$board" = nucleo-g071rb ]; then
        # Check the array only. The example ends with a semihosting print.
        "$CARGO_TARGET_DIR/debug/mimop" check "$elf" --board "$board" --timeout 1000000tick --assert 'memory_u32[0x08005000] == 0xfaceb00c' --assert 'memory_u32[0x08005004] == 0xcafebabe'
    else
        "$CARGO_TARGET_DIR/debug/mimop" check "$elf" --board "$board" --timeout 8000000tick \
            --expect-no-halt --assert 'memory_u32[0x0800c000] == 0xfaceb00c' \
            --assert 'memory_u32[0x0800c004] == 0xcafebabe'
    fi
done
