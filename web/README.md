# Web frontend

The source of mimop's [browser client](../docs/browser.md). The emulator is the Rust
workspace compiled to WebAssembly and runs in a Web Worker. The user interface is written in
React and TypeScript and built with Vite.

| Path | Contents |
|---|---|
| `bindings/` | The `mimop-wasm` crate and `build-wasm.sh`, which compiles it |
| `src/` | The React app and workers, including the board adapter, pin panels, viewport and wiring |
| [`packages/component-view/`](packages/component-view/README.md) | React library `@sksat/mimop-component-view` for boards, pins, thumbnails and external components |
| `packages/component-view/demo/` | Standalone gallery for all drawings and controls |
| `samples/` | The sample projects, one `mimop.toml` each |
| `scripts/` | Builds of the samples and the board pictures, comparison with the CLI |
| `e2e/`, `component-test/` | Playwright tests, and pages that show a single board |
| `deploy/` | Cloudflare configuration and response headers |

## Develop

You need:

- Rust, as set in `rust-toolchain.toml`
- [wasm-pack](https://github.com/rustwasm/wasm-pack) 0.15
- clang with the wasm32 target
- Node.js 26 or later and pnpm 12

From the root of the repository:

```sh
./web/bindings/build-wasm.sh          # --debug builds faster but runs slower
cd web
pnpm install --frozen-lockfile
pnpm dev                              # http://localhost:5173
pnpm demo                             # component gallery, no WASM build required
```

Run `build-wasm.sh` again after a change to a Rust crate. Vite then reloads the page.

For drawing changes, open `/packages/component-view/demo/` on the Vite server. The production
build has only the app entry. To regenerate a board picture with Chromium and ImageMagick,
run `node scripts/board-images.mjs http://localhost:5173 pico` while the server is running.

## Component library

The workspace resolves `@sksat/mimop-component-view` to `src/workspace.ts` inside
`packages/component-view/`. Vite reads the sources directly during development.
Keep app-only helpers in that module. Code that the emulator worker loads imports
`@sksat/mimop-component-view/data`, which has the board data without React. The public API is defined in `src/index.ts`.

The app uses `headerPins`, `pinLabel`, `adcChannelGpio` and `adcChannelLabel` for pin lookup.
It passes connection marks through `marks` and draws wires itself. `ViewOptionsSlot` lets
the host place the pinout controls in a separate toolbar.

### Add a board

1. Write tests in `packages/component-view/src/board/` for the pin mapping, indicator states and input callbacks. Register the ID and display name in `catalog.ts` and any dedicated button pins in `BOARD_ART_BUTTONS`.
2. Add artwork in `packages/component-view/src/board/assets/` or draw it in JSX. Reuse `BoardRenderer` for a board with pin columns. Map physical pins to GPIO numbers and update `boardPins.ts` and `pinLabel.ts` for the header and label lookups.
3. Route the ID in `Board.tsx`. Add a thumbnail in `BoardPicture.tsx` or extend the SVG snapshot cases in `thumbnails.test.tsx` and run `pnpm exec vitest run thumbnails -u` from `web/`.
4. Update the gallery spec and check both themes. Run `pnpm test` and `pnpm exec playwright test component-view.spec.ts`. Keep emulator support, UART counts, input conversion and persistence in the app.

### Check the distribution

Run `pnpm test:component-package` from `web/` with pnpm 10 after installing workspace dependencies.
The check packs the package, installs the tarball offline in a temporary project outside the
repository, renders every board in Node, type-checks the README examples and builds them with Vite.

Maintainers prepare releases locally. From `web/packages/component-view/`, run `pnpm pack`
and inspect the tarball. Use the pnpm-generated tarball for publication. The prepack script
builds the library and pnpm applies `publishConfig.exports` to point consumers at `dist/`.
Keep the packaged LICENSE in sync with the repository root.

## Samples

`pnpm build:samples` compiles the samples and writes them to `public/firmware/`, which Git
ignores. Without them the page works but has nothing to choose from. A sample whose tools or
sources are missing is skipped. In CI that is an error.

| Samples | Need |
|---|---|
| Small assembly and C programs | `arm-none-eabi-gcc`, clang with the AVR target, `avr-ld`, `llvm-strip` |
| Embassy, XIAO CH32X035 | The Rust targets below, `third_party/ch32-hal` |
| FreeRTOS | `third_party/freertos-kernel` |
| DMA Pico game console | `third_party/dma-cpu` and `third_party/pico-sdk`, Go 1.26 or later, CMake, Ninja |
| Zephyr | `third_party/zephyr` and `third_party/zephyr-modules`, the Zephyr SDK, CMake, Ninja, gperf, dtc |

To build all of them, run this in the root of the repository:

```sh
git submodule update --init third_party/ch32-hal third_party/freertos-kernel \
    third_party/dma-cpu third_party/pico-sdk third_party/zephyr third_party/zephyr-modules
rustup target add thumbv6m-none-eabi thumbv7m-none-eabi thumbv7em-none-eabihf riscv32imc-unknown-none-elf
cargo fetch --locked --manifest-path soc/ch32x035/tests/firmware/Cargo.toml --target riscv32imc-unknown-none-elf
scripts/zephyr-sdk.sh
export MIMOP_ZEPHYR_SDK="${XDG_CACHE_HOME:-$HOME/.cache}/mimop/zephyr-sdk-1.0.1"
python3 -m venv target/zephyr-venv
export MIMOP_ZEPHYR_PYTHON="$PWD/target/zephyr-venv/bin/python"
"$MIMOP_ZEPHYR_PYTHON" -m pip install -r scripts/zephyr-requirements.txt
pnpm -C web build:samples
```

To run each of them with the CLI and check its output:

```sh
cargo build --release --locked -p mimop-cli
(cd web && node e2e/check-samples.mjs)
```

## Test

```sh
pnpm lint
pnpm test                             # Vitest
pnpm exec playwright install chromium # once
pnpm test:e2e                         # Playwright
pnpm test:scenario-equivalence        # scenarios give the same result as with the CLI
```

Playwright starts its own server on port 5199; `MIMOP_E2E_PORT` changes that. The tests load
firmware of the Rust test suites, so build it first:

```sh
make -C ../soc/rp2040/tests/firmware
```

The RTT and defmt tests are skipped unless `cargo build --release` has been run in
`soc/rp2040/tests/firmware-rtt` and `firmware-defmt`.

## Build and deploy

`pnpm build` writes a static site to `dist/`, and `pnpm preview` serves it on
<http://localhost:4173>. The site needs no special response headers.

The documentation at `/docs/` is a separate Starlight site. It shows the README and `docs/*.md`
as they are in the repository. Run it in `docs/site`:

```sh
npm ci
npm run dev
```

`npm run build` also checks every link between the pages. Add a new document to `sidebar` in
`docs/site/astro.config.mjs`.

CI builds the client and the documentation once, tests them and stores them as the artifact `site`. After every
other job has passed on `main`, the `deploy` job of `ci.yml` deploys that artifact to
<https://mimop.dev>. The `preview` job deploys it to a separate URL for each pull request.
[docs/RELEASING.md](../docs/RELEASING.md) describes the accounts and permissions. To check the
Cloudflare configuration without an account, run this after `pnpm build`:

```sh
cd deploy
npm ci
npm run check
```

If you redistribute a build, include the licenses of its dependencies: build with
`VITE_THIRD_PARTY_LICENSES=1`, which adds the "Licenses" link, and write the file with
`python3 scripts/third_party_licenses.py web web/dist/THIRD-PARTY-LICENSES.txt` in the root of the
repository. This needs `cargo-about` and the sources of all samples.

## WebAssembly packages

`build-wasm.sh` produces four packages in `bindings/`:

| Package | Contents |
|---|---|
| `pkg/` | The emulator, for the browser |
| `pkg-scenario/` | The emulator with the TypeScript scenario engine. The page loads it when a scenario is run |
| `pkg-node/`, `pkg-scenario-node/` | The same for Node.js, used by the tests |

The scenario engine is the one of the CLI, with two differences:

- The stack of a script is limited to 64 KiB instead of 1 MiB, so deep recursion fails
  earlier. A larger limit would overflow the stack of the WebAssembly host first.
- `**` can differ in the last bit. The functions of `Math` use the same Rust
  implementation in both.

RTT is not read while a scenario runs, because reading changes the target's memory. The output
appears afterwards, except for what no longer fitted into the target's buffer.

## Share links

A share link holds everything in the URL fragment:

```text
#v=1&board=pico&sample=rp2040-blink&speed=0.5
#v=1&board=pico&elf=<ELF>&name=blink.elf&speed=unlimited
#v=2&board=pico&sample=rp2040-blink&st=<state>&speed=unlimited
#v=3&board=pico&sample=rp2040-blink&mmio=lenient&boot=rom&rom=<SHA-256>&speed=unlimited
```

| Parameter | Meaning |
|---|---|
| `v` | `1` for firmware with default settings, `2` with a state, `3` with components or with boot or MMIO settings |
| `board` | Board |
| `sample` | Bundled sample. Not together with `elf` |
| `elf`, `name` | ELF file and its displayed name |
| `st` | State (`v=2`). It already contains the boot and MMIO settings, the components and the inputs |
| `scn` | Scenario source |
| `speed` | `0.1`, `0.5`, `1`, `2` or `unlimited` |
| `adc` | Voltages of the ADC inputs (`v=1` and `3`) |
| `component` | A component (`v=3`), repeated in the order of connection |
| `layout` | Positions of the board and the components |
| `mmio` | `lenient` (`v=3`) |
| `boot`, `rom` | `rom`, and the SHA-256 of the image (`v=3`). The page asks for the image, which is never part of a link |

`elf`, `st` and `scn` are compressed with raw deflate and encoded as base64url. The limits are:

| | Encoded | Decompressed |
|---|--:|--:|
| `elf` | 32 KiB | 1 MiB |
| `st` | 40 KiB | 8 MiB |
| `scn` | 16 KiB | 64 KiB |
| Whole fragment | 48 KiB | |

A link never starts anything. Opening it does not change the saved default board or scenario
draft. Unknown parameters are ignored and reported; duplicated ones are rejected.
Names are reduced to `[A-Za-z0-9._-]`.
