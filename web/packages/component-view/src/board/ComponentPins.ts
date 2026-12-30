import { createContext } from "react";
import type { PinMark } from "./headerSignal";

export const ComponentPins = createContext<ReadonlyMap<string, PinMark>>(new Map());
