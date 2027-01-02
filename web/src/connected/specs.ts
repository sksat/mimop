export const isControl = (spec: string) => /^(led|button|joystick|ws2812),/.test(spec);
export const MAX_CONTROLS = 8;
export const MAX_BUS_COMPONENTS = 8;
/** What a board can have several of. Each group has its own limit. */
const GROUPS = {
  control: { max: MAX_CONTROLS, label: "controls" },
  strip: { max: 1, label: "chain of RGB LEDs" },
  bus: { max: MAX_BUS_COMPONENTS, label: "bus components" },
};
const groupOf = (spec: string) => GROUPS[/^ws2812\b/.test(spec) ? "strip" : isControl(spec) ? "control" : "bus"];

/** The limit that adding a component of this kind would exceed. */
export function fullGroup(specs: string[], spec: string): string | undefined {
  const group = groupOf(spec);
  if (specs.filter(old => groupOf(old) === group).length >= group.max) return `${group.max} ${group.label}`;
}
export const MAX_SPEC_LENGTH = 128;

export function addComponent(specs: string[], input: string): string[] {
  const spec = input.trim();
  if (componentLimitError(specs, spec)) return specs;
  const key = comparisonKey(spec);
  return specs.some(old => comparisonKey(old) === key) ? specs : [...specs, spec];
}

export function removeComponent(specs: string[], index: number): string[] {
  return specs.filter((_, i) => i !== index);
}

/** Returns the same array if the component is already on the board. */
export function replaceComponent(specs: string[], index: number, spec: string): string[] {
  const key = comparisonKey(spec);
  return specs.some((old, i) => i !== index && comparisonKey(old) === key) ? specs : specs.map((old, i) => i === index ? spec : old);
}

export function componentFlags(specs: string[]): string {
  return specs.map(spec => ` --component '${spec.replaceAll("'", "'\\''")}'`).join("");
}

export function validComponentSpecs(value: unknown): value is string[] {
  return Array.isArray(value) && value.every(spec =>
    typeof spec === "string" && !!spec.trim() && spec.length <= MAX_SPEC_LENGTH && !/[\r\n]/.test(spec)) &&
    Object.values(GROUPS).every(group => value.filter(spec => groupOf(spec) === group).length <= group.max);
}

export function componentLimitError(specs: string[], spec: string) {
  const full = fullGroup(specs, spec);
  if (full) return `Maximum of ${full}.`;
  if (!validComponentSpecs([spec])) return `Enter one line of up to ${MAX_SPEC_LENGTH} characters.`;
}

// Preserve the original spec for the bridge, which resolves board-specific aliases.
function comparisonKey(spec: string) {
  const [head, ...fields] = spec.toLowerCase().split(",").map(part => part.trim());
  const [model, address] = head.split("@");
  const addr = address ?? (model.startsWith("24c") ? "0x50" : undefined);
  const normalized = addr && /^(0x[0-9a-f]+|[0-9]+)$/.test(addr)
    ? "@0x" + Number(addr).toString(16).padStart(2, "0") : addr ? "@" + addr : "";
  return [model + normalized, ...fields.map(field => field.replace(/^(spi|i2c)=0+([1-8])$/, "$1=$2")).sort()].join(",");
}
