import type { Board } from "../wasm";
import { BOARDS } from "../boards";

export interface ScenarioExample {
  id: string;
  title: string;
  boards: Board[];
  sampleId?: string;
  load: () => Promise<string>;
}

const files = import.meta.glob("../../../examples/scenarios/*.ts", {
  query: "?raw",
  import: "default",
  eager: false,
}) as Record<string, () => Promise<string>>;

const sampleByFixture: Record<string, string> = {
  "eth_ping.elf": "h743-eth-ping",
  "uno.S": "scenario-uno",
  "irq_demo.s": "nucleo-uart-irq",
};

export function parseExample(path: string, source: string): Omit<ScenarioExample, "load"> {
  const id = path.split("/").at(-1)?.replace(/\.ts$/, "") ?? "";
  const typeArgument = source.match(/Scenario<([^>]+)>/)?.[1] ?? "";
  const boards = [...typeArgument.matchAll(/"([a-z0-9-]+)"/g)]
    .map((match) => match[1] as Board);
  const fixture = source.match(/^\/\/ .*?\b(s[0-9]+\.c|uno\.S|irq_demo\.s|eth_ping\.elf|can_reply\.elf|udp_echo)(?::| --board)/m)?.[1];
  if (!id || boards.length === 0 || !boards.every((board) =>
    BOARDS.some((entry) => entry.id === board)) || !fixture) {
    throw new Error(`Invalid scenario example ${path}`);
  }
  const title = id.replace(/^(s[0-9]+)_/, "$1: ")
    .replaceAll("_", " ").replace(/\b\w/g, (letter) => letter.toUpperCase());
  return {
    id,
    title,
    boards,
    sampleId: ["udp_echo", "can_reply.elf"].includes(fixture) ? undefined : sampleByFixture[fixture] ?? `scenario-${fixture.replace(/\.c$/, "")}`,
  };
}

export async function examplesForBoard(board: Board): Promise<ScenarioExample[]> {
  const entries = await Promise.all(Object.entries(files).map(async ([path, load]) => ({
    ...parseExample(path, await load()),
    load,
  })));
  return entries.filter((example) => example.boards.includes(board));
}
