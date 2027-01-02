// https://llmstxt.org
import type { APIRoute } from "astro";
import { getCollection } from "astro:content";
import { markdownPath } from "../repository.mjs";

const PAGES = {
  index: "What mimop is, installation, supported MCUs and their features, speed, the command line",
  agents: "Start here to run firmware from a coding agent: commands by task, exit status, common mistakes",
  testing: "Checks, cargo test, the Rust library, timed input, faults, TypeScript scenarios",
  debugging: "Traces, GDB, probe-rs, coverage, profiles, saved states, boot ROMs",
  connecting: "UART, components, I2C and SPI devices, USB serial, Ethernet",
  projects: "The keys of mimop.toml",
  "running-applications": "Zephyr, F Prime, C2A, Hubris",
  browser: "The browser client and mimop serve",
  boards: "The boards with their `--board` names and MCUs",
  "boards/raspberry-pi": "Pico and Pico 2 compared, and the RUN, 3V3_EN and VSYS pins",
  "boards/custom": "How to define a board in TOML or Rust",
  mcu: "The MCUs, instruction timing, sleep modes",
  "mcu/raspberry-pi": "RP2040 and RP2350 compared: USB, boot, GPIO, serial, flash, DMA, PIO, sleep",
  "mcu/stm32": "The STM32 chips compared: timers, serial, ADC, flash, DMA, memory",
};

/** The pages of single boards and chips, and of the other series, follow one pattern each. */
function description(id: string): string | undefined {
  if (id in PAGES) return PAGES[id as keyof typeof PAGES];
  if (id.startsWith("boards/")) return "Pinout, LEDs, buttons, serial ports";
  if (id.startsWith("mcu/")) return "What works and what does not, limits, datasheets";
}

export const GET: APIRoute = async ({ site }) => {
  const entries = new Map((await getCollection("docs")).map((entry) => [entry.id, entry]));
  const missing = [...entries.keys()].filter((id) => id !== "ja" && !description(id));
  if (missing.length) throw new Error(`llms.txt has no description of ${missing}`);
  const order = Object.keys(PAGES);
  const rank = (id: string) => order.indexOf(id in PAGES ? id : id.split("/")[0]);
  const lines = [...entries.keys()]
    .filter((id) => id !== "ja")
    .sort((a, b) => rank(a) - rank(b) || a.localeCompare(b))
    .map((id) => `- [${entries.get(id)!.data.title}](${new URL(markdownPath(id), site)}): ${description(id)}`);
  return new Response(`# mimop

> mimop runs microcontroller firmware without hardware, from the command line, in the browser and in
> tests. Every run is deterministic. It emulates the RP2040, RP2350, ATmega328P, CH32X035, nRF52840
> and several STM32 chips, and the boards that carry them.

## Documentation

${lines.join("\n")}

## Optional

- [All pages in one file](${new URL("/docs/llms-full.txt", site)})
- [Source](https://github.com/sksat/mimop)
`);
};
