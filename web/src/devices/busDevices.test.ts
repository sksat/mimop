import { expect, it } from "vitest";
import { EmulatorBridge } from "../../bindings/pkg-node/essiun_wasm";
import { addDevice, removeDevice, deviceExamples, parseBusDevices, deviceFlags } from "./busDevices";

const device = { index: 0, spec: "24c02@0x50,scl=PB8,sda=PB9", instance: "I2C1", routed: false, everRouted: false, selected: null };

it("validates the live device fields", () => {
  expect(parseBusDevices(JSON.stringify([device]))).toEqual([device]);
  for (const invalid of [null, {}, [null], ...[{ index: -1 }, { index: 0.1 }, { spec: false }, { instance: "" }, { routed: 1 }, { everRouted: 1 }, { selected: "true" }].map(fields => [{ ...device, ...fields }])]) {
    expect(() => parseBusDevices(JSON.stringify(invalid))).toThrow();
  }
});

it("keeps ordered unique specs and quotes each CLI argument", () => {
  const specs = addDevice([device.spec], "spi-echo");
  expect(addDevice(specs, device.spec)).toEqual(specs);
  expect(removeDevice(specs, 0)).toEqual(["spi-echo"]);
  expect(deviceFlags(specs)).toBe(` --device '${device.spec}' --device 'spi-echo'`);
});

it.each(["nucleo-f411re", "nucleo-f446re", "nucleo-l476rg", "nucleo-g071rb", "nucleo-h743zi2", "nucleo-h753zi", "blue-pill"] as const)("offers two compatible examples on %s", board => {
  const bridge = new EmulatorBridge(board);
  try {
    const specs = deviceExamples(board);
    expect(specs).toHaveLength(2);
    bridge.set_bus_devices(specs.join("\n"));
    expect(JSON.parse(bridge.config_json()).devices).toEqual(specs);
  } finally {
    bridge.free();
  }
});
