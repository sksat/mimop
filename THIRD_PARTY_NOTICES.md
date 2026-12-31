# Third-party notices

mimop itself is licensed under the [Mozilla Public License 2.0](LICENSE).
The repository also contains a small amount of third-party material, listed
below with its license. None of it is compiled into the mimop crates or the
`mimop` CLI binary.

- The web version ships selected test firmware as standalone ELFs.
  The crates.io packages ship only `src/`, `README.md` and `LICENSE`,
  so they contain none of these files; `scripts/release.py check-package`
  enforces that in CI.
- The board artwork is bundled into the web version (`web/`), which is not
  published to crates.io.

Rust and npm dependencies are not vendored in this repository. Their
licenses are checked by `cargo deny check` against the allow-list in
[`deny.toml`](deny.toml). The artifacts that bundle them carry their notices:
each prebuilt `mimop` archive on GitHub Releases contains
`THIRD-PARTY-LICENSES.txt` (every Rust crate linked into the binary, with
full license texts), and the web version serves the same file for the crates
in its wasm module, npm packages and sample firmware (linked as "Licenses" in its header).
`scripts/third_party_licenses.py` generates both with cargo-about.

## FreeRTOS-Kernel (MIT; RP2040 SMP port MIT AND BSD-3-Clause)

`third_party/freertos-kernel/` is a git submodule of
<https://github.com/FreeRTOS/FreeRTOS-Kernel> pinned to V11.3.3
(commit `89592801dd8b73329a7583719b7e3567b50910e5`); mimop does not copy or
modify its files. It is built
into test firmware to exercise scheduling, exceptions, and deterministic
virtual time: the RP2040 single-core (`GCC/ARM_CM0` port) and dual-core SMP
(`ThirdParty/GCC/RP2040` port) and RP2350 (`GCC/ARM_CM33_NTZ/non_secure` port)
end-to-end tests, and the RP2350 `freertos` workload of the instruction-count
gate (`perf/icount`), which reuses the RP2350 test firmware.

The STM32 board tests and instruction-count workloads also share firmware.
The web bundle ships the Blue Pill, F411, F446 and G071 demos in this table.

| Test firmware directory | FreeRTOS port | Workload |
|---|---|---|
| `board/blue-pill/tests/firmware-freertos` | `GCC/ARM_CM3` | `stm32f103/freertos` |
| `board/nucleo-f411re/tests/firmware-freertos` | `GCC/ARM_CM4F` | `stm32f411/freertos` |
| `board/nucleo-f446re/tests/firmware-freertos` | `GCC/ARM_CM4F` | `stm32f446/freertos` |
| `board/nucleo-g071rb/tests/firmware-freertos` | `GCC/ARM_CM0` | `stm32g071/freertos` |
| `board/nucleo-h743zi2/tests/firmware-freertos` | `GCC/ARM_CM7/r0p1` | `stm32h743/freertos` |

The sources in these board directories and in
`soc/rp2040/tests/firmware-freertos/`,
`soc/rp2040/tests/firmware-freertos-smp/` and
`soc/rp2350/tests/firmware-freertos/` are written for mimop under MPL-2.0;
FreeRTOS headers and kernel sources they include retain the upstream MIT
license. The Raspberry Pi SMP port in
`third_party/freertos-kernel/portable/ThirdParty/GCC/RP2040/` is
`MIT AND BSD-3-Clause`; its license text is the `LICENSE.md` in that
directory. The MIT text below is verbatim from `third_party/freertos-kernel/LICENSE.md`:

```text
MIT License

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Raspberry Pi RP2350 A2/A3/A4 boot ROM (BSD-3-Clause)

The official `bootrom-combined.bin` assets from the
[`pico-bootrom-rp2350`](https://github.com/raspberrypi/pico-bootrom-rp2350)
A2, A3 and A4 release tags are fetched by `scripts/fetch-rp2350-bootrom.sh`.
They are not committed or redistributed with mimop. SHA-256 values are:

- A2: `196c503fbb17b2ad21a1f496574786af698f9376af9a5f79e5e75293c9e12191`
- A3: `da42e8038df6c4b10c5b399283ff378212eefa9fdaa71238c8692c60ee5e148c`
- A4: `c5f9c48c6539f043c423344a53ceaea3774dd1e4c337af49da741a5d259c84bc`

The ROM image is built from that repository together with its `pico-sdk`,
`armulet` and `sweet-b` submodules (all BSD-3-Clause). `pico-sdk` and
`armulet` carry Raspberry Pi (Trading) Ltd. copyright under the same terms as
the notice below; the Raspberry Pi fork of `sweet-b` is
"Copyright (c) 2020 Western Digital Corporation or its affiliates" under
BSD-3-Clause. The RP2350 tree does not contain the `mufplib` files excluded by
the repository licence. The repository's `LICENSE.TXT` notice is:

```text
NOTE: this license applies to the contents of this repository, EXCLUDING the contents of the files bootrom/mufplib.S
and bootrom/mufplib-double.S, which are licensed separately:

Copyright 2020 (c) 2020 Raspberry Pi (Trading) Ltd.

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the
following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following
   disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following
   disclaimer in the documentation and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products
   derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES,
INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY,
WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF
THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Raspberry Pi RP2040 B2 boot ROM source (BSD-3-Clause; mufplib exception)

`third_party/pico-bootrom-rp2040/` is a git submodule of
<https://github.com/raspberrypi/pico-bootrom-rp2040> pinned to B2
(commit `ef22cd8ede5bc007f81d7f2416b48db90f313434`). It is source only;
no ROM binary is committed, included in crates, or distributed in builds.
`scripts/build-rp2040-bootrom.sh` lets users build their own image explicitly,
and `scripts/fetch-rp2040-bootrom.sh` lets users download one of the official
B0/B1/B2 release images (`<tag>.elf` assets of the repository's `b0`, `b1` and
`b2` releases), checking the release ELF and the extracted 16 KiB image against
pinned SHA-256 values. Both scripts require the user to acknowledge the mufplib
licence below first; neither image is committed or redistributed by mimop.
The repository's `LICENSE.TXT`, verbatim, is:

```text
NOTE: this license applies to the contents of this repository, EXCLUDING the contents of the files bootrom/mufplib.S
and bootrom/mufplib-double.S, which are licensed separately:

Copyright 2020 (c) 2020 Raspberry Pi (Trading) Ltd.

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the
following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following
   disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following
   disclaimer in the documentation and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products
   derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES,
INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY,
WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF
THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

The licence clause of `bootrom/mufplib.S` and `bootrom/mufplib-double.S`,
verbatim from both source files, is:

```text
Copyright (c) 2020 Mark Owen https://www.quinapalus.com .

Raspberry Pi (Trading) Ltd (Licensor) hereby grants to you a non-exclusive license to use the software solely on a
Raspberry Pi RP2040 device. No other use is permitted under the terms of this license.

This software is also available from the copyright owner under GPLv2 licence.

THIS SOFTWARE IS PROVIDED BY THE LICENSOR AND COPYRIGHT OWNER "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES,
INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE LICENSOR OR COPYRIGHT OWNER BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY,
WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## DMA Pico game console

The [dma-cpu GamePico sample](https://github.com/puhitaku/dma-cpu/tree/873148b9877ff22b748da2ac612b79099aa008f2)
uses dma-cpu and the SimpleTerminal 8×8 font from
`target/xv6/dma/kfbfont.h` (MIT/X Consortium). It links the Raspberry Pi
pico-sdk (BSD-3-Clause, see below) and libgcc under the GCC Runtime Library
Exception 3.1.

```text
DMA Pico game console
MIT License

Copyright (c) 2026 Takumi Sueda
SimpleTerminal font
© 2024-2025 haoict, © 2009-2012 Aurélien APTEL,
© 2012 Roberto E. Vargas Caballero, © 2012 Christoph Lohmann,
© 2009 Anselm R Garbe

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Raspberry Pi pico-sdk (BSD-3-Clause)

`third_party/pico-sdk/` is a git submodule of
<https://github.com/raspberrypi/pico-sdk.git> pinned to tag `2.3.1` (commit
`079c6f39023649b154152db30f1d781e884879bc`), licensed BSD-3-Clause; mimop
does not copy or modify its files, and its nested submodules are not needed.
It is used only by test firmware:

- The RP2350 SDK tests build the pico-examples below with the SDK's CMake.
- Freestanding test firmware (`mimop_testkit::firmware::build_pico_sdk_freestanding`)
  compiles SDK sources and headers straight from the submodule, without the
  SDK's CMake or runtime: `multicore.c` and `pico/multicore.h` for the
  RP2040 and RP2350 `multicore_sdk_e2e` firmware; `hardware/dcp_instr.inc.S`,
  `hardware/dcp_canned.inc.S`, `pico_double/double_aeabi_dcp.S` and
  `pico_float/float_aeabi_dcp.S` for the RP2350 DCP firmware
  (`dcp_ops.S`, `dcp_ops_b.S`); the assembler macros of `hardware/rcp.h`
  for `rcp_ops.S`; and `hardware/gpio_coproc.h` for `gpioc_ops.c`.
  `soc/rp-common/tests/firmware/pico-sdk-shim/` stands in only for the two
  headers the SDK's CMake would generate (`pico/config_autogen.h`,
  `pico/version.h`).

Some test fixtures spell out short instruction sequences derived from SDK
sources:

| File | Contents |
|---|---|
| `soc/rp2350/tests/firmware/spinlock_mc.s` | The ARMv8-M `SW_SPIN_LOCK_LOCK` / `SW_SPIN_LOCK_UNLOCK` sequence and `spin_lock_unsafe_blocking` / `spin_unlock_unsafe` of `hardware/sync/spin_lock.h`, with the two retry branches redirected to per-core retry counters. `soc/rp2350/tests/exclusive_e2e.rs` checks the sequence against the submodule's header. |
| `soc/rp2350/tests/firmware/dcp_ops.S`, `soc/rp2350/tests/firmware/dcp_ops_b.S` | Instrumented expansions of `dcp_dsub_m`, `dcp_dcmp_m`, `dcp_dmul_m`, `dcp_double2int_m`, `dcp_fmul_m`, and `dcp_int2double_m` from `hardware/dcp_canned.inc.S`. `soc/rp2350/tests/dcp_numeric.rs::instrumented_expansions_match_sdk_canned_macros` guards their register assignments and instruction order. |
| `soc/rp2350/tests/firmware/rcp_ops.S` | RCP bring-up sequence from `pico_crt0/crt0.S`: CP7 access, canary status and branch, two salt writes, and `sev`, with fixture-specific salt values. This sequence is unguarded. |

Test firmware that only performs the same register or coprocessor writes as
a pico-sdk function (for example `bare_blink.c`, `blink_simple.s`,
`gpioc_ops_sio.s`)
is written independently and is not listed. The pico-sdk license, which
covers the listed sequences, is reproduced below verbatim from the
submodule's `LICENSE.TXT`:

```
Copyright 2020 (c) 2020 Raspberry Pi (Trading) Ltd.

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the
following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following
   disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following
   disclaimer in the documentation and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products
   derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES,
INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY,
WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF
THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## pico-boot (MIT)

The RP2040 USB update test builds the bootloader, heartbeat example and guest
library from the `third_party/pico-boot/` submodule of <https://github.com/sksat/pico-boot>
at commit `e35e7f65feebd3c3c367a44c572197ad5dc67368`.
Copyright (c) 2026 sksat. The MIT license is in `third_party/pico-boot/LICENSE`.

## Raspberry Pi pico-examples (BSD-3-Clause)

`third_party/pico-examples/` is a git submodule of
<https://github.com/raspberrypi/pico-examples.git> pinned to tag `sdk-2.3.1`
(commit `0d62f75bafc2c8120d3276c3343d1a9195e909e9`), licensed BSD-3-Clause. The RP2350 SDK tests build
`hello_world/serial/hello_serial.c`, `blink/blink.c` and
`timer/hello_timer/hello_timer.c` directly from this submodule. Its license
is in `third_party/pico-examples/LICENSE.TXT`.

## Zephyr RTOS and its modules (Apache-2.0; BSD-3-Clause)

The Zephyr test layer (`cli/tests/zephyr.rs`) builds Zephyr samples and
ztest suites from these git submodules. The web bundle includes unmodified
shell_module and philosophers samples, with CMSIS_6, the Pico or STM32
(F4 and H7) HAL, picolibc and libgcc. The notices include the SDK's
COPYING.picolibc (LicenseRef-picolibc) and GCC Runtime Library Exception 3.1.

- `third_party/zephyr/`: <https://github.com/zephyrproject-rtos/zephyr.git>
  tag `v4.5.1` (commit `4e66dbffab0d56bca34990519c5d1cdcc98dcf36`),
  Apache-2.0 (`third_party/zephyr/LICENSE`; per-file SPDX identifiers, see
  `README.license`).
- `third_party/zephyr-modules/cmsis_6/`:
  <https://github.com/zephyrproject-rtos/CMSIS_6.git> commit
  `1c1840af7a7e757d6e2fec3ddb0e5ce0dfcc93c8`, Apache-2.0
  (`third_party/zephyr-modules/cmsis_6/LICENSE`).
- `third_party/zephyr-modules/hal_rpi_pico/`:
  <https://github.com/zephyrproject-rtos/hal_rpi_pico.git> commit
  `2e9dbf14fa56e5907aefb07e8e75010ec5210946`, BSD-3-Clause
  (`third_party/zephyr-modules/hal_rpi_pico/LICENSE.TXT`).
- `third_party/zephyr-modules/hal_stm32/`:
  <https://github.com/zephyrproject-rtos/hal_stm32.git> commit
  `c9550199186236d610092f4005f8c9bae2a6bfcf`. Its `LICENSE` assigns
  BSD-3-Clause to the STM32Cube drivers and `lib/`, Apache-2.0 to `dts/`, the
  `soc/` headers and the Zephyr glue, and MIT to one STM32WBA library; the ST
  SLA0044 binary blobs it mentions are fetched only by `west blobs fetch`,
  which the test layer never runs.

The module commits are the ones Zephyr v4.5.1's `west.yml` pins; the
`module_pins_match_west_yml` trial checks that they stay in step. The Zephyr
SDK 1.0.1 toolchain that `scripts/zephyr-sdk.sh` downloads is not part of the
repository. Neither are F Prime (<https://github.com/nasa/fprime>) and
fprime-zephyr (<https://github.com/fprime-community/fprime-zephyr>), both
Apache-2.0, which `scripts/fprime.sh` clones to build test firmware, nor the
F Prime ground system (<https://github.com/fprime-community/fprime-gds>),
Apache-2.0, which is installed from PyPI with its dependencies
(`scripts/fprime-gds-requirements.txt`).

## monazite and C2A (MPL-2.0; MIT)

`scripts/c2a-devtools.sh` and `cli/tests/c2a.rs` build firmware from the git
submodule `third_party/monazite/` (<https://github.com/arkedge/monazite.git>
commit `fd0901381de950bad4c8acf4c28f73d472d43e7f`, MPL-2.0) and its nested
submodule c2a-core (<https://github.com/arkedge/c2a-core.git> commit
`c1a33f92928bedb4fc1d88c03d9ed5ea68924614`, MIT). Neither is distributed in mimop
binaries or published crates.

## Hubris, Tock and libtock-rs (MPL-2.0; Apache-2.0 OR MIT)

The Hubris and Tock test layers (`cli/tests/hubris.rs`, `cli/tests/tock.rs`)
build firmware from these git submodules. Their files are used only to build
test firmware and are not distributed in mimop binaries or published crates.
The Tock layer applies the small patches kept under `cli/tests/tock/patches/`
to a temporary clone; the submodule itself is not modified.

- `third_party/hubris/`: <https://github.com/oxidecomputer/hubris.git> commit
  `cf1c0502ed3a6a2cc94643465a7434bd60998677` (master, 2026-12-15), MPL-2.0
  (`third_party/hubris/LICENSE.txt`).
- `third_party/tock/`: <https://github.com/tock/tock.git> tag
  `release-2.3.0` (commit `0fcb31d7ee368cceace6cc12eca2d1ed0903d805`),
  Apache-2.0 OR MIT (`third_party/tock/LICENSE-APACHE`, `LICENSE-MIT`).
- `third_party/libtock-rs/`: <https://github.com/tock/libtock-rs.git> commit
  `b7f17591e43607474958ed7d117ba831e54e1017`, Apache-2.0 OR MIT
  (`third_party/libtock-rs/LICENSE-APACHE`, `LICENSE-MIT`). Its nested `tock`
  submodule is not used.

The `elf2tab` tool and the Rust toolchains these trees pin are not part of the
repository.

## Pico pinout artwork (CC0 1.0)

Upstream: <https://github.com/twisst/Pico-pinout-posters>, dedicated to the
public domain under CC0 1.0. Attribution is not required; it is given here as a
courtesy.

| File | Contents |
|---|---|
| `web/packages/component-view/src/board/assets/board-rp-pico.svg` | Extracted from the poster artwork. |
| `web/packages/component-view/src/board/assets/board-rp-pico-w.svg`, `web/packages/component-view/src/board/assets/board-rp-pico2.svg` | Derived from `board-rp-pico.svg`. |

## RISC-V riscv-tests (BSD-3-Clause)

`cpu/riscv/tests/riscv-tests/` is a git submodule of
<https://github.com/riscv-software-src/riscv-tests> pinned to commit
`9117a35d5a906a1380d50d4d6b87be5e6d29be82` (its own `env` submodule at
`6de71edb142be36319e380ce782c3d1830c65d68`); mimop does not copy or modify
its files. The Hazard3 test harness (`cpu/riscv/tests/riscv_tests.rs`)
applies its few source adaptations at build time. The complete license texts
are `LICENSE` and `env/LICENSE` in the submodule. The submodule is not part of
the published crate (`cpu/riscv/Cargo.toml`'s `include` allow-list).

## RISC-V Architectural Certification Tests (Apache-2.0 / BSD-3-Clause)

`cpu/riscv/tests/riscv-arch-test/` is a git submodule of
<https://github.com/riscv-non-isa/riscv-arch-test> pinned to tag
`cert-docs-2026-12-03-01-14-fc35bc8` (commit
`fc35bc884ca3ffde47f4ee64528386530a5130a5`); mimop does not copy or modify
its files. Its code is licensed under Apache-2.0 or BSD-3-Clause per file
(`COPYING.APACHE` and `COPYING.BSD` in the submodule). The DUT configuration
under `cpu/riscv/tests/arch-test/` (`rvmodel_macros.h`, `rvtest_config.h`,
`link.ld`) is written for mimop and follows the macro interface the suite
defines; the reference signatures in `cpu/riscv/tests/arch-test/refs/` are
outputs of running the suite's tests on QEMU (`refs/provenance.txt`). Neither
the submodule nor these files are part of the published crate
(`cpu/riscv/Cargo.toml`'s `include` allow-list).

## STM32 CMSIS-SVD files (Apache-2.0)

`third_party/cmsis-svd-stm32/` is a git submodule of
<https://github.com/modm-io/cmsis-svd-stm32> pinned to commit
`e79021accd49bf19bd0b16065f5471fb073ff3ac`; mimop does not copy or modify
its files. The repository archives STMicroelectronics' SVD files, licensed
Apache-2.0 (`LICENSE.md` in the submodule, and the SPDX header of each SVD).
Only `stm32f4/STM32F411.svd` (device version 1.9; the submodule's
`README.md` lists its STM32F4 files as ST's SVD package v2.0),
`stm32f4/STM32F446.svd`, `stm32f1/STM32F103.svd`, `stm32g0/STM32G071.svd`,
`stm32l4/STM32L476.svd`, `stm32h7/STM32H743.svd` and `stm32h7/STM32H753.svd` are read. Each SoC's tests
read the corresponding file to check register offsets, reset values and other
register properties. The shared ST IP tests (`soc/stm32-common/tests/`) also
read the F103 and G071 files. `scripts/gen_lenient_reset_values.py` reads the
F446, L476, H743 and H753 files, among others, to generate reset values for lenient
MMIO. The submodule is not part of any crate or build artifact.

## STM32_open_pin_data (BSD-3-Clause)

`third_party/stm32-open-pin-data/` is a git submodule of
<https://github.com/STMicroelectronics/STM32_open_pin_data> pinned to tag
`STM32CubeMX-DB.6.0.190` (commit `45c04599e2e0a788c5ed9b6218dc5a28a36041f7`). mimop does not modify
its files. `scripts/gen_stm32_pin_functions.py` generates the pin function tables
of the F4, G0, L4 and H7 crates (`pin_functions.rs`) from the MCU files and the GPIO files in
`mcu/IP/`; each table contains the license text. The STM32G071 pin conformance tests read only
`mcu/STM32G071R(6-8-B)Tx.xml` and
`boards/M01_Nucleo_NUCLEO-G071RB_STM32G071RB_Board_AllConfig.ioc`; the
Blue Pill tests read only `mcu/STM32F103C(8-B)Tx.xml` to verify the LQFP48
pins and signals; the Nucleo-F446RE tests read only
`mcu/STM32F446R(C-E)Tx.xml`, `mcu/IP/GPIO-STM32F446_gpio_v1_0_Modes.xml` and
`boards/A42_Nucleo_NUCLEO-F446RE_STM32F446RE_Board_AllConfig.ioc` to verify
the modelled alternate functions and the board wiring.
The Nucleo-L476RG tests read `mcu/STM32L476R(C-E-G)Tx.xml` and
`boards/B40_Nucleo_NUCLEO-L476RG_STM32L476RG_Board_AllConfig.ioc` for
the LQFP64 pins, alternate signals and board wiring.
The Nucleo-H743ZI2 tests read `mcu/STM32H743ZITx.xml` and
`boards/G73_Nucleo_NUCLEO-H743ZI2_STM32H743ZIT_Board_AllConfig.ioc`
to verify the LQFP144 pin positions and the board wiring.
The Nucleo-H753ZI tests use `mcu/STM32H753ZITx.xml` and
`boards/G73_Nucleo_NUCLEO-H753ZI_STM32H753ZI_Board_AllConfig.ioc`, plus
`mcu/STM32H753XIHx.xml` to verify the TFBGA240 pads and QUADSPI alternate functions.
The pin-routed SPI / I2C tests also read
`mcu/STM32F411R(C-E)Tx.xml`, `mcu/IP/GPIO-STM32F411_gpio_v1_0_Modes.xml`,
`mcu/IP/GPIO-STM32G07x_gpio_v1_0_Modes.xml` and
`mcu/IP/GPIO-STM32H747_gpio_v1_0_Modes.xml` to check the modelled
SPI / I2C alternate functions.
The license is BSD-3-Clause (`LICENSE` in the submodule). Apart from the generated
tables, the submodule is not part of any published crate or build artifact.

## stm32f1xx-hal (MIT OR Apache-2.0)

`third_party/stm32f1xx-hal/` pins <https://github.com/stm32-rs/stm32f1xx-hal>
at tag `v0.11.0` (commit `73746f3124b420ec4c3ee5c259c31959974456ca`).
The Blue Pill HAL tests build four examples directly from the submodule.
The PWM and two serial ports in `board/blue-pill/tests/firmware-hal/src/bin/`
record the source hashes and changes. The submodule includes `LICENSE-APACHE`
and `LICENSE-MIT`. The ports use the following MIT terms.

```text
Copyright (c) 2017-2018 Jorge Aparicio

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## stm32f4xx-hal (0BSD)

`third_party/stm32f4xx-hal/` is a git submodule pinned to tag `v0.23.0`
(commit `b6bc8e3f7ffafbf94218bfda705f6bf71c5d241f`), licensed 0BSD.
It is used only as test input. Nucleo-compatible examples are compiled
directly from the submodule for both Nucleo-F411RE and Nucleo-F446RE; the
ported examples under `board/nucleo-f411re/tests/firmware-hal/src/bin/` and
`board/nucleo-f446re/tests/firmware-hal/src/bin/` are derived from it.
Each port records its upstream SHA-256 and exact board-specific changes.
The upstream license is in `third_party/stm32f4xx-hal/LICENSE-0BSD.txt`.

## stm32g0xx-hal (MIT OR Apache-2.0)

`third_party/stm32g0xx-hal/` is a git submodule pinned to tag `0.2.0`
(commit `86b0ef9`). Its `blinky`, `blinky_timer`, `button`, `uart`, and `pwm`
examples are compiled directly as G071 test firmware. The upstream license
files are `LICENSE-MIT` and `LICENSE-APACHE`; mimop uses the MIT terms
reproduced in the Embassy notice below.

## stm32l4xx-hal (MIT OR Apache-2.0)

`third_party/stm32l4xx-hal/` is a git submodule pinned to tag `v0.7.1`
(commit `26e0917e782402251e3eeaef53f1adb4fad22a42`). The Nucleo-L476RG
fixture compiles the unmodified `irq_button`, `serial`, `serial_dma_us2`,
`pll_config`, `pwm`, and `adc` examples against the matching crates.io release.
The upstream Cargo.toml and README.md specify MIT OR Apache-2.0.
mimop uses the MIT terms reproduced in the Embassy notice below.

## Embassy web samples

The nRF52840 DK and XIAO nRF52840 firmware in
`board/nrf52840-dk/tests/firmware-embassy` uses the Embassy crates under
the MIT terms below and nrf-pac under BSD-3-Clause. The mimop fixture code
is MPL-2.0. The generated notices include the dependency license texts.

The web bundle includes STM32F1, F4 and L4 blink and F4 and G0 USART
examples under the MIT terms below. The F446 and L476 board helpers,
H743 blink and RP2040 hello are mimop code (MPL-2.0). The generated
notices cover the firmware crates, including the RP2040 boot code.

## Embassy STM32L4 examples (MIT OR Apache-2.0)

`board/nucleo-l476rg/tests/firmware-embassy/src/bin/` contains `blinky`,
`button_exti`, `usart`, `usart_dma`, `adc`, and `adc_dma` from `examples/stm32l4` at Embassy
commit `84444a19eb57d978e3c09fcdc8e60cdd7278eb03` (tag
`embassy-stm32-v0.6.0`). Each file records its original SHA-256 and any
changes to pins, clocks, DMA channels, and interrupts. These excerpts use
the MIT terms reproduced below.

## cmsis_device_h7 and CMSIS_6 (Apache-2.0)

The Nucleo-H743ZI2 CMSIS test firmware uses the following git submodules.
Their code is used only to build test firmware and is not distributed in
mimop binaries or published crates.

- STMicroelectronics [cmsis_device_h7](https://github.com/STMicroelectronics/cmsis_device_h7)
  v1.10.8 provides the device headers, GCC startup and SystemInit.
  See `third_party/cmsis-device-h7/LICENSE.md`.
- Arm [CMSIS_6](https://github.com/ARM-software/CMSIS_6) v6.4.0 provides
  the Cortex-M7 core headers and cache routines.
  See `third_party/cmsis-6/LICENSE`.
- The ADC test also builds the STM32CubeH7 HAL from the Zephyr hal_stm32
  pin above under the BSD-3-Clause terms in
  `third_party/zephyr-modules/hal_stm32/stm32cube/stm32h7xx/drivers/LICENSE.md`.

## stm32h7xx-hal (0BSD)

`third_party/stm32h7xx-hal/` is a git submodule of
<https://github.com/stm32-rs/stm32h7xx-hal> pinned to tag `v0.16.0`
(commit `6c76647ed912a8606b18adcbaa6d90a854b088c2`). The Nucleo-H743ZI2
tests build `blinky`, `serial`, `gpio_with_input`, `rcc`, `reset_reason`,
`vos0`, `blinky_timer`, `tick_timer`, `exti_interrupt`, `dma`, `fractional-pll`,
`adc`, `adc12`, `adc12_parallel`, `adc_dma` and `temperature`
directly from the submodule as test firmware only. The examples are not
included in any published crate. The upstream license is in
`third_party/stm32h7xx-hal/LICENSE-0BSD.txt`.

## Embassy STM32G0 examples (MIT OR Apache-2.0)

`board/nucleo-g071rb/tests/firmware-embassy/src/bin/` contains copies of
`blinky`, `button_exti`, `usart`, `usart_dma`, `usart_buffered`, `adc`,
`input_capture`, and `pwm_input` from Embassy commit
`84444a19eb57d978e3c09fcdc8e60cdd7278eb03` (tag
`embassy-stm32-v0.6.0`, `examples/stm32g0`). Each copy records the upstream
SHA-256 and any G071 port change. They use the MIT terms reproduced below.

## Embassy STM32F1 and STM32F4 examples (MIT OR Apache-2.0)

`board/blue-pill/tests/firmware-embassy/src/bin/` contains `adc`, `blinky`,
`hello`, `input_capture` and `pwm_input` from `examples/stm32f1` at the same
commit and under the same MIT terms as the STM32F4 examples below.

`board/nucleo-f411re/tests/firmware-embassy/src/bin/` ports `blinky`,
`button_exti`, `usart`, and `usart_buffered` from Embassy commit
`84444a19eb57d978e3c09fcdc8e60cdd7278eb03` (tag
`embassy-stm32-v0.6.0`, `examples/stm32f4`). Each port records its source
SHA-256 and Nucleo-F411RE pin or button polarity changes.
`board/nucleo-f446re/tests/firmware-embassy/src/bin/` ports `blinky` and
`usart` from the same commit and directory; each port records its source
SHA-256 and its Nucleo-F446RE pin and 180 MHz clock changes. The upstream
examples are dual licensed under MIT OR Apache-2.0; mimop uses them under
the MIT terms. The text below is verbatim from Embassy's `LICENSE-MIT` at
that commit:

```text
Copyright (c) Embassy project contributors

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```
