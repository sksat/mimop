import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { Nucleo64Board } from "./Nucleo64Board";
import { NUCLEO64_HEADERS, NUCLEO64_PLACE } from "./nucleo64Layout";
import { NUCLEO_MB1136_PINS, NUCLEO_MB1360_PINS } from "./pinTables";

const caps = { buttons: ["B1"], ethernet: false, reset: true, gpioDriveLo: 0xffffffff, gpioDriveHi: 0xffffffff, adcChannels: 0, uartPorts: 1 };
function input(onButton = vi.fn(), enabled = true) {
  return { enabled, driven: new Map<number, "high" | "low">(), caps, onDrive: vi.fn(), onReset: vi.fn(), onButton };
}

/** The boxes of the names of a connector, in millimetres on the board. */
function nameBoxes(container: HTMLElement, connector: string) {
  return Array.from(container.querySelectorAll(`[data-connector="${connector}"] [data-pin-label] > rect:first-of-type`), (rect) => {
    const [x, y, width, height] = ["x", "y", "width", "height"].map((name) => Number(rect.getAttribute(name)));
    const mm = (value: number, origin: number) => (value - origin) / NUCLEO64_PLACE.scale;
    return { left: mm(x, NUCLEO64_PLACE.x), right: mm(x + width, NUCLEO64_PLACE.x), middle: mm(y + height / 2, NUCLEO64_PLACE.y) };
  });
}

describe.each([
  ["nucleo-f411re", "F411RE", "LD2", NUCLEO_MB1136_PINS, 16, 33, 32, 22],
  ["nucleo-l476rg", "L476RG", "LD2", NUCLEO_MB1136_PINS, 16, 33, 32, 22],
  ["nucleo-f446re", "F446RE", "LD2", NUCLEO_MB1136_PINS, 16, 33, 32, 22],
  ["nucleo-g071rb", "G071RB", "LD4", NUCLEO_MB1360_PINS, 17, 27, 28, 16],
] as const)("%s", (board, model, led, pins, a3, a4, a5, d10) => {
  it("renders Nucleo art, header order, badge, LED glow and high-bank GPIO", () => {
    const { container } = render(<Nucleo64Board board={board} ledOn gpio={{ pinCount: 64, outputLo: 0, outputEnableLo: 0, outputHi: 1 << 7, outputEnableHi: 1 << 7 }} input={input()} />);
    expect(container.querySelector(`[data-board-art="${board}"]`)).not.toBeNull();
    expect(container.querySelector('.pico-board-svg')?.textContent).toContain(`NUCLEO-${model}`);
    expect(container.querySelector('.pico-board-svg')?.textContent).toContain(`STM32${model}`);
    expect(container.querySelector('.board-badge')?.textContent).toBe(`ST Nucleo-${model}`);
    expect(container.querySelectorAll('[data-pin-label]')).toHaveLength(76);
    fireEvent.click(screen.getByRole("button", { name: "Show Arduino" }));
    expect(Array.from(container.querySelectorAll('[data-pin-label]')).map((x) => x.getAttribute('data-pin-label')?.split("/")[0])).toEqual([...pins.leftPins, ...pins.rightPins].map((p) => p.label));
    expect(container.querySelector('.led-status-text')?.textContent).toContain(`${led}: ON`);
    expect(container.querySelector('.nucleo-ld2')?.getAttribute('style')).toContain('fill: rgb(77, 255, 91)');
    expect(container.querySelector('.nucleo-ld2')?.getAttribute('style')).toContain('drop-shadow');
    expect(container.querySelector('[data-pin-label="D9/PC7"]')?.getAttribute('data-gpio-active')).toBe('true');
  });
  it.each([["morpho", ["CN7", "CN10"]], ["Arduino", ["CN6", "CN8", "CN5", "CN9"]]] as const)("puts each %s name beside its pin", (view, names) => {
    const { container } = render(<Nucleo64Board board={board} ledOn={false} />);
    if (view === "Arduino") fireEvent.click(screen.getByRole("button", { name: "Show Arduino" }));
    for (const name of names) {
      const { x, y, cols, rows } = NUCLEO64_HEADERS[name];
      const boxes = nameBoxes(container, name);
      expect(boxes).toHaveLength(rows * cols);
      boxes.forEach((box, i) => {
        const row = Math.floor(i / cols);
        // UM1724 Figure 18: CN10 shares its odd pins with CN5, half a pitch higher.
        const shared = name === "CN10" && i % 2 === 0 && row <= NUCLEO64_HEADERS.CN5.rows;
        expect(box.middle).toBeCloseTo(shared ? NUCLEO64_HEADERS.CN5.y + (row - 1) * 2.54 : y + row * 2.54);
        const outside = cols === 1 ? x > 35 : i % 2 === 0;
        if (outside) expect(box.right).toBeLessThan(x - 1.27);
        else expect(box.left).toBeGreaterThan(x + (cols - 1) * 2.54 + 1.27);
      });
    }
  });
  it("joins the inner morpho names to their pins", () => {
    const { container } = render(<Nucleo64Board board={board} ledOn={false} />);
    for (const [name, column] of [["CN7", 1], ["CN10", 0]] as const) {
      const lines = Array.from(container.querySelectorAll(`[data-connector="${name}"] polyline`));
      expect(lines).toHaveLength(19);
      lines.forEach((line, row) => {
        const [px, py] = line.getAttribute("points")!.split(" ")[0].split(",").map(Number);
        expect(px).toBeCloseTo(NUCLEO64_PLACE.x + (NUCLEO64_HEADERS[name].x + column * 2.54) * NUCLEO64_PLACE.scale);
        expect(py).toBeCloseTo(NUCLEO64_PLACE.y + (NUCLEO64_HEADERS[name].y + row * 2.54) * NUCLEO64_PLACE.scale);
      });
    }
  });
  it("shows applied ADC badges on the six Arduino header pins", () => {
    const analogByPin = new Map([[0, 1000], [1, 1100], [4, 1200], [a3, 1300], [a4, 1400], [a5, 1500]]);
    const { container } = render(<Nucleo64Board board={board} ledOn={false} input={{ ...input(), analogByPin }} />);
    for (const [label, millivolts] of [["A0", 1000], ["A1", 1100], ["A2", 1200], ["A3", 1300], ["A4", 1400], ["A5", 1500]] as const) {
      expect(container.querySelector(`[data-pin-label^="${label}/"] .board-adc-badge`)?.textContent).toBe(`${(millivolts / 1000).toFixed(3)}V`);
    }
  });
  it("maps right labels to CN5 and CN9 physical pins", () => {
    expect(pins.rightPins.map(({ label, pin }) => [label, pin])).toEqual([
      ["D15", 10], ["D14", 9], ["AVDD", 8], ["GND", 7],
      ["D13", 6], ["D12", 5], ["D11", 4], ["D10", 3], ["D9", 2], ["D8", 1],
      ["D7", 8], ["D6", 7], ["D5", 6], ["D4", 5], ["D3", 4], ["D2", 3],
      ...(board === "nucleo-g071rb"
        ? [["D1", 2], ["D0", 1]]
        : [["D1 (NC)", 2], ["D0 (NC)", 1]]),
    ]);
    expect(pins.rightPins.filter(({ label }) => label.includes("NC")).every(({ gpio }) => gpio === undefined)).toBe(true);
  });
  it("drives the MCU pads wired to A3 and D10", () => {
    const props = input();
    const { container } = render(<Nucleo64Board board={board} ledOn={false} input={props} />);
    fireEvent.click(container.querySelector('[data-pin-label^="A3/"]')!);
    fireEvent.click(container.querySelector('[data-pin-label^="D10/"]')!);
    expect(props.onDrive.mock.calls).toEqual([[a3, "high"], [d10, "high"]]);
  });
  it("cycles a header pin through high, low, and release", () => {
    const onDrive = vi.fn();
    const props = { ...input(), onDrive };
    const { container, rerender } = render(<Nucleo64Board board={board} ledOn={false} input={props} />);
    const d9 = container.querySelector('[data-pin-label="D9/PC7"]')!;
    fireEvent.click(d9);
    rerender(<Nucleo64Board board={board} ledOn={false} input={{ ...props, driven: new Map([[39, "high" as const]]) }} />);
    fireEvent.click(d9);
    rerender(<Nucleo64Board board={board} ledOn={false} input={{ ...props, driven: new Map([[39, "low" as const]]) }} />);
    fireEvent.click(d9);
    expect(onDrive.mock.calls).toEqual([[39, "high"], [39, "low"], [39, "release"]]);
  });
  it("B1 is momentary and disappears without capability", () => {
    const onButton = vi.fn();
    const props = input(onButton);
    const { rerender } = render(<Nucleo64Board board={board} ledOn={false} input={props} />);
    const button = screen.getByRole('button', { name: 'B1 (user button)' });
    fireEvent.pointerDown(button);
    fireEvent.pointerUp(button);
    fireEvent.keyDown(button, { key: 'Enter' });
    fireEvent.keyUp(button, { key: 'Enter' });
    fireEvent.pointerDown(button);
    rerender(<Nucleo64Board board={board} ledOn={false} input={{ ...props, enabled: false }} />);
    expect(onButton.mock.calls).toEqual([['B1', true], ['B1', false], ['B1', true], ['B1', false], ['B1', true], ['B1', false]]);
    rerender(<Nucleo64Board board={board} ledOn={false} input={{ ...props, caps: { ...caps, buttons: [] } }} />);
    expect(screen.queryByRole('button', { name: 'B1 (user button)' })).toBeNull();
  });
});
