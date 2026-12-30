import { use, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ViewOptionsSlot } from "./viewOptionsSlot";

export function ViewOptions({ children }: { children: ReactNode }) {
  const slot = use(ViewOptionsSlot);
  return slot ? createPortal(children, slot) : children;
}
