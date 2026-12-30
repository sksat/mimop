import { useLayoutEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";

export function BoardPanel({ target, label, close, children }: {
  target: SVGGElement; label: string; close: () => void; children: ReactNode;
}) {
  const panel = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = panel.current!;
    function position() {
      const box = (target.querySelector("rect") ?? target).getBoundingClientRect();
      const left = box.right + 10 + el.offsetWidth <= innerWidth ? box.right + 10 : box.left - el.offsetWidth - 10;
      const above = box.top - el.offsetHeight - 10;
      const top = left < 8 && above >= 8 ? above : box.top;
      el.style.setProperty("--pin-x", Math.max(8, Math.min(left, innerWidth - el.offsetWidth - 8)) + "px");
      el.style.setProperty("--pin-y", Math.max(8, Math.min(top, innerHeight - el.offsetHeight - 8)) + "px");
    }
    let frame = 0;
    function follow() {
      if (!frame) frame = requestAnimationFrame(() => {
        frame = 0;
        position();
      });
    }
    function dismiss() {
      close();
      target.focus({ preventScroll: true });
    }
    const activeTriggers = target.hasAttribute("data-gpio")
      ? '[data-gpio][role="button"], .board-zoom, [data-jack]'
      : '[data-gpio][role="button"]';
    function outside(event: MouseEvent) {
      const node = event.target as Element;
      if (!el.contains(node) && !target.contains(node) && !node.closest?.(activeTriggers)) dismiss();
    }
    function escape(event: KeyboardEvent) {
      if (event.key === "Escape") dismiss();
    }
    position();
    el.focus({ preventScroll: true });
    const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(position);
    observer?.observe(el);
    document.addEventListener("boardmove", follow);
    window.addEventListener("resize", position);
    window.addEventListener("scroll", position, true);
    document.addEventListener("click", outside);
    document.addEventListener("keydown", escape);
    return () => {
      if (frame) cancelAnimationFrame(frame);
      observer?.disconnect();
      document.removeEventListener("boardmove", follow);
      window.removeEventListener("resize", position);
      window.removeEventListener("scroll", position, true);
      document.removeEventListener("click", outside);
      document.removeEventListener("keydown", escape);
    };
  }, [target, close]);

  return createPortal(<div className="pin-panel" role="dialog" aria-label={label} tabIndex={-1} ref={panel}>
    {children}
  </div>, document.body);
}
