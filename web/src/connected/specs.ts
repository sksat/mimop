export const isControl = (spec: string) => /^(led|button|joystick|ws2812),/.test(spec);
export const MAX_CONTROLS = 8;
export const MAX_BUS_COMPONENTS = 8;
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

export function componentFlags(specs: string[]): string {
  return specs.map(spec => ` --component '${spec.replaceAll("'", "'\\''")}'`).join("");
}

export function validComponentSpecs(value: unknown): value is string[] {
  return Array.isArray(value) && value.length <= MAX_BUS_COMPONENTS + MAX_CONTROLS && value.every(spec =>
    typeof spec === "string" && !!spec.trim() && spec.length <= MAX_SPEC_LENGTH && !/[\r\n]/.test(spec)) && value.filter(isControl).length <= MAX_CONTROLS && value.filter(s => !isControl(s)).length <= MAX_BUS_COMPONENTS;
}

export function componentLimitError(specs: string[], spec: string) {
  if (isControl(spec) && specs.filter(isControl).length >= MAX_CONTROLS) return "Maximum of 8 controls.";
  if (!isControl(spec) && specs.filter(s => !isControl(s)).length >= MAX_BUS_COMPONENTS) return `Maximum of ${MAX_BUS_COMPONENTS} bus components.`;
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
