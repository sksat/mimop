#!/usr/bin/env bash
set -euo pipefail

usage() {
    cat >&2 <<USAGE
usage: $0 [--web[=ADDR:PORT]]
Run the C2A example of third_party/monazite in mimop's NUCLEO-H753ZI with C2A
DevTools on its UART. DevTools serves http://127.0.0.1:8900/. With --web, mimop
prints the address of a page that shows the board. Ctrl-C stops everything.
USAGE
}
case "${1:-}" in --help|-h) usage; exit 0 ;; esac
web=()
if [[ "${1:-}" == --web || "${1:-}" == --web=* ]]; then web=("$1" --web-root web/dist); shift; fi
if (($#)); then usage; exit 2; fi

cd "$(dirname "${BASH_SOURCE[0]}")/.."
for tool in tlmcmddb-cli tmtc-c2a kble kble-c2a kble-tcp; do
    if ! command -v "$tool" >/dev/null; then
        echo "$tool is not in PATH (docs/running-applications.md, C2A)" >&2
        exit 1
    fi
done
example=third_party/monazite/c2a-example
if [[ ! -e "$example/src/src_core/c2a_core_main.h" ]]; then
    echo "run: git submodule update --init third_party/monazite && git -C third_party/monazite submodule update --init" >&2
    exit 1
fi

cargo build --release --locked -p mimop-cli
target=$(realpath -m "${CARGO_TARGET_DIR:-target}")
(cd "$example/monazite" && CARGO_TARGET_DIR="$target/c2a" cargo build --release --locked)
firmware=$target/c2a/thumbv7em-none-eabihf/release/monazite

run=$(mktemp -d "${TMPDIR:-/tmp}/mimop-c2a.XXXXXX")
ln -s "$firmware" "$run/c2a-example.elf"
tlmcmddb-cli bundle "$example/tlm-cmd-db/TLM_DB/calced_data" "$example/tlm-cmd-db/CMD_DB" "$run/tlmcmddb.json"

# A process group of its own keeps Ctrl-C from reaching mimop twice: a second
# SIGINT would end it before it has written the recorded input.
set -m
"$target/release/mimop" run "$run/c2a-example.elf" --board nucleo-h753zi --uart 0=tcp:0 --rtt \
    --record-input "$run/input.toml" "${web[@]}" 2> >(tee "$run/mimop.log" >&2) &
mimop=$!
set +m
kble=
stop() {
    if [[ -n "$kble" ]]; then kill "$kble" 2>/dev/null || true; fi
    kill -INT "$mimop" 2>/dev/null || true
    wait "$mimop" || true
    echo "firmware: $firmware" >&2
    echo "recorded input and command database: $run" >&2
}
trap stop EXIT
until uart=$(sed -n 's/^uart0: tcp //p' "$run/mimop.log") && [[ -n "$uart" ]]; do
    kill -0 "$mimop" 2>/dev/null || exit 1
    sleep 0.1
done

# tfsync finds the telemetry frames in the byte stream.
cat >"$run/spaghetti.json" <<JSON
{
  "plugs": {
    "devtools": "ws://127.0.0.1:8910",
    "uart": "exec:kble-tcp $uart",
    "tfsync": "exec:kble-c2a tfsync"
  },
  "links": { "devtools": "uart", "uart": "tfsync", "tfsync": "devtools" }
}
JSON
(
    # A probe of port 8910 would end DevTools: it takes the first connection as kble.
    until (exec 3<>/dev/tcp/127.0.0.1/8900) 2>/dev/null; do sleep 0.1; done
    sleep 0.5
    exec kble -s "$run/spaghetti.json"
) &
kble=$!
tmtc-c2a --broker-addr 127.0.0.1 --kble-addr 127.0.0.1 \
    --satconfig "$example/satconfig.json" --tlmcmddb "$run/tlmcmddb.json"
