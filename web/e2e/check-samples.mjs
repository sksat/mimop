// Exercise the published ELFs with the same UART input a browser user sends.
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import assert from "node:assert/strict";
import test from "node:test";

function run(command, board, id, ticks, ...args) {
  return execFileSync(process.env.MIMOP_BIN ?? "../target/release/mimop", [
    command, `public/firmware/${id}.elf`, "--board", board, "--timeout", `${ticks}tick`,
    ...args,
  ], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
}

for (const [board, pin, period] of [
  ["nucleo-f411re", 5, 4_800_000],
  ["nucleo-f446re", 5, 54_000_000],
  ["nucleo-l476rg", 5, 1_200_000],
  ["blue-pill", 45, 2_400_000],
  ["nrf52840-dk", 13, 32_000_000],
  ["xiao-nrf52840", 26, 32_000_000],
  ["nucleo-h743zi2", 16, 640_000],
]) {
  test(`${board} Embassy blink`, () => {
    const mask = 2 ** pin;
    for (const [i, level] of [mask, 0, mask].entries()) {
      run("check", board, `embassy-${board}-blink`, (i + 0.5) * period,
        "--expect-no-halt", "--assert", `(gpio_oe & ${mask}) == ${mask}`,
        "--assert", `(gpio_out & ${mask}) == ${level}`);
    }
  });
}

test("nrf52840-dongle blink", () => {
  // The LED is active low and starts on. It changes every 32 million ticks.
  for (const [i, level] of [0, 64, 0].entries()) {
    run("check", "nrf52840-dongle", "nrf52840-dongle-blink", (i + 0.5) * 32_000_000,
      "--expect-no-halt", "--assert", "(gpio_oe & 64) == 64",
      "--assert", `(gpio_out & 64) == ${level}`);
  }
});

function uart(board, id, ticks, input, expected) {
  test(`${board} ${id}`, t => {
    const args = [];
    if (input) {
      const dir = mkdtempSync(join(tmpdir(), "uart-"));
      t.after(() => rmSync(dir, { recursive: true }));
      const file = join(dir, "input.toml");
      writeFileSync(file, `version=1
[[event]]
tick=${ticks / 2}
uart=0
text=${JSON.stringify(input)}
baud=115200
`);
      args.push("--input", file);
    }
    assert.match(run("run", board, id, ticks, ...args), expected);
  });
}

uart("xiao-ch32x035", "xiao-ch32x035-blink-uart", 120_000, "Hi", /XIAO\s+Hi/);

for (const board of ["nucleo-f411re", "nucleo-g071rb"]) {
  uart(board, `embassy-${board}-usart`, 600_000, "Hi", /Hello Embassy World!\s+Hi/);
}
for (const board of ["pico", "xiao-rp2040"]) {
  uart(board, "embassy-rp2040-hello", 23_500_000, "", /embassy up.*tick 5 t=178ms.*done/s);
}
for (const board of ["pico", "pico2", "nucleo-f411re", "nucleo-h743zi2"]) {
  uart(board, `zephyr-${board}-shell`, 200_000_000, "kernel version\r", /Zephyr version 4\.5\.1/);
}
for (const board of ["pico", "nucleo-f411re"]) {
  uart(board, `zephyr-${board}-philosophers`, 200_000_000, "", /Philosopher [0-5] .*EATING/);
}
