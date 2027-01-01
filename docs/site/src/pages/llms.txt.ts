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
  boards: "Pinouts, LEDs, buttons and serial ports of each board",
  mcu: "What works and what does not, for each MCU and peripheral",
};

export const GET: APIRoute = async ({ site }) => {
  const entries = new Map((await getCollection("docs")).map((entry) => [entry.id, entry]));
  const missing = [...entries.keys()].filter((id) => id !== "ja" && !(id in PAGES));
  if (missing.length) throw new Error(`llms.txt has no description of ${missing}`);
  const lines = Object.entries(PAGES).map(
    ([id, description]) => `- [${entries.get(id)!.data.title}](${new URL(markdownPath(id), site)}): ${description}`,
  );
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
