import { render, fireEvent } from "@testing-library/react";
import { it, expect, vi } from "vitest";
import { ConnectedComponents } from "./ConnectedComponents";
it("releases keys and simultaneous pointers on cancel, blur and pause", () => {
  const onDrive = vi.fn();
  const props = {
    board: "pico" as const,
    componentStatus: [],
    input: { onDrive, driven: new Map(), enabled: true },
    canvas: { current: null },
    config: {
      components: ["joystick,up=GP3,down=GP4,left=GP2,right=GP5,press=GP6,name=A"],
      controlPins: { GP3: 3, GP4: 4, GP2: 2, GP5: 5, GP6: 6 },
    },
  };
  const v = render(<ConnectedComponents {...props} running />);
  const area = v.getByRole("group", { name: "Connected components" });
  area.focus();
  fireEvent.keyDown(area, { key: "ArrowUp" });
  fireEvent.keyUp(window, { key: "ArrowUp" });
  const button = v.getByLabelText("A press");
  fireEvent.pointerDown(button, { pointerId: 1 });
  fireEvent.pointerDown(v.getByLabelText("A left"), { pointerId: 2 });
  fireEvent.pointerCancel(button, { pointerId: 1 });
  fireEvent.blur(window);
  fireEvent.keyDown(area, { key: "ArrowDown" });
  v.rerender(<ConnectedComponents {...props} running={false} />);
  expect(onDrive.mock.calls).toEqual([
    [3, "low"],
    [3, "release"],
    [6, "low"],
    [2, "low"],
    [6, "release"],
    [2, "release"],
    [4, "low"],
    [4, "release"],
  ]);
});

it("shows every component with its pins and only one live display", () => {
  const spec = "st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21";
  const v = render(<ConnectedComponents board="pico" componentStatus={[]} running input={{ onDrive: vi.fn(), driven: new Map(), enabled: true }}
    canvas={{ current: null }} config={{ components: ["button,pin=GP7,name=B", spec, spec.replace("GP17", "GP22"), "24c02@0x50,scl=GP5,sda=GP4"], controlPins: { GP7: 7 } }} />);
  expect(v.getAllByLabelText("ST7789")).toHaveLength(1);
  expect(Array.from(v.getAllByRole("list", { name: "ST7789 pins" })[0].children, pin => pin.getAttribute("data-pin")))
    .toEqual(["GP18", "GP19", "GP20", "GP16", "GP17", "GP21"]);
  expect(v.getByRole("list", { name: "B pins" })).toHaveTextContent("GP7GND");
  expect(v.getByRole("list", { name: "24C02@0X50 pins" })).toHaveTextContent("SCL GP5SDA GP4");
});

it("connects the other side of a control to the supply that its active level needs", () => {
  const rails = (board: "pico" | "arduino-uno", components: string[]) => {
    const v = render(<ConnectedComponents board={board} componentStatus={[]} running input={{ onDrive: vi.fn(), driven: new Map(), enabled: true }}
      canvas={{ current: null }} config={{ components }} />);
    const found = Array.from(v.container.querySelectorAll("[data-rail]"), pin => pin.getAttribute("data-pin"));
    v.unmount();
    return found;
  };
  expect(rails("pico", ["button,pin=GP2,name=A", "button,pin=GP3,name=B,active=high", "led,pin=GP4,name=C", "led,pin=GP5,name=D,active=low", "24c02@0x50,scl=GP7,sda=GP6"]))
    .toEqual(["GND", "3V3", "GND", "3V3"]);
  expect(rails("arduino-uno", ["button,pin=D2,name=A,active=high"])).toEqual(["5V"]);
});

it("shows LED levels without driving the pad", () => {
  const props = {
    board: "pico" as const, componentStatus: [], running: true,
    input: { onDrive: vi.fn(), driven: new Map(), enabled: true },
    canvas: { current: null },
    config: { components: ["led,pin=GP2,name=D"], controlPins: { GP2: 2 } },
  };
  const gpio = { pinCount: 30, outputLo: 4, outputEnableLo: 4 };
  const v = render(<ConnectedComponents {...props} gpio={gpio} />);
  expect(v.getByLabelText("D LED").textContent).toBe("on");
  v.rerender(<ConnectedComponents {...props} gpio={{ ...gpio, outputLo: 0 }} />);
  expect(v.getByLabelText("D LED").textContent).toBe("off");
  expect(props.input.onDrive).not.toHaveBeenCalled();
});

it("keeps an active-low LED off until its pin level is known", () => {
  const props = {
    board: "pico" as const, componentStatus: [], running: true,
    input: { onDrive: vi.fn(), driven: new Map(), enabled: true },
    canvas: { current: null },
    config: { components: ["led,pin=GP2,name=D,active=low"], controlPins: { GP2: 2 } },
  };
  const v = render(<ConnectedComponents {...props} gpio={undefined} />);
  const text = () => v.getByLabelText("D LED").textContent;
  expect(text()).toBe("off");
  v.rerender(<ConnectedComponents {...props} gpio={{ pinCount: 30, outputLo: 0, outputEnableLo: 0 }} />);
  expect(text()).toBe("off");
  v.rerender(<ConnectedComponents {...props} gpio={{ pinCount: 30, outputLo: 0, outputEnableLo: 4 }} />);
  expect(text()).toBe("on");
  v.rerender(<ConnectedComponents {...props} gpio={{ pinCount: 30, outputLo: 0, outputEnableLo: 0, padLo: 4 }} />);
  expect(text()).toBe("off");
  v.rerender(<ConnectedComponents {...props} config={{ ...props.config, controlPins: {} }} gpio={{ pinCount: 30, outputLo: 0, outputEnableLo: 4 }} />);
  expect(text()).toBe("off");
});

it("tells repeated components apart", () => {
  const screen = "st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21";
  const stick = "joystick,up=GP3,name=A";
  const v = render(<ConnectedComponents board="pico" componentStatus={[]} running input={{ onDrive: vi.fn(), driven: new Map(), enabled: true }}
    canvas={{ current: null }} config={{ components: [screen, screen, stick, stick], controlPins: { GP3: 3 } }} />);
  expect(v.getAllByLabelText("ST7789")).toHaveLength(1);
  expect(v.getByText("Arrows · Enter / Space")).toBeInTheDocument();
  expect(v.getByText("WASD · F")).toBeInTheDocument();
});

it("names each WS2812 pixel with its colour", () => {
  const view = render(<ConnectedComponents board="pico" componentStatus={[]} running
    input={{ onDrive: vi.fn(), driven: new Map(), enabled: true }} canvas={{ current: null }}
    config={{ components: ["ws2812,pin=GP16,width=2,height=1,order=grb"] }}
    gpio={{ pinCount: 30, outputLo: 0, outputEnableLo: 0, ws2812: [0, 0, 0, 255, 128, 0] }} />);
  expect(view.getByRole("img", { name: "Pixel 2, #ff8000" })).toBeTruthy();
});
