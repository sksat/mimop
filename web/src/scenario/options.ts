export function parseSeed(value: string): string | null {
  if (!/^\d+$/.test(value)) return null;
  try {
    const seed = BigInt(value);
    return seed <= (1n << 64n) - 1n ? seed.toString() : null;
  } catch {
    return null;
  }
}

export function parseLimit(value: string, sysClkHz: number): number | null | undefined {
  if (value.trim() === "") return undefined;
  const match = value.trim().match(/^(\d+(?:\.\d+)?)\s*(ms|s)$/);
  if (!match) return null;
  const ticks = Math.ceil(Number(match[1]) * sysClkHz / (match[2] === "ms" ? 1000 : 1));
  return Number.isSafeInteger(ticks) ? ticks : null;
}

export function readDraft(board: string): string {
  try {
    return localStorage.getItem(`essiun-scenario:${board}`) ?? "";
  } catch {
    return "";
  }
}

export function writeDraft(board: string, source: string): void {
  try {
    localStorage.setItem(`essiun-scenario:${board}`, source);
  } catch {
    // Storage is optional.
  }
}
