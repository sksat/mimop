import { expect, it } from "vitest";
import { EmulatorBridge } from "../../bindings/pkg-node/mimop_wasm";
import { parseBusComponents } from "./busComponents";
import { componentExamples } from "./examples";
import { addComponent, removeComponent, componentFlags } from "./specs";

const component = { index: 0, spec: "24c02@0x50,scl=PB8,sda=PB9", instance: "I2C1", routed: false, everRouted: false, selected: null };

it("validates the live component fields", () => {
  expect(parseBusComponents(JSON.stringify([component]))).toEqual([component]);
  for (const invalid of [null, {}, [null], ...[{ index: -1 }, { index: 0.1 }, { spec: false }, { instance: "" }, { routed: 1 }, { everRouted: 1 }, { selected: "true" }].map(fields => [{ ...component, ...fields }])]) {
    expect(() => parseBusComponents(JSON.stringify(invalid))).toThrow();
  }
});

it("keeps ordered unique specs and quotes each CLI argument", () => {
  const specs = addComponent([component.spec], "spi-echo");
  expect(addComponent(specs, component.spec)).toEqual(specs);
  expect(removeComponent(specs, 0)).toEqual(["spi-echo"]);
  expect(componentFlags(specs)).toBe(` --component '${component.spec}' --component 'spi-echo'`);
});

it.each(["nucleo-f411re", "nucleo-f446re", "nucleo-l476rg", "nucleo-g071rb", "nucleo-h743zi2", "nucleo-h753zi", "blue-pill"] as const)("offers two compatible examples on %s", board => {
  const bridge = new EmulatorBridge(board);
  try {
    const specs = componentExamples(board);
    expect(specs).toHaveLength(2);
    bridge.set_components(specs.join("\n"));
    expect(JSON.parse(bridge.config_json()).components).toEqual(specs);
  } finally {
    bridge.free();
  }
});

it("counts controls separately and rejects conflicts in the bridge",()=>{
 const bridge=new EmulatorBridge("pico");
 try {
 const spec="button,pin=GP6,name=A";
 bridge.set_components("button,name=A,pin=gp6");
 expect(JSON.parse(bridge.config_json()).components).toEqual([spec]);
 for(const bad of ["button,pin=GP5,name=A","button,pin=GP6,name=B","button,pin=GP2,name=!", "joystick,up=GP2,name=B"]) expect(()=>bridge.set_components([spec,bad].join("\n"))).toThrow();
 expect(addComponent(Array(8).fill("spi-echo"),spec)).toHaveLength(9);
 } finally{bridge.free();}
});

it.each(["nucleo-h743zi2", "nucleo-h753zi"] as const)("attaches supplied FMC bytes on %s", board => {
  const bridge = new EmulatorBridge(board);
  try {
    for (const kind of ["sram", "nor", "nand", "sdram"]) {
      const spec = kind + ",bank=1,image=upload-" + kind + "-1";
      bridge.set_components_with_image(spec, new Uint8Array(1048576));
      expect(JSON.parse(bridge.config_json()).components).toEqual([spec]);
    }
    expect(() => bridge.set_components("sram,bank=1,size=4096\nnor,bank=1,size=65536")).toThrow();
  } finally {
    bridge.free();
  }
});
