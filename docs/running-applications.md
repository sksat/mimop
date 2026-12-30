# Running real-world applications

How to build and run applications for Zephyr, F Prime, C2A and Hubris. The
[table in the README](../README.md#running-real-world-applications) lists what has been
tested on which board, and [cli/tests/README.md](../cli/tests/README.md) has the
tests and their results.

Embassy, FreeRTOS and Tock need no special steps: build an ELF file for the board and pass it to
`mimop run`. On the RP2040, FreeRTOS can use both cores.

## pico-boot on Pico

The USB-only [pico-boot](https://github.com/sksat/pico-boot) bootloader accepts firmware
over USB CDC. The test uploads the heartbeat example to slot B and checks GP15,
then installs an unresponsive image in slot A. After three watchdog resets,
the bootloader returns to the confirmed heartbeat image.

With ARM GNU binutils on PATH, run the complete update sequence from the repository root.

```sh
git submodule update --init third_party/pico-boot
rustup target add thumbv6m-none-eabi
MIMOP_REQUIRE_FIRMWARE=1 cargo test --release --locked -p mimop-rp2040 --test pico_boot
```

## Zephyr

Build for the Zephyr board that matches, and run the ELF:

```sh
west build -b rpi_pico samples/hello_world
mimop run build/zephyr/zephyr.elf --board pico --timeout 1s
```

| `--board` | Zephyr board |
|---|---|
| `pico`, `xiao-rp2040` | `rpi_pico`, `xiao_rp2040` |
| `pico2`, `xiao-rp2350` | `rpi_pico2/rp2350a/m33`, `xiao_rp2350/rp2350a/m33` |
| `blue-pill` | `stm32_min_dev@blue` |
| `nucleo-f411re`, `nucleo-f446re`, `nucleo-l476rg`, `nucleo-g071rb` | the same name with `_` |
| `nucleo-h743zi2`, `nucleo-h753zi` | `nucleo_h743zi`, `nucleo_h753zi` |

Zephyr sets some STM32 clocks beyond their documented limits, so a warning about
that is normal on the F411, the H7 boards and the Blue Pill.

## F Prime

[F Prime](https://fprime.jpl.nasa.gov/) is NASA's flight software framework.
mimop has a deployment for it that talks over a UART, and F Prime's own ground
system can control the emulated board from a browser.
[Set up the environment](../cli/tests/README.md#f-prime), then:

```sh
/tmp/fp/bin/pip install -r scripts/fprime-gds-requirements.txt
MIMOP_ZEPHYR_PYTHON=/tmp/fp/bin/python scripts/fprime-gds.sh pico2
```

The page opens at <http://127.0.0.1:5000/>. With `--web` after the board name, mimop
also prints the address of a [page](browser.md#watch-a-run-in-the-browser) that shows the
board and its UART.
Commands, events and telemetry work.

- Files, sequences and parameters do not work, because the deployment has no components for
  them. The ground system still reports an upload as `FINISHED`.
- Events from the first second are missing, because the ground system is not ready for
  them yet.

To use your own deployment, pass its UART to the ground system:

```sh
mimop run fw.elf --board pico2 --uart 0=pty:/tmp/board
fprime-gds -n --dictionary DICTIONARY.json --communication-selection uart \
    --uart-device /tmp/board --uart-skip-port-check
```

## C2A

[C2A](https://github.com/arkedge/c2a-core) is a framework for the flight software of
satellites. [monazite](https://github.com/arkedge/monazite) runs it on the
NUCLEO-H753ZI. mimop runs the example of monazite, and C2A DevTools sends commands
to it and shows its telemetry.

The script needs `arm-none-eabi-gcc`, CMake and these tools:

```sh
cargo install tlmcmddb-cli@2.6.1 kble@0.4.2 kble-c2a@0.4.2 kble-tcp@0.4.2 --locked
cargo install --git https://github.com/arkedge/gaia --tag v1.2.0 tmtc-c2a --locked
```

```sh
git submodule update --init third_party/monazite
git -C third_party/monazite submodule update --init
scripts/c2a-devtools.sh
```

Open <http://127.0.0.1:8900/>. Under **Command**, write one command per line and press
Shift+Enter to send the line of the cursor:

```text
MOBC_RT.MOBC.NOP
MOBC_RT.MOBC.TG_GENERATE_RT_TLM 0xf0
```

The second one asks for the housekeeping telemetry, which appears under **RT.MOBC.HK**.
C2A also prints its state on RTT. With `--web`, mimop prints the address of a page that
shows it beside the board.

## Hubris

Run `final.elf` from `target/<name>/dist/default/` of a `cargo xtask dist` build:

```sh
mimop run final.elf --board nucleo-h743zi2 --timeout 3s
```

Its debugger, humility, [can attach](debugging.md#probe-rs-and-humility).
