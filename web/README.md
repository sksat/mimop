# mimop web frontend

The browser version of [mimop](../README.md): pick a board, load a firmware
ELF (or raw `.bin`), and watch the UART output, the board's LEDs/GPIO and the
CPU state while it runs.

The emulator itself is the Rust workspace compiled to WebAssembly by
[`bindings/`](bindings/) (crate `mimop-wasm`). It runs inside a Web Worker
(`src/worker/emulator.worker.ts`) so the UI thread stays responsive; the UI
is React + TypeScript built with Vite.

## Using the web UI

Available boards include Raspberry Pi Pico and Pico 2, XIAO RP2040, XIAO RP2350,
XIAO CH32X035, XIAO nRF52840, Nordic nRF52840 DK,
Arduino UNO, ST Nucleo-F411RE, Nucleo-F446RE, Nucleo-L476RG, Nucleo-G071RB, Nucleo-H743ZI2,
Nucleo-H753ZI, and Blue Pill (STM32F103C8).

On either nRF52840 board, open **Embassy blink** and run it to see the LED
blink and read defmt messages over RTT. UART is not emulated. On the DK,
run **Embassy button** and hold **Button 1** to light LED1. Select
**Show Arduino** to switch the header labels to Arduino names.

On Nucleo-L476RG (STM32L476RG, Cortex-M4F), try **L476 UART hello**
for a UART0 banner or **L476 B1 interrupt** to print `B1` on each press.

On Nucleo boards and Blue Pill, open **Add component** while paused.
Enter a model and its pin assignments, then click **Add**. Adding or removing
a component reloads the current firmware. The board highlights header labels
with signal names such as SCL and SDA. Orange means pending or disconnected,
green means linked. The panel shows **routed** when the firmware connects
the component. Under **pins not muxed**, each disconnected signal explains
which pad setting is missing. SPI components also show chip-select status.

On Nucleo-F411RE, add `24c02@0x50,scl=PB8,sda=PB9`, load **I2C EEPROM
readback**, and click **Run**. UART0 prints `*` (the byte 42 read back
from the EEPROM) or `!` if the component does not acknowledge.

Choose a board, load an ELF file, or try a bundled sample. Use Run to execute
it, Step to advance it, and Reset to restart the loaded firmware. The Output
section shows a row for each UART port; a row opens when output arrives, and
you can expand or collapse it. Enter text in **Send to UART0** (or another
port) and press Enter or Send to send it to that UART. Pick a line ending if
the firmware expects one. RTT and defmt output appear in a read-only pane
when the firmware uses them; otherwise supported boards show a quiet RTT
capability note. All controls are reachable by Tab. Escape closes the debug
drawer.

The **Boot & MMIO** panel selects Strict or Lenient MMIO policy. Lenient
tolerates unmodelled peripheral accesses; supported boards show first-access
warnings. Arduino UNO tolerates them without per-register warnings. RP boards
can run Direct ELF or boot through a user-supplied RP2040/RP2350 ROM into
flash. ROM files are not bundled, uploaded, stored, or shared: their bytes
stay only in this tab's memory and disappear on reload. The settings also
reset to Strict and Direct ELF on reload. The RP2040 ROM contains mufplib,
which Raspberry Pi licenses only for use on RP2040 devices; Mark Owen also
offers it under GPLv2. Choose a licence that permits emulator use. The
RP2350 ROM and its submodules are BSD-3-Clause licensed.

## Driving pins and recording inputs

Once firmware is loaded, the GPIO pin labels on the board drawing are
buttons. Click one, or focus it and press Enter or Space, to drive it high,
then low, then release it. An H or L badge shows the level the emulator has
applied. Boards with a reset contract show a reset button on the drawing:
**RUN (reset)** on the Pico boards and **RESET** on the XIAO, Arduino UNO,
Blue Pill, and all six Nucleo boards. This resets the chip without reloading the
firmware, and the tick keeps counting. On the Nucleo-F411RE, Nucleo-F446RE,
Nucleo-L476RG, and Nucleo-G071RB, hold **B1** to press the user button on PC13.
UART0 uses the ST-LINK virtual COM port on PA2/PA3. On the G071RB,
D0 and D1 connect to LPUART1 on PC5 and PC4.

On **ST Nucleo-H743ZI2** and **ST Nucleo-H753ZI**, load an ELF with the vector table at
`0x08000000`.
UART0 uses the ST-LINK VCP on USART3 (PD8 TX and PD9 RX). Switch between
Zio and morpho labels on the drawing. Only PA–PD can be driven. Use **B1**
for PC13 (high while pressed). LD1 (green PB0), LD2 (yellow PE1) and LD3
(red PB14) light independently. Try **LD1 blink at 400 MHz** to see the
button level on UART0 every 250 ms, or **B1 interrupt** to toggle LD1 and
print B on each press.

On Blue Pill, **RESET** asserts NRST. There is no user button. The PC13
LED lights when the pin drives low. UART0 is the USART1 console on PA9 TX
and PA10 RX, which uses an external USB-serial adapter on hardware.
UART1 uses USART2 on PA2/PA3 and UART2 uses USART3 on PB10/PB11 (TX/RX).

The Blue Pill serial samples use UART0.

- **PC13 blink and hello** prints `hello, blue pill` and toggles the LED every 250 ms.
- **Interrupt UART echo** starts silently. Send text for an echo or drive A0 (PA0) low to toggle the LED.
- **ADC monitor** (`bluepill-adc`) prints a 12-bit reading such as `A0=0x7ff` every 250 ms.
  Move the A0 slider labeled **ADC1_IN0 (PA0)** in **Analog inputs**. The LED lights at `0x800` and above.
- **FreeRTOS demo** prints task and queue events. Send three bytes to see the counters and `DONE`.

**Recorded inputs** lists every input the emulator received since the
firmware was loaded or Reset: pin drives, analog voltages, resets, and the UART bytes you sent.
Each entry shows the tick at which it was applied. Pause the emulator to
export: the export ends at the paused tick. **Copy TOML** and
**Download .toml** export the list for
`mimop run firmware.elf --board <board> --input inputs.toml --timeout 250000tick`
(use the exact value in the file header). **Open as scenario** puts a TypeScript
scenario in the scenario editor without replacing your saved scenario draft
(Ctrl+Z restores the previous text). The scenario waits until each recorded
tick and then applies the same input, so running it replays the session
exactly. Running a scenario reloads the board, so the
list can no longer be exported after a scenario run; press Reset to start a
new recording.

Use **Analog inputs** below the board to set ADC channels in integer millivolts.
Release the slider or commit the number field to send one input; the applied
voltage appears beside the pin and is included in recording exports and firmware share links.
Pico 2 exposes ADC0–2 on GP26–28 and ADC3 on VSYS/3; XIAO RP2350 exposes A0–A2.
All four Nucleo-64 boards accept 0–3.3 V and show A0–A5 first. Expand
**More channels** for the other ten external inputs. The Nucleo-F411RE and
Nucleo-F446RE expose ADC1_IN0–15. The Nucleo-L476RG exposes ADC1_IN1–16 (A0 is IN5 and A5 is IN1). The Nucleo-G071RB exposes ADC1_IN0–11
and ADC1_IN15–18 because channels 12–14 are internal.
Blue Pill accepts 0–3.3 V. All ten channels are on the right header, so
the panel lists them together in ADC1 order, IN0–7 on PA0–7 and IN8–9 on PB0–1.
Shared-link ADC values are clamped to the board's ADC reference before application.

On a phone the pins on the drawing are too small to tap, so use
**Drive pins** below the board: it lists every drivable pin as a full-size
button with its current level.

## Ethernet

On Nucleo-H743ZI2 and Nucleo-H753ZI, load **Ethernet: ARP, ping and echo**.
Open **Ethernet**, choose **Plug in cable**, then **Run**. After 100 ms of
virtual time the link comes up and the board asks for 192.168.1.1. Run the
**Nucleo Eth Udp** scenario example to answer it and try UDP echo.

The table shows the latest 200 frames, newest first. Each row shows time in
seconds, direction, source and destination MAC addresses, frame size in bytes,
and a summary. Times start at firmware load or state restore. **Download .pcap**
saves all retained frames (up to 10,000 frames or 8 MiB).

The toolbar **Reset**, a reload, or a board change clears the capture and
unplugs the cable. **RESET** on the board keeps the cable and the frames.
Loading a `.state` file restores the cable with an empty capture.
Recordings include cable changes. Only scenarios can send frames to the board from the web UI.

## Sharing links

Press **Share** in the toolbar to copy a link with the selected board, loaded
bundled sample or small ELF, and speed setting. Opening it loads the firmware
without running it; press Run when ready. If the ELF is too large, the button
offers a link without firmware.
Firmware links (v1 and v3) start with the cable unplugged, and state links
(v2) restore the cable with an empty capture.
While paused, **Save state** downloads a `.state` file that can be reopened with
**Load state**. Files use the same envelope as the CLI:
`mimop run --load-state file.state --board pico`. Load state is available on an
empty emulator once it is ready. A file for another board names both boards and
requires switching boards first. Restoring always leaves the emulator paused
and clears the terminal display. When firmware matching the saved fingerprint
is unavailable, Run and Step work, while Reset and scenario runs require loading firmware.
Check **Include current state** to share the paused tick in a v2 link. A bundled
sample or small ELF is included as firmware provenance when available. If the ELF
pushes the fragment over the limit, **Copy link without firmware** keeps the
state in the link.
If the state itself does not fit, **Save state file instead** downloads the
same `.state` file as **Save state**; **Copy link without state** remains available.
After **Load state** or opening a v2 link, recording and scenario export are
disabled because recordings start from reset. **Reset** reloads the attached
firmware and makes recording and scenario export available again.
Firmware links use v3 for nondefault MMIO or boot settings or attached components. A v3 ROM link
contains the ROM's SHA-256, never its bytes, and waits for a matching ROM or a
Direct ELF choice before loading firmware. State links remain v2 because the
state records these settings. Opening a v1 link resets this tab to Strict and
Direct ELF; opening a v3 link replaces the tab's earlier settings with those
specified by the link, using defaults for omitted fields. ROM links are valid
only for RP boards.
When the scenario was edited, opened from a link, or run in this session, **Include scenario** is checked by default. An untouched saved draft is excluded.
Opening the link fills and opens the editor without running the scenario.

The state is stored in URL fragment parameters, for example:

```text
#v=1&board=pico&sample=rp2040-blink&speed=0.5
#v=1&board=pico&elf=<base64url(deflate-raw ELF bytes)>&name=blink.elf&speed=unlimited
#v=1&board=pico&sample=rp2040-blink&scn=<base64url(deflate-raw UTF-8 TypeScript)>&speed=unlimited
#v=2&board=pico&sample=rp2040-blink&st=<base64url(deflate-raw codec-1 state envelope)>&speed=unlimited
#v=3&board=pico&sample=rp2040-blink&mmio=lenient&boot=rom&rom=<SHA-256>&speed=unlimited
```

| Parameter | Meaning |
|---|---|
| `v` | Format version: `1` for default firmware settings, `2` with state, `3` for nondefault firmware boot or MMIO settings or attached components |
| `component` | v3 only. Repeat for each component in attachment order (up to eight bus components and eight controls, 128 characters each). |
| `layout` | Initial positions and moves in the wiring and components views. |
| `mmio` | v3 only: `lenient` (omitted means Strict) |
| `boot`, `rom` | v3 only: `boot=rom&rom=<SHA-256>` requires an RP board and the matching user-supplied ROM; omitted means Direct ELF. v2 state links never carry these fields or `mmio` |
| `board` | Board identifier |
| `sample` | Bundled sample identifier, exclusive with `elf` |
| `elf` | Base64url encoded raw-deflate ELF bytes, exclusive with `sample` |
| `name` | Optional displayed ELF filename |
| `speed` | Speed: `0.1`, `0.5`, `1`, `2`, or `unlimited`; new links always include it |
| `scn` | Optional base64url encoded raw-deflate UTF-8 scenario source |
| `st` | Required in v2: base64url encoded raw-deflate codec-1 state envelope |

Embedded ELF data is limited to 32 KiB of encoded text and 1 MiB after
decompression, and must start with ELF magic bytes. Scenario source is limited to 64 KiB of
UTF-8 bytes and 16 KiB of encoded text. The entire fragment is limited to
48 KiB of characters; sharing reports which limit was exceeded. `st` is limited to 40 KiB of encoded text
and 8 MiB after decompression. State files and the Rust web bridge also have
an 8 MiB limit. v1 links remain byte-for-byte compatible; old builds refuse
v2 links because they cannot restore the saved tick. `adc` is omitted from v2
links because host inputs are already in the state; an incoming `adc` on v2 is
ignored and reported.
Opening a link never runs firmware, state, or a scenario. A v1 link with a duplicated known key is rejected. Unknown parameters are
ignored and reported to the user. The displayed name is sanitised to
`[A-Za-z0-9._-]`. Opening a link does not save its board as your default;
the fragment is removed, so reloading returns to your saved board without
the shared firmware. Shared scenario source appears in the editor without replacing your saved per-board draft. Editing it or choosing an example saves the new draft; reloading without the fragment otherwise restores the old draft.

The fragment (`#...`) is never sent to the web server in HTTP requests, so
embedded firmware stays between people who have the link. Anyone with the
link can read it, and links may persist in browser history or chat logs.

## Layout

| Path | Contents |
|---|---|
| `bindings/` | `mimop-wasm` crate (wasm-bindgen bridge) and `build-wasm.sh` |
| `bindings/pkg/` | wasm-pack output for the browser (generated, imported as `mimop-wasm`) |
| `bindings/pkg-node/` | wasm-pack output for Node.js (generated, used by vitest and `bench_wasm.mjs`) |
| `src/` | React app: `components/` (board views, UART terminal, debug drawer), `hooks/`, `worker/` |
| `e2e/` | Playwright end-to-end tests |
| `component-test/` | standalone pages for board-artwork component checks |

## Prerequisites

- Rust toolchain from the repository's `rust-toolchain.toml` (includes the
  `wasm32-unknown-unknown` target)
- [`wasm-pack`](https://github.com/rustwasm/wasm-pack) 0.14
- Node.js >= 24 and pnpm 10

## Develop

```sh
# from the repository root: build the WASM package (release, both targets)
./web/bindings/build-wasm.sh          # or --debug for a fast unoptimised build

cd web
pnpm install --frozen-lockfile
pnpm dev                              # http://localhost:5173
```

Rebuild the WASM package after changing any Rust crate; Vite picks up the new
`bindings/pkg/` automatically.

## Test

```sh
pnpm lint
pnpm test          # vitest (unit and component tests)
pnpm build:samples # build sample firmware and manifest before E2E
pnpm test:e2e      # Playwright; starts its own Vite server on port 5199
```

The Playwright tests load firmware from the Rust test suites. Build it first
(needs the ARM toolchain, see [CONTRIBUTING.md](../CONTRIBUTING.md)):

```sh
make -C ../soc/rp2040/tests/firmware
pnpm exec playwright install chromium   # once
```

The RTT / defmt specs are skipped unless their Rust firmware has been built
with `cargo build --release` in `soc/rp2040/tests/firmware-rtt` and
`firmware-defmt`.

## Build

To include the optional DMA Pico game console, set `DMA_CPU_REPO` to a local
[dma-cpu](https://github.com/puhitaku/dma-cpu) repository containing commit
`873148b9877ff22b748da2ac612b79099aa008f2`. Initialize the pico-sdk
submodule and install Go 1.26 or later, Git, tar, CMake, Ninja and the Arm
GNU toolchain. The sample builder reads the pinned sources with Git archive
and generates the game image offline. It skips this sample if the checkout
or tools are missing.

```sh
pnpm build:samples  # needs arm-none-eabi-gcc/as/ld, clang (AVR target) and avr-ld
pnpm build          # production build into dist/, served from /
pnpm preview        # serve a `pnpm build` dist/ at http://localhost:4173/
```

CI builds the site once, tests it and stores it as the artifact `site`.
`.github/workflows/site.yml` deploys this artifact to <https://mimop.dev>
after CI passes on `main`, and the `preview` job of `ci.yml` deploys it to a
separate URL for each pull request. Both use the
[wrangler-action](https://github.com/cloudflare/wrangler-action) with the
configuration files and the response headers (`_headers`) in `deploy/`.
[docs/RELEASING.md](../docs/RELEASING.md) describes the setup. Check the
configuration locally, without an account, after `pnpm build`:

```sh
cd deploy
npm ci
npm run check
```

The build in CI sets `VITE_THIRD_PARTY_LICENSES=1`, which adds the "Licenses"
link to `THIRD-PARTY-LICENSES.txt`. If you redistribute a build of your own,
set the variable and write the file with `python3
../scripts/third_party_licenses.py web dist/THIRD-PARTY-LICENSES.txt` (needs
`cargo-about`). The app is fully static and needs no special response headers
(no `SharedArrayBuffer`).

For the complete sample list, run these commands at the repository root
with the ARM and AVR tools above, llvm-strip, CMake, Ninja, gperf and dtc installed.

```sh
git submodule update --init third_party/ch32-hal third_party/freertos-kernel third_party/zephyr third_party/zephyr-modules
rustup target add thumbv6m-none-eabi thumbv7m-none-eabi thumbv7em-none-eabihf riscv32imc-unknown-none-elf
cargo fetch --locked --manifest-path soc/ch32x035/tests/firmware/Cargo.toml --target riscv32imc-unknown-none-elf
scripts/zephyr-sdk.sh
export MIMOP_ZEPHYR_SDK="${XDG_CACHE_HOME:-$HOME/.cache}/mimop/zephyr-sdk-1.0.1"
python3 -m venv target/zephyr-venv
export MIMOP_ZEPHYR_PYTHON="$PWD/target/zephyr-venv/bin/python"
"$MIMOP_ZEPHYR_PYTHON" -m pip install -r scripts/zephyr-requirements.txt
pnpm -C web build:samples
cargo build --release --locked -p mimop
(cd web && node e2e/check-samples.mjs)
```

Missing submodules, thumb targets or Zephyr tools skip the affected samples
locally. CI requires all samples. Web notices require the SDK and submodules
even after a partial build. In **Zephyr shell**, send `kernel version` on
UART0 with a carriage return to see the version.

Sample ELFs and `public/firmware/manifest.json` are build outputs from
repository sources and installed toolchains. They are ignored by Git to
prevent binaries drifting from sources. CI builds them before the site and
Playwright; without them, local development simply hides the sample picker,
and `e2e/samples.spec.ts` is skipped (its manifest check fails when `CI` is set).

## Scenarios

Open **Scenarios** below the UART output to edit and run a TypeScript scenario.
Choose a board-specific example and use **Load firmware sample** to load its
paired ELF. A run starts from reset; when it finishes or is stopped, the board
remains paused at its final tick, so Run, Step, and Reset work normally. The
result shows the CLI report, logs, warnings, and failure details. Click a
`scenario.ts:line:column` site to jump to its source in the editor; Monaco's
usual keyboard shortcuts also work. Tab inserts a tab; press Ctrl+M (macOS: Ctrl+Shift+M) to move focus with Tab. The browser always names script sites `scenario.ts`; run the CLI with `--scenario scenario.ts` for identical site names. RTT is not polled while a scenario runs
(polling writes the target's read offset, and the CLI likewise rejects `--rtt`
with `--scenario`), so RTT/defmt output appears only after the run, when Run
resumes polling; data that overflowed the ring buffer meanwhile is lost.

Monaco and the scenario WASM package load only when needed. Monaco's TypeScript
diagnostics guide editing; the shared CLI/browser executor strips types at run
time and does not type-check the script. Drafts are saved per board when browser
storage is available.

## Scenario WASM

The default `bindings/pkg/` package contains the emulator. `bindings/pkg-scenario/` is the same crate built with the `scenario` feature: it adds the Rust scenario executor (oxc + QuickJS-ng, the same code as the CLI) and is loaded only when scenarios are used. The browser's QuickJS stack limit is 64 KiB instead of the CLI's 1 MiB (on wasm the larger limit is not enforced and the host stack overflows first), so too-deep recursion fails with the same `ScriptError` at a smaller depth. `Math` transcendental functions use the pure-Rust `libm` crate in both builds; the `**` operator still uses QuickJS's C `pow` and can differ in the last bit. `pkg-node/` and `pkg-scenario-node/` are their Node builds. Building the scenario package requires clang with the wasm32 target (QuickJS is C).

`pnpm test:scenario-equivalence` runs the example scenarios and a few failing ones through the CLI and through `pkg-scenario-node` with a fixed and a seeded pseudo-random sequence of slice budgets and requires identical outcome JSON and UART0 output (the CLI's stdout against the bridge's streamed UART), then compares compile diagnostics for rejected TypeScript. For Ethernet, the UI's pcap must match the CLI's `--pcap` byte for byte. Frames from an interactive session must match those from replay. The cases include deep recursion, a sweep of `Math` functions, and smoke runs on Pico 2, both XIAO boards, Nucleo-F411RE, Nucleo-F446RE, Nucleo-L476RG, Nucleo-G071RB, Nucleo-H743ZI2, Nucleo-H753ZI, and Blue Pill. The two embassy-net cases use only the seeded schedule. The script builds the fixtures with the ARM/AVR toolchains, the embassy-net firmware with Cargo (`thumbv7em-none-eabihf`), and the CLI with `cargo run --release` (set `MIMOP_BIN` to reuse a built `mimop`).
