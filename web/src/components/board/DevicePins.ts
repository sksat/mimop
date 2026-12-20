import { createContext } from "react";
import { devicePins } from "../../devices/busDevices";

export const DevicePins = createContext(devicePins([], []));
