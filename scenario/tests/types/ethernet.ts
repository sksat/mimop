import type { Ethernet, Scenario } from "essiun-scenario";

declare function helper(port: Ethernet): void;
declare const pico: Scenario<"pico">;
declare const mixed: Scenario<"pico" | "nucleo-h743zi2">;
declare const wired: Scenario<"nucleo-h743zi2">;

// @ts-expect-error Pico has no port.
pico.ethernet.plug();
// @ts-expect-error A helper requires a usable port.
helper(pico.ethernet);
// @ts-expect-error The board might be a Pico.
mixed.ethernet.plug();

wired.ethernet.plug();
helper(wired.ethernet);
