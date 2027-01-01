import { describe, expect, it } from "vitest";
import { peekStateEnvelope, StateEnvelopeError } from "./stateEnvelope";
import { stateEnvelope } from "./stateEnvelopeFixture";

describe("peekStateEnvelope", () => {
  it.each([
    ["rp-pico", "pico"],
    ["rp-pico2", "pico2"],
    ["xiao-rp2040", "xiao-rp2040"],
    ["xiao-rp2350", "xiao-rp2350"],
    ["xiao-ch32x035", "xiao-ch32x035"],
    ["nrf52840-dk", "nrf52840-dk"], ["nrf52840-dongle", "nrf52840-dongle"],
    ["xiao-nrf52840", "xiao-nrf52840"],
    ["arduino-uno", "arduino-uno"],
    ["arduino-nano", "arduino-nano"],
    ["nucleo-f411re", "nucleo-f411re"],
    ["nucleo-l476rg", "nucleo-l476rg"],
    ["nucleo-f446re", "nucleo-f446re"],
    ["nucleo-g071rb", "nucleo-g071rb"],
    ["nucleo-h743zi2", "nucleo-h743zi2"],
    ["nucleo-h753zi", "nucleo-h753zi"],
    ["blue-pill", "blue-pill"],
    ["future", null],
  ])("maps %s", (id, board) => {
    expect(peekStateEnvelope(stateEnvelope(id))).toMatchObject({ stateId: id, board, codec: 1, fingerprint: "ab".repeat(32), storedLen: 1, decompressedLen: 1 });
  });
  it("reads codec 2 and missing fingerprint", () => {
    const bytes = stateEnvelope("rp-pico", 2);
    expect(peekStateEnvelope(bytes).codec).toBe(2);
    const missing = stateEnvelope("rp-pico", 2);
    const flagOffset = missing.length - 32 - 16 - 1 - 4 - 1;
    missing[flagOffset] = 0;
    missing.copyWithin(flagOffset + 1, flagOffset + 33);
    expect(peekStateEnvelope(missing.subarray(0, missing.length - 32)).fingerprint).toBeNull();
  });
  it("rejects bad magic, truncation and future versions with typed errors", () => {
    const bytes = stateEnvelope();
    for (const bad of [Uint8Array.from([0]), bytes.slice(0, 20), Uint8Array.from(bytes.map((b, i) => i === 8 ? 3 : b))]) {
      expect(() => peekStateEnvelope(bad)).toThrow(StateEnvelopeError);
    }
  });
});
