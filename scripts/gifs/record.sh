#!/usr/bin/env bash
# Records the terminal GIFs in assets/demo from the scenes in this directory.
# browser.mjs records the one of the web UI.
#
#   scripts/gifs/record.sh [SCENE...]
#
# Needs podman (or CONTAINER=docker) and mimop on PATH. The probe-rs scene also
# needs probe-rs 0.31, and builds examples/nucleo-h743zi2-blink unless BLINK names
# the built file. The zephyr-shell scene needs the sample from `pnpm build:samples`
# in web/, or ZEPHYR_SHELL.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
container=${CONTAINER:-podman}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin" "$work/fw"

[ $# -gt 0 ] || set -- probe-rs zephyr-shell
cp "$(command -v mimop)" "$work/bin/"
for scene in "$@"; do
    case $scene in
    probe-rs)
        if [ -z "${BLINK:-}" ]; then
            (cd "$root/examples/nucleo-h743zi2-blink" && cargo build --release --locked)
            BLINK=$root/examples/nucleo-h743zi2-blink/target/thumbv7em-none-eabihf/release/blink
        fi
        cp "$BLINK" "$work/fw/blink.elf"
        cp "$(command -v probe-rs)" "$work/bin/"
        ;;
    zephyr-shell)
        cp "${ZEPHYR_SHELL:-$root/web/public/firmware/zephyr-nucleo-h743zi2-shell.elf}" "$work/fw/zephyr-shell.elf"
        ;;
    *)
        echo "unknown scene: $scene" >&2
        exit 2
        ;;
    esac
done

"$container" build -q -t mimop-gifs "$here" >/dev/null
for scene in "$@"; do
    "$container" run --rm --network none -v "$work/bin:/bin-host:ro" -v "$work/fw:/fw:ro" \
        -v "$root/assets/demo:/out" mimop-gifs bash /gifs/inside.sh "$scene"
    ls -l "$root/assets/demo/$scene.gif"
done
