# Operating system tests

These suites build real kernels and applications from pinned sources and run them
on every board they support. If a tool or source is missing, the cases are
reported as ignored. Pull requests run a small part; the nightly workflows run
everything.

| Suite | Cases | Nightly workflow |
|---|---|---|
| `zephyr` | [cases.toml](zephyr/cases.toml) | [zephyr-full.yml](../../.github/workflows/zephyr-full.yml) |
| `fprime` | [cases.toml](fprime/cases.toml) | [fprime.yml](../../.github/workflows/fprime.yml) |
| `tock`, `hubris` | [Tock](tock/cases.toml), [Hubris](hubris/cases.toml) | [tock-hubris.yml](../../.github/workflows/tock-hubris.yml) |
| `c2a` | [c2a.rs](c2a.rs) | none, run it by hand |

[DESIGN.md](../../DESIGN.md) (Japanese) explains what each suite checks and why.

## Zephyr

```sh
eval "$(scripts/zephyr-sdk.sh)"
python3 -m venv /tmp/zv && /tmp/zv/bin/pip install -r scripts/zephyr-requirements.txt
git submodule update --init third_party/zephyr third_party/zephyr-modules
MIMOP_ZEPHYR_PYTHON=/tmp/zv/bin/python cargo test --release -p mimop-cli --test zephyr
```

`MIMOP_ZEPHYR_CASES=hello_world,blinky` selects cases.

All samples pass on every Arm board. Of the 22 ztest suites (25 on the H753, which
adds crypto), these do not pass:

| Board | Fails | Why |
|---|---|---|
| RP2040 and RP2350 boards | `gpio_api_1pin` | Different interrupt callback counts |
| `blue-pill` | `gpio_api_1pin` | Reading back the open-drain pin PC13 |
| `blue-pill` | `arm_interrupt` | IRQ 40 has the EXTI handler, also on the chip |
| `blue-pill` | `common`, `mutex`, `workq` not run | They do not fit in 20 KiB of RAM |
| Boards without an FPU | `fpu_sharing` not run | |

A known failure has to fail in the documented way. When a fix makes it pass, the
test fails until its entry is removed.

## F Prime

`scripts/fprime.sh` clones F Prime and fprime-zephyr at pinned commits into
`~/.cache/mimop`.

```sh
eval "$(scripts/zephyr-sdk.sh)"
eval "$(scripts/fprime.sh)"
python3 -m venv /tmp/fp && /tmp/fp/bin/pip install -r scripts/fprime-requirements.txt
git submodule update --init third_party/zephyr third_party/zephyr-modules
MIMOP_ZEPHYR_PYTHON=/tmp/fp/bin/python cargo test --release -p mimop-cli --test fprime
```

`MIMOP_FPRIME_CASES=boot,commands` selects cases. The `gds` case also needs
`scripts/fprime-gds-requirements.txt`.

The deployment in [fprime/deployment](fprime/deployment/) uses about 180 KB of flash
and 168 KB of RAM, which is 62% of the Pico's RAM. It has not run on a real board
yet. It does not build for the H753, because ST's HAL and F Prime both define
`HASH_DIGEST_LENGTH`.

## C2A

Replays two commands recorded from C2A DevTools and checks that C2A counts them and
returns telemetry. Needs `arm-none-eabi-gcc` and CMake.

```sh
git submodule update --init third_party/monazite
git -C third_party/monazite submodule update --init
cargo test --release --locked -p mimop-cli --test c2a -- --ignored
```

## Tock and Hubris

Initialise `third_party/tock`, `third_party/libtock-rs` and `third_party/hubris`
without `--recursive`, and install the Rust toolchain that each one pins. Tock also
needs `make` and elf2tab 0.13.0 (in `PATH` or `MIMOP_ELF2TAB`). A Hubris build takes
about 7 GB of scratch space.

```sh
MIMOP_REQUIRE_TOCK=1 cargo test --release --locked -p mimop-cli --test tock
MIMOP_REQUIRE_HUBRIS=1 cargo test --release --locked -p mimop-cli --test hubris
```

- The `MIMOP_REQUIRE_` variables turn a missing tool into a failure.
- `MIMOP_TOCK_SET=smoke` runs the pull-request part, and
  `MIMOP_TOCK_CASES=process_console,leds` selects cases.
- Hubris runs only in release builds. A debug build would take about two hours.

### humility

Set `MIMOP_HUMILITY` to a humility binary to check that it can debug both Hubris
demos. CI does not do this. humility does not choose a wire protocol, which
probe-rs requires for any Black Magic Probe, so it needs this change:

```diff
--- a/humility-probes-core/src/lib.rs
+++ b/humility-probes-core/src/lib.rs
@@ fn open_probe_from_selector(
     probe.set_speed(speed_khz)?;
+    if probe.protocol().is_none() {
+        probe.select_protocol(::probe_rs::probe::WireProtocol::Swd)?;
+    }

     Ok(probe)
```

`tasks`, `registers`, `ringbuf`, `readvar`, `stackmargin` and `probe` work with
humility at `5c0dc256`.

## Zephyr image sizes

Bytes of flash / RAM, built with Zephyr SDK 1.0.1:

| Zephyr board | minimal | hello_world | philosophers | kernel.semaphore |
|---|---|---|---|---|
| `rpi_pico` | 16816 / 4010 | 16956 / 4010 | 20012 / 17674 | 42920 / 13587 |
| `xiao_rp2040` | 16020 / 3990 | 16164 / 3990 | 19220 / 17654 | 42056 / 13567 |
| `rpi_pico2/rp2350a/m33` | 17676 / 4074 | 17828 / 4074 | 20800 / 17738 | 43428 / 13875 |
| `xiao_rp2350/rp2350a/m33` | 21396 / 4230 | 21548 / 4230 | 23076 / 17894 | 48572 / 14031 |
| `nucleo_f411re` | 16160 / 4423 | 16316 / 4423 | 19276 / 18495 | 85158 / 33480 |
| `nucleo_f446re` | 16856 / 4427 | 17012 / 4427 | 19972 / 18499 | 86098 / 33484 |
| `nucleo_g071rb` | 13692 / 4114 | 13844 / 4114 | 17272 / 17778 | 40716 / 13691 |
| `nucleo_l476rg` | 16324 / 4431 | 16480 / 4431 | 20200 / 18503 | 86210 / 33488 |
| `nucleo_h743zi` | 19080 / 20835 | 19236 / 20835 | 22236 / 34907 | 89662 / 49892 |
| `nucleo_h753zi` | 18884 / 20827 | 19040 / 20827 | 22040 / 34899 | 89222 / 49884 |
| `stm32_min_dev@blue` | 14572 / 4194 | 14732 / 4194 | 18448 / 17858 | 42116 / 13771 |

The semaphore suite is larger where the port enables userspace.
