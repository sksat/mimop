import { builtinBoards, artButtons } from "./generatedCatalog";

export const boards = [...builtinBoards, { id: "pico-w", displayName: "Raspberry Pi Pico W" }] as const;
export type BoardId = typeof boards[number]["id"];
export const BOARD_ART_BUTTONS: Partial<Record<BoardId, Readonly<Record<string, number>>>> = artButtons;
