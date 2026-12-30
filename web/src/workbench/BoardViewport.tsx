import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { ViewOptionsSlot } from "../components/board/viewOptionsSlot";
import { constrain, fitDrawing, zoomAt, type Point, type View } from "./boardView";

const origin = { x: 0, y: 0 };
const identity = { ...origin, scale: 1 };

function gesture(points: Map<number, Point>) {
  const [a, b = a] = points.values();
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, distance: Math.hypot(a.x - b.x, a.y - b.y) };
}

export function BoardViewport({ board, inactive, children, views }: { views: Map<string, View>; board: string; inactive: boolean; children: ReactNode }) {
  const surface = useRef<HTMLDivElement>(null);
  const controls = useRef<HTMLDivElement>(null);
  const [slot, setSlot] = useState<HTMLElement | null>(null);

  useLayoutEffect(() => {
    const root = surface.current!;
    const drawingElement = root.querySelector<HTMLElement>(".pico-board-svg-wrapper");
    const buttons = controls.current;
    if (!drawingElement || !buttons || inactive) return;
    const art = drawingElement;
    const status = art.nextElementSibling as HTMLElement | null;
    const percent = buttons.querySelector("button.board-scale")!;
    const controller = new AbortController();
    const { signal } = controller;
    let view = identity;
    let width = 0, height = 0, artWidth = 0, artHeight = 0;
    let center = origin;
    let fit = identity;
    let correction = 1;

    function draw(next: View, manual = true) {
      view = constrain(next, width, height, artWidth, artHeight);
      if (manual && artWidth && artHeight) views.set(board, view);
      art.style.transform = `translate(${view.x}px, ${view.y}px) scale(${view.scale * correction})`;
      art.style.setProperty("--drawing-scale", String(view.scale * correction));
      if (status) {
        const grown = (view.scale * correction - 1) * art.offsetHeight / 2;
        status.style.transform = `translate(${view.x}px, ${view.y + grown}px)`;
      }
      const label = Math.round(view.scale * 100) + "%";
      if (percent.textContent !== label) percent.textContent = label;
      root.dispatchEvent(new Event("boardmove", { bubbles: true }));
    }

    function measure() {
      if (!root.clientWidth || !art.offsetHeight) return;
      const box = art.getBoundingClientRect();
      const bounds = root.getBoundingClientRect();
      center = { x: box.left + box.width / 2 - view.x, y: box.top + box.height / 2 - view.y };
      width = root.clientWidth;
      height = 2 * (center.y - bounds.top);
      const svg = art.querySelector<SVGSVGElement>("svg[viewBox]")!;
      const vb = svg.viewBox?.baseVal;
      const unit = vb ? Math.min(svg.clientWidth / vb.width, svg.clientHeight / vb.height) : 1;
      if (!unit || !Number.isFinite(unit)) return;
      const labels = Array.from(art.querySelectorAll("[data-pin-name]"));
      const fonts = labels.map(el => Number(el.getAttribute("font-size"))).sort((a, b) => a - b);
      const tag = Number(labels[0]?.parentElement?.querySelector("rect")?.getAttribute("height") ?? 0);
      const drawing = fitDrawing(width, unit, vb?.width ?? art.offsetWidth, vb?.height ?? art.offsetHeight,
        fonts[Math.floor(fonts.length / 2)], tag, svg.matches(".nucleo-144"));
      artWidth = drawing.width;
      artHeight = drawing.height;
      correction = drawing.correction;
      fit = { ...origin, scale: drawing.fit };
      draw(views.get(board) ?? fit, false);
    }
    measure();
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(measure) : undefined;
    observer?.observe(root);
    observer?.observe(art);
    const changes = new MutationObserver(measure);
    changes.observe(art, { attributes: true, subtree: true, attributeFilter: ["viewBox", "data-pinout"] });

    function command(key: string) {
      switch (key) {
        case "+": case "=": draw(zoomAt(view, origin, 1.25)); break;
        case "-": draw(zoomAt(view, origin, 0.8)); break;
        case "0": views.delete(board); draw(fit, false); break;
        case "reset": draw(identity); break;
        case "ArrowLeft": draw({ ...view, x: view.x - 32 }); break;
        case "ArrowRight": draw({ ...view, x: view.x + 32 }); break;
        case "ArrowUp": draw({ ...view, y: view.y - 32 }); break;
        case "ArrowDown": draw({ ...view, y: view.y + 32 }); break;
        default: return false;
      }
      return true;
    }
    buttons.addEventListener("click", e => command((e.target as HTMLElement).dataset.command ?? ""), { signal });
    root.addEventListener("keydown", e => {
      if (!e.ctrlKey && !e.metaKey && command(e.key)) e.preventDefault();
    }, { signal });
    root.addEventListener("wheel", e => {
      e.preventDefault();
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? height : 1;
      // Browsers report a trackpad pinch as small steps with Ctrl.
      const delta = e.deltaY * unit * (e.ctrlKey ? 4 : 1);
      draw(zoomAt(view, { x: e.clientX - center.x, y: e.clientY - center.y }, Math.exp(-Math.max(-120, Math.min(120, delta)) / 400)));
    }, { signal, passive: false });

    const points = new Map<number, Point>();
    let dragging = false;
    let start = origin;
    root.addEventListener("pointerdown", e => {
      if (e.button > 1 || (e.target as Element).closest(".pico-board-footer")) return;
      if (e.button === 1) e.preventDefault();
      if (!points.size) {
        start = { x: e.clientX, y: e.clientY };
        dragging = false;
      } else dragging = true;
      points.set(e.pointerId, { x: e.clientX, y: e.clientY });
    }, { signal });
    window.addEventListener("pointermove", e => {
      if (!points.has(e.pointerId)) return;
      if (!dragging && Math.hypot(e.clientX - start.x, e.clientY - start.y) < 5) return;
      const before = gesture(points);
      points.set(e.pointerId, { x: e.clientX, y: e.clientY });
      const after = gesture(points);
      dragging = true;
      if (root.hasPointerCapture?.(e.pointerId) === false && e.buttons) root.setPointerCapture(e.pointerId);
      if (points.size === 1 && e.pointerType === "touch" && view.scale * artWidth <= width && view.scale * artHeight <= height) return;
      const next = before.distance ? zoomAt(view, { x: before.x - center.x, y: before.y - center.y }, after.distance / before.distance) : view;
      draw({ ...next, x: next.x + after.x - before.x, y: next.y + after.y - before.y });
    }, { signal });
    for (const event of ["pointerup", "pointercancel"] as const) {
      window.addEventListener(event, e => points.delete(e.pointerId), { signal });
    }
    window.addEventListener("blur", () => points.clear(), { signal });
    root.addEventListener("click", e => {
      if (dragging && e.detail && !(e.target as Element).closest(".pico-board-footer")) {
        e.preventDefault();
        e.stopPropagation();
      }
    }, { capture: true, signal });
    root.addEventListener("focusin", e => {
      const target = e.target as Element;
      if (!art.contains(target) || !target.matches(":focus-visible")) return;
      const box = target.getBoundingClientRect();
      if (Math.abs(box.x + box.width / 2 - center.x) + box.width / 2 > width / 2 ||
          Math.abs(box.y + box.height / 2 - center.y) + box.height / 2 > height / 2) {
        draw({ ...view, x: view.x + center.x - box.x - box.width / 2, y: view.y + center.y - box.y - box.height / 2 });
      }
    }, { signal });
    return () => {
      controller.abort();
      observer?.disconnect();
      changes.disconnect();
      art.style.transform = "";
      if (status) status.style.transform = "";
    };
  }, [board, inactive, views]);

  return <>
    <div ref={surface} className="board-scroll" inert={inactive} tabIndex={0} role="region" aria-label="Board drawing">
      <ViewOptionsSlot value={slot}>{children}</ViewOptionsSlot>
    </div>
    {!inactive && <div ref={controls} className="board-zoom">
      <div ref={setSlot} className="board-view-options" />
      <button data-command="-" className="zoom-step" aria-label="Zoom out">−</button>
      <button data-command="reset" className="board-scale" title="Reset to 100%">100%</button>
      <button data-command="+" className="zoom-step" aria-label="Zoom in">+</button>
      <button data-command="0">Fit</button>
    </div>}
  </>;
}
