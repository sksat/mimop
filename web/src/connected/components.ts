import { nativeBoard } from "../nativeBoard";
import { BOARD_ART_BUTTONS, isKnownBoard } from "../boards";
import type { Board } from "../wasm";
import { headerPins, type HeaderPin } from "@sksat/mimop-component-view/data";
import { componentExamples } from "./examples";
import { isControl } from "./specs";

const isRp = (board: Board) => board.startsWith("pico") || board.startsWith("xiao-rp");

export type ComponentId = "ws2812" | "led" | "button" | "joystick" | "st7789" | "w25q16" | "eeprom" | "sram" | "nor" | "nand" | "sdram";
interface Option { value: string; label: string }
export interface ComponentKind {
  id: ComponentId;
  title: string;
  detail: string;
  signals: string[];
  /** Fields besides the pins: the name of a control, or the model and the address of a chip. */
  options: { id: string; label: string; choices?: Option[]; fallback?: string }[];
}

const NAME = { id: "name", label: "Name" };
const ACTIVE = { id: "active", label: "When pressed", choices: [
  { value: "low", label: "Connects to GND (low)" }, { value: "high", label: "Connects to 3V3 (high)" },
] };
const LIT = { id: "active", label: "Lights when the pin is", choices: [
  { value: "high", label: "High" }, { value: "low", label: "Low" },
] };
const EEPROMS = [["24c01", "128 bytes"], ["24c02", "256 bytes"], ["24c32", "4 KiB"], ["24c64", "8 KiB"], ["24c128", "16 KiB"], ["24c256", "32 KiB"]];
const ADDRESSES = Array.from({ length: 8 }, (_, i) => `0x5${i}`);

const MEMORY = ["sram", "nor", "nand", "sdram"] as const;
/** SRAM and NOR share the chip selects NE1 to NE4. */
const chipSelect = (id: string) => id === "nor" ? "sram" : id;
const KINDS: ComponentKind[] = [
  ...MEMORY.map(id => ({
    id, title: id.toUpperCase(), detail: "FMC, AF12 wiring", signals: [],
    options: [
      { id: "bank", label: "Bank", choices: Array.from({ length: id === "nand" ? 1 : id === "sdram" ? 2 : 4 }, (_, i) => ({ value: String(i + 1), label: String(i + 1) })) },
      { id: "size", label: "Size", choices: [1, 2, 4, 8, 16].map(n => ({ value: String(n * 1048576), label: n + " MiB" })) },
    ],
  })),
  { id: "button", title: "Push button", detail: "Drives one pin while you press it", signals: ["pin"], options: [NAME, ACTIVE] },
  { id: "led", title: "LED", detail: "Lights when the pin is high, or low", signals: ["pin"], options: [NAME, LIT] },
  { id: "joystick", title: "5-way joystick", detail: "Four directions and a center press, one pin each",
    signals: ["up", "down", "left", "right", "press"], options: [NAME, ACTIVE] },
  { id: "ws2812", title: "RGB LEDs", detail: "WS2812 strip or matrix, up to 1024 pixels", signals: ["pin"], options: [
    { id: "width", label: "Width", fallback: "1" }, { id: "height", label: "Height", fallback: "1" },
    { id: "order", label: "Colour order", choices: [{ value: "grb", label: "GRB" }, { value: "rgb", label: "RGB" }] },
  ] },
  { id: "st7789", title: "Color display", detail: "ST7789, SPI", signals: ["sck", "mosi", "dc", "cs", "rst", "bl"], options: [
    { id: "width", label: "Width", fallback: "240" }, { id: "height", label: "Height", fallback: "240" },
    { id: "x_offset", label: "X offset", fallback: "0" }, { id: "y_offset", label: "Y offset", fallback: "0" },
  ] },
  { id: "w25q16", title: "Flash memory", detail: "W25Q16, 2 MiB, SPI", signals: ["sck", "mosi", "miso", "cs"], options: [] },
  { id: "eeprom", title: "EEPROM", detail: "24C01 to 24C256, 128 bytes to 32 KiB, I²C", signals: ["scl", "sda"], options: [
    { id: "model", label: "Size", choices: EEPROMS.map(([value, size]) => ({ value, label: `${size} (${value.toUpperCase()})` })) },
    { id: "address", label: "Address", choices: ADDRESSES.map(value => ({ value, label: value })) },
  ] },
];

export const kindOf = (spec: string): ComponentKind | undefined => {
  const model = spec.split(/[,@]/)[0].toLowerCase();
  return KINDS.find(({ id }) => id === (model.startsWith("24c") ? "eeprom" : model));
};

/** The components that work on this board. */
export function componentKinds(board: Board): ComponentKind[] {
  const chips = new Set(componentExamples(board).map(spec => kindOf(spec)?.id));
  if (board === "nucleo-h743zi2" || board === "nucleo-h753zi") {
    for (const id of MEMORY) chips.add(id);
  }
  return KINDS.filter(({ id }) => id === "led" || id === "button" || id === "joystick" || (chips.has(id) && !(id === "eeprom" && isRp(board))));
}

const BUS = new Set(["sck", "mosi", "miso", "scl", "sda"]);
interface Use { signal: string; by: string }

function fieldsOf(spec: string) {
  const [head, ...fields] = spec.split(",").map(part => part.trim());
  return { head, fields: new Map(fields.map(field => field.split("=").map(part => part.trim()) as [string, string]).map(([key, value]) => [key.toLowerCase(), value])) };
}

export function componentTitle(spec: string) {
  const { head, fields } = fieldsOf(spec);
  const kind = kindOf(spec);
  if (!kind) return head;
  return fields.get("name") ? `${kind.title} ${fields.get("name")}` : `${kind.title} (${head.toUpperCase().split("@")[0]})`;
}

/** What a chip is, and below it the model and the address. A control has a name of its own. */
export function chipLabel(spec: string): { title?: string; detail?: string } {
  const kind = kindOf(spec);
  if (!kind || isControl(spec)) return {};
  const [model, address] = fieldsOf(spec).head.split("@");
  return { title: kind.title, detail: [model.toUpperCase(), address?.toLowerCase()].filter(Boolean).join(" · ") };
}

/** What each header pin is used for by the components on the board. */
function pinUses(pins: HeaderPin[], specs: string[]) {
  const uses = new Map<string, Use>();
  for (const spec of specs) {
    if (kindOf(spec)?.id === "led") continue;
    for (const [signal, token] of fieldsOf(spec).fields) {
      if (!KINDS.some(({ signals }) => signals.includes(signal))) continue;
      const name = token.toUpperCase().replace(/^GPIO/, "GP");
      uses.set(pins.find(pin => pin.name === name || pin.aliases.includes(name))?.name ?? name, { signal, by: componentTitle(spec) });
    }
  }
  return uses;
}

/** The SPI or I2C block of an RP chip that a pin belongs to for a signal (RP2040 datasheet, section 1.4.3). */
function rpBlock(signal: string, gpio: number): number | undefined {
  const spi = { miso: 0, sck: 2, mosi: 3 }[signal];
  if (spi !== undefined) return gpio % 4 === spi ? (gpio >> 3) & 1 : undefined;
  return undefined;
}

export interface PinChoice { name: string; label: string; usedBy?: string }
export interface Draft {
  kind: ComponentKind;
  values: Record<string, string>;
  pins: Record<string, PinChoice[]>;
  /** Signals that may stay unconnected. */
  optional?: string[];
}

/** Proposes pins, a name and an address that nothing on the board uses yet. */
export function draftComponent(kind: ComponentKind, board: Board, specs: string[], canDrive: (gpio: number) => boolean): Draft {
  const buttons = Object.values(BOARD_ART_BUTTONS[board] ?? {});
  // The labels with an Arduino name are easier to find on the board than the others.
  const arduino = ({ aliases }: HeaderPin) => aliases.some(alias => /^[AD]\d+$/.test(alias));
  const header = (isKnownBoard(board) ? headerPins(board) : nativeBoard(board)?.inventory.pins ?? []).filter(({ gpio }) => gpio === undefined || !buttons.includes(gpio))
    .sort((a, b) => Number(arduino(b)) - Number(arduino(a)));
  const uses = pinUses(header, kind.id === "led" ? [] : specs);
  const control = kind.signals.every(signal => !BUS.has(signal));
  const shared = (signal: string, name: string) => BUS.has(signal) && uses.get(name)?.signal === signal;
  const free = (signal: string, name: string) => !uses.has(name) || shared(signal, name);
  const fits = (signal: string, { gpio }: HeaderPin) =>
    control ? gpio !== undefined && (kind.id === "led" || kind.id === "ws2812" || canDrive(gpio)) : !isRp(board) || !BUS.has(signal) || rpBlock(signal, gpio!) !== undefined;
  const pins = Object.fromEntries(kind.signals.map(signal => [signal, header.filter(pin => fits(signal, pin)).map(({ name, aliases }): PinChoice => ({
    name,
    label: aliases.length ? `${name} (${aliases.join(", ")})` : name,
    usedBy: free(signal, name) ? undefined : uses.get(name)!.by,
  }))]));

  const example = fieldsOf(componentExamples(board).find(spec => kindOf(spec) === kind) ?? "").fields;
  const values: Record<string, string> = {};
  const bus = kind.signals.filter(signal => BUS.has(signal));
  const has = (signal: string, name: string | undefined) => !!name && pins[signal].some(pin => pin.name === name && !pin.usedBy);
  const block = (index: number) => Object.fromEntries(bus.map(signal => {
    const own = pins[signal].filter(({ name, usedBy }) => !usedBy && rpBlock(signal, header.find(pin => pin.name === name)!.gpio!) === index);
    return [signal, (own.find(({ name }) => shared(signal, name)) ?? own[0])?.name];
  }));
  const joined = Object.fromEntries(bus.map(signal => [signal, [...uses].find(([, use]) => use.signal === signal)?.[0]]));
  // The pins of the console and the debug port come last, because most firmware uses them.
  const reserved = new Set(["PA13", "PA14", "GP0", "GP1", "PA2", "PA3", "PA9", "PA10", "PD8", "PD9", "D6", "D7"]);
  const possible = [joined, Object.fromEntries(bus.map(signal => [signal, example.get(signal)])), ...(isRp(board) ? [0, 1].map(block) : [])]
    .filter(lines => bus.every(signal => has(signal, lines[signal])));
  const lines = possible.find(lines => !bus.some(signal => reserved.has(lines[signal]!))) ?? possible[0];
  for (const signal of bus) values[signal] = lines?.[signal] ?? "";

  const taken = new Set(Object.values(values));
  const rest = kind.signals.filter(signal => !BUS.has(signal));
  const whole = rest.every(signal => has(signal, example.get(signal)) && !taken.has(example.get(signal)!));
  for (const signal of rest) {
    const open = pins[signal].filter(({ name, usedBy }) => !usedBy && !taken.has(name));
    const name = whole ? example.get(signal)! : (open.find(({ name }) => !reserved.has(name)) ?? open[0])?.name ?? "";
    values[signal] = name;
    taken.add(name);
  }

  if (kind.options.some(({ id }) => id === "bank")) {
    const used = new Set(specs.map(fieldsOf).filter(({ head }) => chipSelect(head) === chipSelect(kind.id)).map(({ fields }) => fields.get("bank")));
    kind = { ...kind, options: kind.options.map(option => option.id === "bank"
      ? { ...option, choices: option.choices?.filter(({ value }) => !used.has(value)) } : option) };
  }
  for (const { id, choices } of kind.options) values[id] = choices?.[0]?.value ?? "";
  if (kind.id === "eeprom") {
    values.model = "24c02";
    const used = new Set(specs.map(spec => fieldsOf(spec).head.split("@")[1]?.toLowerCase()));
    values.address = ADDRESSES.find(address => !used.has(address)) ?? ADDRESSES[0];
  }
  if (control) {
    const names = new Set(specs.filter(isControl).map(spec => fieldsOf(spec).fields.get("name")));
    values.name = Array.from({ length: 26 }, (_, i) => String.fromCharCode(65 + i)).find(name => !names.has(name)) ?? "";
  }
  return { kind, values, pins };
}

export function draftSpec({ kind }: Draft, values: Record<string, string>, board: Board) {
  const head = kind.id === "eeprom" ? `${values.model}@${values.address}` : kind.id;
  const fields = kind.signals.map(signal => `${signal}=${values[signal]}`);
  if (values.bank && values.size) fields.push(`bank=${values.bank}`, `size=${values.size}`);
  if (kind.id === "st7789" || kind.id === "ws2812") {
    for (const { id } of kind.options) if (values[id]) fields.push(`${id}=${values[id]}`);
  }
  if (kind.options.includes(NAME)) fields.push(`name=${values.name}`);
  const active = kind.options.find(({ id }) => id === "active")?.choices;
  if (active && values.active !== active[0].value) fields.push(`active=${values.active}`);
  // The pins of the example reach two controllers. For others the emulator finds the controller.
  const example = fieldsOf(componentExamples(board).find(spec => kindOf(spec) === kind) ?? "").fields;
  const unchanged = kind.signals.every(signal => !BUS.has(signal) || values[signal] === example.get(signal));
  for (const key of ["spi", "i2c"]) if (unchanged && example.has(key)) fields.push(`${key}=${example.get(key)}`);
  return [head, ...fields].join(",");
}

/** The settings of a component on the board, and what they can change to beside the `others`. */
export function editComponent(spec: string, board: Board, others: string[], canDrive: (gpio: number) => boolean): Draft | undefined {
  const kind = kindOf(spec);
  if (!kind) return;
  const { head, fields } = fieldsOf(spec);
  const draft = draftComponent(kind, board, others, canDrive);
  const [model, address = ADDRESSES[0]] = head.toLowerCase().split("@");
  const given = new Map([...fields, ...kind.id === "eeprom" ? [["model", model], ["address", address]] as const : []]);
  // An image has the size of its file, and its name tells the bank.
  const options = fields.has("image") ? [] : draft.kind.options.map(option => {
    const value = given.get(option.id) ?? option.choices?.[0].value ?? "";
    draft.values[option.id] = value;
    const choices = option.choices?.some(choice => choice.value === value) ? option.choices : option.choices && [{ value, label: value }, ...option.choices];
    return { ...option, choices };
  });
  for (const signal of kind.signals) {
    const name = fields.get(signal)?.toUpperCase().replace(/^GPIO/, "GP") ?? "";
    const header = (isKnownBoard(board) ? headerPins(board) : nativeBoard(board)?.inventory.pins ?? [])
      .find(pin => pin.name === name || pin.aliases.includes(name))?.name ?? name;
    draft.values[signal] = header;
    if (header && !draft.pins[signal].some(pin => pin.name === header)) draft.pins[signal].unshift({ name: header, label: header });
  }
  // Without it, the emulator finds the controller from the pins.
  for (const [id, label, count] of [["spi", "SPI controller", 6], ["i2c", "I²C controller", 4]] as const) {
    const value = fields.get(id);
    if (!value) continue;
    draft.values[id] = value;
    options.push({ id, label, choices: [{ value: "", label: "Automatic" },
      ...Array.from({ length: count }, (_, i) => ({ value: `${i + 1}`, label: `${i + 1}` }))] });
  }
  const optional = kind.signals.filter(signal => !fields.has(signal) || kind.id === "w25q16" && signal === "cs");
  return { ...draft, kind: { ...draft.kind, options }, optional };
}

/** The spec with the changed values. Everything else stays as it was written. */
export function editedSpec(spec: string, { kind, values: before }: Draft, values: Record<string, string>) {
  const changed = (id: string) => values[id] !== before[id];
  let [head, ...fields] = spec.split(",");
  if (changed("model") || changed("address")) head = `${values.model}@${values.address}`;
  const drop = (key: string) => { fields = fields.filter(field => field.split("=")[0].trim().toLowerCase() !== key); };
  for (const id of [...kind.signals, ...kind.options.map(({ id }) => id)]) {
    if (!changed(id) || id === "model" || id === "address") continue;
    const at = fields.findIndex(field => field.split("=")[0].trim().toLowerCase() === id);
    if (at >= 0 && values[id]) fields[at] = `${id}=${values[id]}`;
    else if (values[id]) fields.push(`${id}=${values[id]}`);
    else drop(id);
  }
  return [head, ...fields].join(",");
}

export function draftError({ kind, optional = [] }: Draft, values: Record<string, string>, board: Board) {
  if (values.bank === "") return "Every bank for this memory is in use.";
  const missing = kind.signals.filter(signal => !values[signal] && !optional.includes(signal));
  if (missing.length) return `Choose a pin for ${missing.map(signal => signal.toUpperCase()).join(", ")}.`;
  const pins = kind.signals.map(signal => values[signal]).filter(Boolean);
  if (new Set(pins).size < pins.length) return "Each signal needs a pin of its own.";
  if (isRp(board)) {
    const lines = kind.signals.filter(signal => ["sck", "mosi", "miso"].includes(signal) && values[signal]);
    if (new Set(lines.map(signal => rpBlock(signal, Number(values[signal].slice(2))))).size > 1) {
      return `${lines.map(signal => `${signal.toUpperCase()} ${values[signal]}`).join(", ")}: these pins belong to different SPI blocks.`;
    }
  }
  if (kind.options.includes(NAME) && !/^[A-Za-z0-9_-]{1,16}$/.test(values.name)) return "The name can have up to 16 letters, digits, _ and -.";
}
