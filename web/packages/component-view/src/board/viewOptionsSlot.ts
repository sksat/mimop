import { createContext } from "react";

/** Where the workbench shows how to draw the board, apart from the drawing itself. */
export const ViewOptionsSlot = createContext<HTMLElement | null>(null);
