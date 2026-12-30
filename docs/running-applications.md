# Running real-world applications

How to build and run applications for Zephyr, F Prime and Hubris. Embassy, FreeRTOS and
Tock applications run like any other ELF. The
[table in the README](../README.md#running-real-world-applications) lists what has been
tested on which board. Tock's console on the Pico uses USB; the test
moves it to UART0.

FreeRTOS on the RP2040 also runs on both cores. How the tests are built, and
their results in detail, is in [cli/tests/README.md](../cli/tests/README.md).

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
also prints the address of a page that shows the board and its UART.
Commands, events and telemetry work.
Files, sequences and parameters do not: the deployment has no components for
them, although the ground system reports an upload as `FINISHED`. Events from the
first second are missing, because the ground system is not ready for them yet.

To use your own deployment, pass its UART to the ground system:

```sh
mimop run fw.elf --board pico2 --uart 0=pty:/tmp/board
fprime-gds -n --dictionary DICTIONARY.json --communication-selection uart \
    --uart-device /tmp/board --uart-skip-port-check
```

## Hubris

Run `final.elf` from `target/<name>/dist/default/` of a `cargo xtask dist` build:

```sh
mimop run final.elf --board nucleo-h743zi2 --timeout 3s
```

Its debugger, humility, [can attach](debugging.md#probe-rs-and-humility).
