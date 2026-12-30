// @ts-expect-error App tsconfig omits Node types. Vitest supplies them.
import { existsSync, readFileSync } from "node:fs";
import { expect, it } from "vitest";
import { EmulatorBridge } from "../bindings/pkg-node/mimop_wasm";
import { encodeShareFragment, decodeShareFragment } from "./share/link";
import { BOARD_MEMORY } from "./memory/regions";

for (const [board, sample] of [
  ["nrf52840-dk", "blink"], ["xiao-nrf52840", "blink"], ["nrf52840-dk", "button"],
] as const) {
  const path = `public/firmware/embassy-${board}-${sample}.elf`;
  it.skipIf(!existsSync(path))(`${board} ${sample} preserves inputs and LEDs across WASM restore`, async () => {
    const emu = new EmulatorBridge(board);
    const led = () => emu.led_mask() ?? Number(emu.led_red_on());
    try {
      emu.load_elf(readFileSync(path));
      emu.run_slice(100_000);
      expect(led()).toBe(0);
      emu.drive_gpio(47, 1);
      const link = await encodeShareFragment({ v: 2, board, state: emu.save_state(false), sample: `embassy-${board}-${sample}` });
      const saved = await decodeShareFragment(link);
      expect(saved.board).toBe(board);
      expect(BOARD_MEMORY[board].map(({ base, size }) => [base, size])).toEqual([[0, 1048576], [0x20000000, 262144]]);
      emu.drive_gpio(47, 0);
      if (sample === "button") emu.set_button("B1", true);
      emu.run_slice(sample === "blink" ? 32_000_000 : 100_000);
      expect(led()).toBe(1);
      if (sample === "button") {
        emu.set_button("B1", false);
        emu.run_slice(100_000);
        expect(led()).toBe(0);
      }
      expect(emu.has_defmt()).toBe(true);
      expect(emu.drain_rtt_string()).toContain(sample === "blink" ? "led on!" : "Button 1 pressed");
      emu.restore_state(saved.state!);
      expect(led()).toBe(0);
      expect(emu.current_tick()).toBe(100_000);
      expect(JSON.parse(emu.host_gpio_drives_json())).toEqual({ 47: "high" });
    } finally {
      emu.free();
    }
  });
}
