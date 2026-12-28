#!/usr/bin/env bash
set -euo pipefail

usage() {
    cat >&2 <<EOF
usage: $0 [BOARD] [GDS OPTION...]
Run the F Prime deployment of cli/tests/fprime in essiun with the F Prime ground
system (GDS) on its UART. BOARD is pico2 (default), pico or nucleo-h743zi2.
The GDS serves http://127.0.0.1:5000/ and opens a browser; --skip-browser-open
and --gui-port PORT change that. Ctrl-C stops both.
EOF
}
case "${1:-}" in --help|-h) usage; exit 0 ;; esac
board=pico2
if (($#)) && [[ "$1" != -* ]]; then board=$1; shift; fi

cd "$(dirname "${BASH_SOURCE[0]}")/.."
bin=$(dirname "${ESSIUN_ZEPHYR_PYTHON:-}")
if [[ -z "${ESSIUN_ZEPHYR_PYTHON:-}" || ! -x "$bin/fprime-gds" ]]; then
    echo "set ESSIUN_ZEPHYR_PYTHON to the python of a virtual environment with scripts/fprime-gds-requirements.txt installed (README, F Prime)" >&2
    exit 1
fi
cargo build --release --locked -p essiun
image=$(cargo run --release --locked -q -p essiun-testkit --example fprime_image -- "$board")

run=$(mktemp -d "${TMPDIR:-/tmp}/essiun-gds.XXXXXX")
# A process group of its own keeps Ctrl-C from reaching essiun twice: a second
# SIGINT would end it before it has written the recorded input.
set -m
"${CARGO_TARGET_DIR:-target}/release/essiun" run "$image/zephyr.elf" --board "$board" \
    --uart "0=pty:$run/uart0" --record-input "$run/input.toml" &
essiun=$!
set +m
stop() {
    kill -INT "$essiun" 2>/dev/null || true
    wait "$essiun" || true
    echo "firmware: $image/zephyr.elf" >&2
    echo "GDS logs and recorded input: $run" >&2
}
trap stop EXIT
# The GDS polls a missing device without a pause, so the link comes first.
until [[ -L "$run/uart0" ]]; do
    kill -0 "$essiun" 2>/dev/null || exit 1
    sleep 0.1
done

# pyserial does not list pseudo-terminals, hence --uart-skip-port-check. The
# default ZeroMQ sockets in /tmp are shared by every GDS of the user.
"$bin/fprime-gds" -n --dictionary "$image/dictionary.json" \
    --communication-selection uart --uart-device "$run/uart0" --uart-skip-port-check \
    --framing-selection fprime \
    --zmq-transport "ipc://$run/a" "ipc://$run/b" \
    --logs "$run/logs" --file-storage-directory "$run/files" "$@"
