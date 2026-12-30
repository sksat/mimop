import { useState } from "react";
import { createPortal } from "react-dom";
import type { BoardInputProps } from "./pinInput";
import type { SwitchBox } from "./BoardButton";

export function UsbSocket({ input, box, angle = 0 }: {
  input?: BoardInputProps; box: SwitchBox; angle?: number;
}) {
  const [anchor, setAnchor] = useState<DOMRect>();
  if (!input?.caps?.usb) return null;
  const [x, y, width, height] = box;
  const label = input.usbCable ? "Disconnect USB" : "Connect USB";
  const toggle = () => {
    if (input.enabled) input.onUsbCable?.(!input.usbCable);
  };
  return <g className="board-switch usb-socket" role="button" aria-label={label}
    aria-disabled={!input.enabled} aria-description={input.disabledReason} tabIndex={input.enabled ? 0 : -1}
    onMouseEnter={e => setAnchor(e.currentTarget.getBoundingClientRect())}
    onMouseLeave={() => setAnchor(undefined)}
    onFocus={e => setAnchor(e.currentTarget.getBoundingClientRect())}
    onBlur={() => setAnchor(undefined)}
    onClick={toggle} onKeyDown={e => {
      if (e.key === "Escape") setAnchor(undefined);
      if (e.key !== " " && e.key !== "Enter") return;
      e.preventDefault();
      if (!e.repeat) toggle();
    }}
    transform={`translate(${x} ${y}) rotate(${angle}) scale(${width / 100} ${height / 80})`}>
    <rect className="switch-target" x="-50" width="100" height="80" fill="transparent"
      stroke="transparent" vectorEffect="non-scaling-stroke" />
    {input.usbCable && <g stroke="#102234" strokeWidth="3" fill="#245e91">
      <path d="M0 22 V-39" strokeWidth="26" />
      <path d="M0 22 V-39" stroke="#478dbe" strokeWidth="18" />
      <rect x="-40" y="-12" width="80" height="48" rx="7" />
      <path d="M-25 1H25M-25 10H25M-25 19H25" stroke="#92cdec" />
    </g>}
    {anchor && createPortal(<span className="usb-hint" style={{
      left: Math.max(76, Math.min(innerWidth - 76, anchor.left + anchor.width / 2)),
      top: anchor.bottom + 40 < innerHeight ? anchor.bottom + 5 : anchor.top - 35,
    }}>{label}</span>, document.body)}
  </g>;
}
