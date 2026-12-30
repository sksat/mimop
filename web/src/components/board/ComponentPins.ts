import { createContext } from "react";
import { componentPins } from "../../connected/busComponents";

export const ComponentPins = createContext(componentPins([], []));
