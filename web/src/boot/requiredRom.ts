export interface RequiredBootRom { sha256: string; known: string | null }

export class RequiredBootRomError extends Error {
  readonly requiredBootRom: RequiredBootRom;
  constructor(message: string, requiredBootRom: RequiredBootRom) { super(message); this.requiredBootRom = requiredBootRom; }
}

export function requiredRomMismatch(expected: string, selected: string): string {
  return `Selected ROM ${selected.slice(0, 12)} does not match the required ROM ${expected.slice(0, 12)}.`;
}
