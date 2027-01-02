/**
 * Firmware and manifest are build outputs; sources and toolchains are authoritative.
 *
 *   node scripts/build-samples.mjs [ID...]
 *
 * With IDs, builds only those samples and keeps the other files.
 */
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFile,
  readdir,
  mkdtemp,
  mkdir,
  readFile,
  rm,
  writeFile,
} from "node:fs/promises";
import { existsSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { missing, checkPaths, checkDefmt } from "./sample-checks.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const output = path.join(root, "web/public/firmware");
const rp0 = "soc/rp2040/tests/firmware/";
const rp2 = "soc/rp2350/tests/firmware/";
const l476 = "board/nucleo-l476rg/tests/firmware/";
const h743 = "board/nucleo-h743zi2/tests/firmware/";
const g071 = "board/nucleo-g071rb/tests/firmware/";
const g071Freertos = "board/nucleo-g071rb/tests/firmware-freertos/";
const f103 = "board/blue-pill/tests/firmware/";
const f103Freertos = "board/blue-pill/tests/firmware-freertos/";
const freertos = "board/nucleo-f411re/tests/firmware-freertos/";
const kernel = "third_party/freertos-kernel/";
const avr = "soc/atmega328p/tests/firmware/";
const scenario = "cli/tests/fixtures/scenario/";

function f4Samples(board, prefix, script) {
  const firmware = `board/${board}/tests/firmware/`;
  const fixture = `board/${board}/tests/firmware-freertos/`;
  return [
    {
      id: `${prefix}-blink`,
      source: [firmware + "hello.s", firmware + script],
      recipe: "f4-asm",
      assemblerArgs: ["--defsym", "RELOAD=1000000"],
    },
    {
      id: `${prefix}-uart-irq`,
      source: [firmware + "irq_demo.s", firmware + script],
      recipe: "f4-asm",
    },
    ...(board === "nucleo-f411re" ? [{
      id: "nucleo-eeprom",
      source: ["web/samples/nucleo-eeprom/main.c", firmware + script],
      recipe: "f4-c",
    }] : []),
    {
      id: `${prefix}-freertos`,
      source: [
        ...["startup.S", "main.c", "board.c", "libc_min.c", "minimal.ld", "FreeRTOSConfig.h", "markers.h"].map((name) => freertos + name),
        ...["tasks.c", "list.c", "queue.c", "timers.c", "portable/GCC/ARM_CM4F/port.c", "portable/MemMang/heap_4.c"].map((name) => kernel + name),
        fixture + "spare_irq.h",
      ],
      recipe: "f4-freertos",
      fixture,
      license: "MPL-2.0 AND MIT",
    },
  ];
}

const freertosTargets = {
  "f4-freertos": {
    flags: ["-mcpu=cortex-m4", "-mthumb", "-mfpu=fpv4-sp-d16", "-mfloat-abi=hard"],
    required: "v7e-m+fp/hard", port: "ARM_CM4F",
    // F446 shares the F411 sources but needs its own spare_irq.h first.
    includes: item => [item.fixture ?? freertos, freertos],
  },
  "g071-freertos": {
    flags: ["-mcpu=cortex-m0plus", "-mthumb"],
    required: "v6-m/nofp", port: "ARM_CM0",
    includes: () => [g071Freertos],
  },
  "f103-freertos": {
    flags: ["-mcpu=cortex-m3", "-mthumb", "-mfloat-abi=soft"],
    required: "v7-m/nofp", port: "ARM_CM3",
    includes: () => [f103Freertos],
  },
};

const thumb6 = "thumbv6m-none-eabi";
const thumb7f = "thumbv7em-none-eabihf";

function embassy(board, target, bin) {
  const rp = board === "rp2040";
  const dir = `${rp ? "soc" : "board"}/${board}/tests/firmware-embassy`;
  const helper = ["nucleo-f446re", "nucleo-l476rg", "nucleo-h743zi2"].includes(board);
  const name = rp ? "hello" : bin === "blinky" ? "blink" : "usart";
  return {
    id: `embassy-${board}-${name}`,
    source: [`${dir}/Cargo.toml`, `${dir}/src/bin/${bin}.rs`, ...(helper ? [`${dir}/src/lib.rs`] : [])],
    recipe: "embassy", dir, target, bin,
    // The ported examples use Embassy's MIT option. Board helpers are mimop code.
    license: rp ? "MPL-2.0 AND MIT AND BSD-3-Clause" : helper ? "MPL-2.0 AND MIT" : "MIT",
  };
}

function nrfSample(board, bin) {
  const dir = "board/nrf52840-dk/tests/firmware-embassy";
  const button = bin === "button";
  return {
    id: `embassy-${board}-${button ? "button" : "blink"}`,
    source: [`${dir}/Cargo.toml`, `${dir}/src/bin/${bin}.rs`],
    recipe: "embassy", dir, target: thumb7f, bin, profile: "debug", defmt: true,
    license: "MPL-2.0 AND MIT AND BSD-3-Clause",
  };
}

function dongleAsmSample(bin) {
  const firmware = "board/nrf52840-dongle/tests/firmware/";
  return {
    id: `nrf52840-dongle-${bin}`,
    source: [firmware + `dongle-${bin}.s`, firmware + "nrf52840.ld"],
    recipe: "f4-asm",
  };
}

function zephyr(board, target, philosophers = false) {
  const app = philosophers ? "samples/philosophers" : "samples/subsys/shell/shell_module";
  const name = philosophers ? "philosophers" : "shell";
  return {
    id: `zephyr-${board}-${name}`,
    source: [`third_party/zephyr/${app}/src/main.c`],
    recipe: "zephyr", target, app,
    license: "Apache-2.0 AND BSD-3-Clause AND LicenseRef-picolibc AND (GPL-3.0-or-later WITH GCC-exception-3.1)",
  };
}

// Without git, buildGamePico skips the only sample that needs this.
const dmaCommit = spawnSync("git", ["rev-parse", ":third_party/dma-cpu"], { cwd: root, encoding: "utf8" }).stdout?.trim();
const catalog = [
  {
    id: "dma-cpu-gamepico",
    source: [`https://github.com/puhitaku/dma-cpu/tree/${dmaCommit}`, "third_party/pico-sdk/"],
    license: "MIT AND BSD-3-Clause",
    recipe: "gamepico",
  },
  {
    id: "xiao-ch32x035-blink-uart",
    source: ["soc/ch32x035/tests/firmware/xiao.rs", "soc/ch32x035/tests/firmware/Cargo.toml"],
    license: "MPL-2.0 AND MIT",
    recipe: "ch32",
  },
  {
    id: "rp2040-blink",
    source: [rp0 + "blink_toggle.s", rp0 + "minimal.ld"],
    recipe: "rp2040-asm",
  },
  {
    id: "rp2040-st7789",
    source: [rp0 + "st7789_offset.s", rp0 + "minimal.ld"],
    recipe: "rp2040-asm",
  },
  {
    id: "rp2040-ws2812",
    source: ["web/samples/rp2040-ws2812/scroll.c", scenario + "_startup.s", rp0 + "minimal.ld"],
    recipe: "rp2040-c",
  },
  {
    id: "rp2040-uart-echo",
    source: [
      rp0 + "uart_dual_echo.c",
      rp0 + "uart_dual_echo_startup.s",
      rp0 + "minimal.ld",
    ],
    recipe: "rp2040-c",
  },
  {
    id: "rp2350-blink",
    source: [rp2 + "blink_sio.s", rp2 + "minimal.ld"],
    recipe: "rp2350-asm",
  },
  {
    id: "rp2350-uart-hi",
    source: [rp2 + "uart_hi.s", rp2 + "minimal.ld"],
    recipe: "rp2350-asm",
  },
  {
    id: "uno-blink",
    source: [avr + "blink.S"],
    recipe: "avr",
  },
  {
    id: "nano-blink",
    source: [avr + "blink.S"],
    recipe: "avr",
  },
  {
    id: "uno-uart-hello",
    source: [avr + "uart_hello.S"],
    recipe: "avr",
  },
  {
    id: "nano-uart-hello",
    source: [avr + "uart_hello.S"],
    recipe: "avr",
  },
  ...f4Samples("nucleo-f411re", "nucleo", "f411.ld"),
  ...f4Samples("nucleo-f446re", "f446", "f446.ld"),
  {
    id: "l476-hello",
    source: ["hello.s", "l476.ld", "common.inc"].map(name => l476 + name),
    recipe: "l476-asm",
  },
  {
    id: "l476-uart-exti",
    source: ["exti.s", "l476.ld", "common.inc"].map(name => l476 + name),
    recipe: "l476-asm",
  },
  {
    id: "h743-hello",
    source: ["hello.s", "h743.ld", "common.inc"].map(name => h743 + name),
    recipe: "h743-asm",
  },
  {
    id: "h743-eth-ping",
    source: ["eth_ping.c", "h743.ld"].map(name => h743 + name),
    recipe: "h743-c",
  },
  {
    id: "h743-blink",
    source: ["clock400.s", "h743.ld", "clock.inc", "common.inc"].map(name => h743 + name),
    recipe: "h743-asm",
    assemblerArgs: ["--defsym", "BLINK_MS=250"],
  },
  {
    id: "h743-uart-exti",
    source: ["exti.s", "h743.ld", "common.inc"].map(name => h743 + name),
    recipe: "h743-asm",
  },
  {
    id: "g071-blink",
    source: [g071 + "hello.s", g071 + "g071.ld"],
    recipe: "g071-asm",
    assemblerArgs: ["--defsym", "RELOAD=4000000"],
  },
  {
    id: "g071-uart-exti",
    source: [g071 + "exti.s", g071 + "g071.ld"],
    recipe: "g071-asm",
  },
  {
    id: "g071-freertos",
    source: [
      ...["startup.s", "main.c", "board.c", "libc_min.c", "minimal.ld", "FreeRTOSConfig.h"].map((name) => g071Freertos + name),
      ...["tasks.c", "list.c", "queue.c", "timers.c", "portable/GCC/ARM_CM0/port.c", "portable/GCC/ARM_CM0/portasm.c", "portable/MemMang/heap_4.c"].map((name) => kernel + name),
    ],
    recipe: "g071-freertos",
    license: "MPL-2.0 AND MIT AND (GPL-3.0-or-later WITH GCC-exception-3.1)",
  },
  {
    id: "bluepill-blink",
    source: [f103 + "hello.s", f103 + "f103.ld", f103 + "common.inc"],
    recipe: "f103-asm",
    assemblerArgs: ["--defsym", "RELOAD=1999999"],
  },
  {
    id: "bluepill-uart-irq",
    source: [f103 + "irq_demo.s", f103 + "f103.ld", f103 + "common.inc"],
    recipe: "f103-asm",
  },
  {
    id: "bluepill-adc",
    source: [f103 + "adc_monitor.s", f103 + "f103.ld", f103 + "common.inc"],
    recipe: "f103-asm",
  },
  {
    id: "bluepill-freertos",
    source: [
      ...["startup.s", "main.c", "board.c", "libc_min.c", "minimal.ld", "FreeRTOSConfig.h", "markers.h"].map((name) => f103Freertos + name),
      ...["tasks.c", "list.c", "queue.c", "timers.c", "portable/GCC/ARM_CM3/port.c", "portable/MemMang/heap_4.c"].map((name) => kernel + name),
    ],
    recipe: "f103-freertos",
    license: "MPL-2.0 AND MIT",
  },
  nrfSample("nrf52840-dk", "dk-blinky"),
  dongleAsmSample("blink"),
  dongleAsmSample("uart"),
  nrfSample("xiao-nrf52840", "xiao-blinky"),
  nrfSample("nrf52840-dk", "button"),
  embassy("nucleo-f411re", thumb7f, "blinky"),
  embassy("nucleo-f446re", thumb7f, "blinky"),
  embassy("nucleo-l476rg", thumb7f, "blinky"),
  embassy("blue-pill", "thumbv7m-none-eabi", "blinky"),
  embassy("nucleo-h743zi2", thumb7f, "blinky"),
  embassy("nucleo-f411re", thumb7f, "usart"),
  embassy("nucleo-g071rb", thumb6, "usart"),
  embassy("rp2040", thumb6, "embassy_hello"),
  ...["rp2040", "rp2350"].map(chip => ({
    ...embassy("rp2040", chip === "rp2040" ? thumb6 : "thumbv8m.main-none-eabihf", "usb_serial"),
    id: `embassy-${chip}-usb-serial`, profile: "debug", rp235xa: chip === "rp2350",
  })),
  zephyr("pico", "rpi_pico"),
  zephyr("pico2", "rpi_pico2/rp2350a/m33"),
  zephyr("nucleo-f411re", "nucleo_f411re"),
  zephyr("nucleo-h743zi2", "nucleo_h743zi"),
  zephyr("pico", "rpi_pico", true),
  zephyr("nucleo-f411re", "nucleo_f411re", true),
  {
    id: "press",
    source: ["examples/press/press.c", scenario + "_startup.s", rp0 + "minimal.ld"],
    recipe: "rp2040-c",
  },
  ...["ping", "pong"].map(name => ({
    id: `uart-${name}`, project: "uart-ping-pong",
    source: [`examples/uart-ping-pong/${name}.c`, scenario + "_startup.s", rp0 + "minimal.ld", "examples/uart-ping-pong/link.h"],
    recipe: "rp2040-c",
  })),
  ...["ping", "pong"].map(name => ({
    id: `eth-${name}`, project: "ethernet-ping-pong",
    source: ["eth_ping.c", "h743.ld"].map(name => h743 + name),
    recipe: "h743-c",
    compilerArgs: [name === "pong" ? "-DANSWER" : "-DREPEAT"],
  })),
  // Firmware paired with the scenario examples; listed last so the
  // general-purpose samples stay first in the picker.
  ...["s1", "s2", "s3", "s6", "s7"].map(name => ({
    id: `scenario-${name}`,
    source: [scenario + `${name}.c`, scenario + "_startup.s", rp0 + "minimal.ld"],
    recipe: "rp2040-c",
  })),
  {
    id: "scenario-uno",
    source: [scenario + "uno.S"],
    recipe: "avr",
  },
];

const cargoHome = path.resolve(process.env.CARGO_HOME || path.join(homedir(), ".cargo"));
const roots = [homedir(), cargoHome, root];
const sampleTarget = path.resolve(process.env.CARGO_TARGET_DIR || path.join(root, "target/web-embassy"));

function buildEmbassy({ id, dir, target, bin, rp235xa, profile = "release" }) {
  const lib = spawnSync("rustc", ["--print", "target-libdir", "--target", target], { encoding: "utf8" });
  if (lib.status !== 0 || !existsSync(lib.stdout.trim())) {
    missing(`${id}: missing Rust target ${target}. Run rustup target add ${target}`);
    return;
  }
  // Append to each fixture's linker scripts instead of overriding its rustflags.
  const flags = [...roots.map(prefix => `--remap-path-prefix=${prefix}=.`), "-C", "link-arg=--nmagic"];
  if (rp235xa) flags.push("-C", "link-arg=-Tlink.x");
  run("cargo", ["build", "-j4", "--locked", ...(profile === "debug" ? [] : ["--release"]), "--target-dir", sampleTarget,
    ...(rp235xa ? ["--target", target, "--no-default-features", "--features", "rp235xa"] : []),
    ...(bin === "usb_serial" ? ["--config", 'profile.dev.opt-level="s"'] : []),
    "--bin", bin, "--config", `target.${target}.rustflags=${JSON.stringify(flags)}`],
    { cwd: path.join(root, dir) });
  return path.join(sampleTarget, target, profile, bin);
}

// Use the upstream committed LLVM IR to avoid a dependency on the host
// clang version. Extract the exact commit without modifying the checkout.
function buildGamePico() {
  const repo = path.join(root, "third_party/dma-cpu");
  const sdk = path.join(root, "third_party/pico-sdk");
  const tools = ["go", "git", "tar", "cmake", "ninja", "arm-none-eabi-g++"];
  const absent = tools.filter(tool => spawnSync(tool, [tool === "go" ? "version" : "--version"]).status !== 0);
  if (absent.length) {
    missing(`dma-cpu-gamepico: install ${absent.join(", ")}`);
    return;
  }
  if (!existsSync(path.join(sdk, "pico_sdk_init.cmake")) || !existsSync(path.join(repo, "go.mod"))) {
    missing("dma-cpu-gamepico: run git submodule update --init third_party/dma-cpu third_party/pico-sdk");
    return;
  }
  const archive = path.join(temp, "dma-cpu.tar");
  run("git", ["-C", repo, "archive", "-o", archive, dmaCommit, "host", "target", "go.mod", "examples"]);
  run("tar", ["-xf", archive, "-C", temp]);
  const options = { cwd: temp, env: {
    ...process.env, PICO_SDK_PATH: sdk, GOTOOLCHAIN: "local", GOPROXY: "off",
    CFLAGS: `-ffile-prefix-map=${sdk}=pico-sdk -ffile-prefix-map=${temp}=.`,
  }};
  run("go", ["run", "./host/cmd/dmxgen", "-board", "gamepico", "-o", "target/firmware/generated/images.h"], options);
  run("cmake", ["-S", "target/firmware", "-B", "build", "-G", "Ninja",
    "-DPICO_BOARD=pico", "-DHIL_BOARD=gamepico", "-DHIL_DEV_TESTS=OFF",
    "-DHIL_GAME_BLOBS=ON", "-DPICO_NO_PICOTOOL=1"], options);
  run("ninja", ["-j4", "-C", "build"], options);
  return path.join(temp, "build/dma_hil.elf");
}

function buildZephyr({ id, target, app }) {
  // Use the kernel timer on H743 because DWT lock registers are not modelled.
  const options = target === "nucleo_h743zi" ? ["-DCONFIG_THREAD_RUNTIME_STATS_USE_TIMING_FUNCTIONS=n"] : [];
  const result = spawnSync("cargo", ["run", "--locked", "--quiet", "-p", "mimop-testkit",
    "--example", "zephyr_image", "--", target, app, ...options], { cwd: root, encoding: "utf8" });
  if (result.error?.code === "ENOENT") {
    missing(`${id}: install Rust and Cargo with rustup to build the Zephyr helper`);
    return;
  }
  if (result.status === 77) {
    missing(`${id}: ${result.stderr.trim()}`);
    return;
  }
  if (result.status !== 0) throw result.error ?? Error(result.stderr);
  return result.stdout.trim();
}

function run(tool, args, options) {
  const result = spawnSync(tool, args, { ...options, encoding: "utf8" });
  if (result.error?.code === "ENOENT") {
    throw Error(
      `Missing tool: ${tool}. Install the ARM and AVR toolchains before building samples.`,
    );
  }
  if (result.status !== 0) {
    throw Error(`${tool} failed: ${result.stderr || result.stdout}`);
  }
  return result.stdout;
}

function hasLoadableCode(bytes) {
  if (bytes.toString("ascii", 1, 4) !== "ELF") return false;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const elfClass = bytes[4];
  const littleEndian = bytes[5] === 1;
  if ((elfClass !== 1 && elfClass !== 2) || (bytes[5] !== 1 && bytes[5] !== 2)) {
    return false;
  }
  const headerOffset = elfClass === 1 ? 28 : 32;
  const entrySizeOffset = elfClass === 1 ? 42 : 54;
  const countOffset = elfClass === 1 ? 44 : 56;
  if (bytes.length < countOffset + 2) return false;
  const programOffset = elfClass === 1
    ? view.getUint32(headerOffset, littleEndian)
    : Number(view.getBigUint64(headerOffset, littleEndian));
  const entrySize = view.getUint16(entrySizeOffset, littleEndian);
  const count = view.getUint16(countOffset, littleEndian);
  const fileSizeOffset = elfClass === 1 ? 16 : 32;
  if (entrySize < fileSizeOffset + (elfClass === 1 ? 4 : 8)) return false;
  for (let i = 0; i < count; i += 1) {
    const entry = programOffset + i * entrySize;
    if (!Number.isSafeInteger(entry) || entry + entrySize > bytes.length) {
      return false;
    }
    if (view.getUint32(entry, littleEndian) !== 1) continue;
    const size = elfClass === 1
      ? view.getUint32(entry + fileSizeOffset, littleEndian)
      : view.getBigUint64(entry + fileSizeOffset, littleEndian);
    if (size > 0) return true;
  }
  return false;
}

const toolNames = [
  "arm-none-eabi-as",
  "arm-none-eabi-gcc",
  "arm-none-eabi-ld",
  "clang",
];
const toolchains = Object.fromEntries(
  toolNames.map((tool) => {
    const version = run(tool, ["--version"]).split("\n")[0];
    console.log(`${tool}: ${version}`);
    return [tool, version];
  }),
);

const temp = await mkdtemp(path.join(tmpdir(), "mimop-samples-"));
try {
  await mkdir(output, { recursive: true });
  const samples = [];
  const only = process.argv.slice(2);
  const unknown = only.filter((id) => !catalog.some((item) => item.id === id));
  if (unknown.length) throw Error(`unknown sample: ${unknown.join(", ")}`);
  const built = only.length
    ? JSON.parse(await readFile(path.join(output, "manifest.json"), "utf8")).samples
    : [];
  for (const item of catalog) {
    const { id, source, recipe } = item;
    if (only.length && !only.includes(id)) {
      const kept = built.find((sample) => sample.id === id);
      if (kept) {
        const { file, size, sha256 } = kept;
        samples.push({ id, source, license: item.license ?? "MPL-2.0", file, size, sha256 });
      }
      continue;
    }
    const target = freertosTargets[recipe];
    const elf = path.join(temp, `${id}.elf`);
    const src = source.map((file) => path.join(root, file));
    const obj = path.join(temp, `${id}.o`);
    const file = `${id}.elf`;
    const published = path.join(output, file);
    if (target && !existsSync(path.join(root, kernel, "tasks.c"))) {
      missing(`${id}: run git submodule update --init third_party/freertos-kernel`);
      await rm(published, { force: true });
      continue;
    }
    let image = elf;
    if (recipe === "ch32") {
      const arch = "riscv32imc-unknown-none-elf";
      if (!existsSync(path.join(root, "third_party/ch32-hal/Cargo.toml"))) {
        missing(`${id}: run git submodule update --init third_party/ch32-hal`);
        await rm(published, { force: true });
        continue;
      }
      run("cargo", ["build", "-j4", "--locked", "--target", arch,
        "--target-dir", path.join(root, "target"), "--bin", "xiao"], { cwd: path.dirname(src[0]) });
      image = path.join(root, "target", arch, "debug", "xiao");
    } else if (recipe === "embassy" || recipe === "zephyr" || recipe === "gamepico") {
      image = recipe === "gamepico" ? buildGamePico() : recipe === "embassy" ? buildEmbassy(item) : buildZephyr(item);
      if (!image) {
        await rm(published, { force: true });
        continue;
      }
    } else if (recipe === "avr") {
      run("clang", [
        "--target=avr",
        "-mmcu=atmega328p",
        "-nostdlib",
        "-Wl,-e,__start",
        src[0],
        "-o",
        elf,
      ]);
    } else if (recipe === "h743-c") {
      run("arm-none-eabi-gcc", ["-mcpu=cortex-m7", "-mthumb", "-nostdlib", "-ffreestanding", "-Os",
        "-Wl,--build-id=none", ...(item.compilerArgs ?? []), "-T", src[1], src[0], "-o", elf]);
    } else if (recipe === "f4-c") {
      run("arm-none-eabi-gcc", ["-mcpu=cortex-m4", "-mthumb", "-nostdlib", "-ffreestanding", "-Os",
        "-Wl,--build-id=none", "-T", src[1], src[0], "-o", elf]);
    } else if (recipe === "rp2040-c") {
      const startup = path.join(temp, `${id}-startup.o`);
      run("arm-none-eabi-as", [
        "-mcpu=cortex-m0plus",
        "-mthumb",
        src[1],
        "-o",
        startup,
      ]);
      run("arm-none-eabi-gcc", [
        "-mcpu=cortex-m0plus",
        "-mthumb",
        "-nostdlib",
        "-ffreestanding",
        "-Os",
        "-I",
        path.join(root, scenario),
        "-c",
        src[0],
        "-o",
        obj,
      ]);
      run("arm-none-eabi-ld", ["-T", src[2], startup, obj, "-o", elf]);
    } else if (target) {
      const { flags, required } = target;
      const multilib = run("arm-none-eabi-gcc", [...flags, "-print-multi-directory"]).trim();
      if (!multilib.endsWith(required)) throw Error(`missing ARM ${required} multilib`);
      const includes = target.includes(item);
      const port = path.join(root, kernel, "portable/GCC", target.port);
      const sources = src.filter((file) => /\.[cSs]$/.test(file));
      const objects = sources.map((_, index) => path.join(temp, `${id}-${index}.o`));
      for (const [index, file] of sources.entries()) {
        run("arm-none-eabi-gcc", [...flags, "-Os", "-ffreestanding", "-nostdlib", "-c", `-ffile-prefix-map=${root}=.`, ...includes.flatMap((dir) => ["-I", path.join(root, dir)]), "-I", path.join(root, kernel, "include"), "-I", port, file, "-o", objects[index]]);
      }
      run("arm-none-eabi-gcc", [...flags, "-nostdlib", "-T", src[4], ...objects, "-lgcc", "-o", elf]);
    } else {
      const cpu = {
        "rp2040-asm": "cortex-m0plus",
        "rp2350-asm": "cortex-m33",
        "h743-asm": "cortex-m7",
        "f4-asm": "cortex-m4",
        "l476-asm": "cortex-m4",
        "g071-asm": "cortex-m0plus",
        "f103-asm": "cortex-m3",
      }[recipe];
      const args = [`-mcpu=${cpu}`, "-mthumb", ...(item.assemblerArgs ?? [])];
      if (recipe === "rp2350-asm" || recipe === "f103-asm" || recipe === "h743-asm" || recipe === "l476-asm") args.push("-I", path.dirname(src[0]));
      run("arm-none-eabi-as", [...args, src[0], "-o", obj]);
      run("arm-none-eabi-ld", ["-T", src[1], obj, "-o", elf]);
    }

    const strip = recipe === "ch32" ? "llvm-strip" : recipe === "avr" ? "avr-strip" : "arm-none-eabi-strip";
    run(strip, ["--strip-debug", ...(image === elf ? [] : ["--keep-section=.defmt", "-o", elf]), image]);
    const bytes = await readFile(elf);
    checkPaths(bytes, roots);
    if (item.defmt) checkDefmt(bytes);
    if (!hasLoadableCode(bytes)) {
      throw Error(`${id}.elf has no nonempty PT_LOAD segment`);
    }
    await copyFile(elf, published);
    samples.push({
      id,
      file,
      size: bytes.length,
      sha256: createHash("sha256").update(bytes).digest("hex"),
      license: item.license ?? "MPL-2.0",
      source,
    });
  }
  // One project per board, including variants sharing the same firmware.
  const projects = path.join(root, "web/samples");
  for (const sample of samples) {
    const example = catalog.find(({ id }) => id === sample.id)?.project ?? sample.id;
    if (existsSync(path.join(root, "examples", example, "mimop.toml"))) {
      await copyFile(path.join(output, sample.file), path.join(root, "examples", example, sample.file));
      sample.projects = [`../../examples/${example}/mimop.toml`];
      continue;
    }
    const dir = path.join(projects, sample.id);
    const entries = await readdir(dir, { withFileTypes: true });
    const variants = entries.some(entry => entry.name === "mimop.toml")
      ? [sample.id]
      : entries.filter(entry => entry.isDirectory()).map(entry => sample.id + "/" + entry.name).sort();
    if (!variants.length) throw Error("Missing project for " + sample.id);
    sample.projects = [];
    for (const variant of variants) {
      const manifest = variant + "/mimop.toml";
      await readFile(path.join(projects, manifest));
      await copyFile(path.join(output, sample.file), path.join(projects, variant, sample.file));
      sample.projects.push(manifest);
    }
  }
  await writeFile(
    path.join(output, "manifest.json"),
    `${JSON.stringify({ version: 1, toolchains, samples }, null, 2)}\n`,
  );
} finally {
  await rm(temp, { recursive: true, force: true });
}
