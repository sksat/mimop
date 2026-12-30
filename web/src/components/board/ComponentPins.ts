import { createContext } from "react";
import { componentPins } from "../../connected/busDevices";

export const ComponentPins = createContext(componentPins([], []));
