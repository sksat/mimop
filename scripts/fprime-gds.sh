#!/usr/bin/env bash
set -euo pipefail

usage() {
    cat >&2 <<EOF
usage: $0 [BOARD] [--web[=ADDR:PORT]] [GDS OPTION...]
Run the F Prime deployment of cli/tests/fprime in mimop with the F Prime ground
system (GDS) on its UART. BOARD is pico2 (default), pico or nucleo-h743zi2.
The GDS serves http://127.0.0.1:5000/ and opens a browser; --skip-browser-open
and --gui-port PORT change that. With --web, mimop prints the address of a page that
shows the board. Ctrl-C stops both.
EOF
}
case "${1:-}" in --help|-h) usage; exit 0 ;; esac
board=pico2
if (($#)) && [[ "$1" != -* ]]; then board=$1; shift; fi
web=()
if [[ "${1:-}" == --web || "${1:-}" == --web=* ]]; then web=("$1" --web-root web/dist); shift; fi

cd "$(dirname "${BASH_SOURCE[0]}")/.."
bin=$(dirname "${MIMOP_ZEPHYR_PYTHON:-}")
if [[ -z "${MIMOP_ZEPHYR_PYTHON:-}" || ! -x "$bin/fprime-gds" ]]; then
    echo "set MIMOP_ZEPHYR_PYTHON to the python of a virtual environment with scripts/fprime-gds-requirements.txt installed (README, F Prime)" >&2
    exit 1
fi
cargo build --release --locked -p mimop-cli
image=$(cargo run --release --locked -q -p mimop-testkit --example fprime_image -- "$board")

run=$(mktemp -d "${TMPDIR:-/tmp}/mimop-gds.XXXXXX")
ln -s "$image/zephyr.elf" "$run/fprime.elf"
# A process group of its own keeps Ctrl-C from reaching mimop twice: a second
# SIGINT would end it before it has written the recorded input.
set -m
"${CARGO_TARGET_DIR:-target}/release/mimop" run "$run/fprime.elf" --board "$board" \
    --uart "0=pty:$run/uart0" --record-input "$run/input.toml" "${web[@]}" &
mimop=$!
set +m
stop() {
    kill -INT "$mimop" 2>/dev/null || true
    wait "$mimop" || true
    echo "firmware: $image/zephyr.elf" >&2
    echo "GDS logs and recorded input: $run" >&2
}
trap stop EXIT
# The GDS polls a missing device without a pause, so the link comes first.
until [[ -L "$run/uart0" ]]; do
    kill -0 "$mimop" 2>/dev/null || exit 1
    sleep 0.1
done

# pyserial does not list pseudo-terminals, hence --uart-skip-port-check. The
# default ZeroMQ sockets in /tmp are shared by every GDS of the user.
"$bin/fprime-gds" -n --dictionary "$image/dictionary.json" \
    --communication-selection uart --uart-device "$run/uart0" --uart-skip-port-check \
    --framing-selection fprime \
    --zmq-transport "ipc://$run/a" "ipc://$run/b" \
    --logs "$run/logs" --file-storage-directory "$run/files" "$@"
