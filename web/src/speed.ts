import type { SpeedTarget } from "./session/protocol";

export const SPEED_VALUES = [0.1, 0.5, 1, 2, "unlimited"] as const satisfies readonly SpeedTarget[];

export function isAllowedSpeed(value: unknown): value is SpeedTarget {
  return SPEED_VALUES.some((speed) => speed === value);
}
