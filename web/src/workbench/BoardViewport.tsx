import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { ViewOptionsSlot } from "../components/board/viewOptionsSlot";
import { constrain, fitDrawing, fitInto, toSurface, zoomAt, type Point, type Scene, type View } from "./boardView";
import { movedId, placeConnectedComponents, type Moves } from "./componentsView";

const origin = { x: 0, y: 0 };
const identity = { ...origin, scale: 1 };
const toCentre = (point: Point, scale: number): View => ({ x: -point.x * scale, y: -point.y * scale, scale });
/** Below this scale the board and its components together are too small to operate. */
const MIN_JOINT_SCALE = 0.45;
const TOGGLE_HEIGHT = 48;
const LAYOUT = ".component, [data-wire]";

function gesture(points: Map<number, Point>) {
  const [a, b = a] = points.values();
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, distance: Math.hypot(a.x - b.x, a.y - b.y) };
}

export function BoardViewport({ board, inactive, children, views, moves }: { views: Map<string, View>; moves: Map<string, Moves>; board: string; inactive: boolean; children: ReactNode }) {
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
    const components = root.querySelector<HTMLElement>(".connected-components");
    const toggle = buttons.querySelector<HTMLElement>(".connected-components-toggle")!;
    const restore = buttons.querySelector<HTMLElement>(".layout-reset")!;
    const percent = buttons.querySelector("button.board-scale")!;
    const controller = new AbortController();
    const { signal } = controller;
    let view = identity;
    let width = 0, height = 0;
    let scene: Scene = { width: 0, height: 0, board: origin, components: origin };
    let key = board;
    let shown: "all" | "components" | "board" = "all";
    // What the user chose. Undefined follows the project and the room.
    let componentsOnly: boolean | undefined;
    let project: string | undefined;
    let center = origin;
    let fit = identity;
    let correction = 1;

    function draw(next: View, manual = true) {
      view = constrain(next, width, height, scene.width, scene.height);
      if (manual && scene.width && scene.height) views.set(key, view);
      const at = toSurface(view, scene.board);
      art.style.transform = `translate(${at.x}px, ${at.y}px) scale(${view.scale * correction})`;
      art.style.setProperty("--drawing-scale", String(view.scale * correction));
      if (status) {
        const grown = (view.scale * correction - 1) * art.offsetHeight / 2;
        status.style.transform = `translate(${at.x}px, ${at.y + grown}px)`;
      }
      if (components) {
        const p = toSurface(view, scene.components);
        components.style.transform = `translate(${p.x}px, ${p.y}px) scale(${view.scale})`;
      }
      const label = Math.round(view.scale * 100) + "%";
      if (percent.textContent !== label) percent.textContent = label;
      root.dispatchEvent(new Event("boardmove", { bubbles: true }));
    }

    function measure() {
      if (!root.clientWidth || !art.offsetHeight) return;
      const box = art.getBoundingClientRect();
      const bounds = root.getBoundingClientRect();
      const at = toSurface(view, scene.board);
      center = { x: box.left + box.width / 2 - at.x, y: box.top + box.height / 2 - at.y };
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
      correction = drawing.correction;
      scene = { ...drawing, board: origin, components: origin };
      key = board;
      fit = { ...origin, scale: drawing.fit };
      toggle.hidden = true;
      restore.hidden = true;
      if (components && !components.hidden) {
        components.style.left = center.x - bounds.left + "px";
        components.style.top = center.y - bounds.top + "px";
        root.removeAttribute("data-compact");
        const layout = `${board}+components:${components.dataset.layout ?? ""}`;
        let placed = placeConnectedComponents(art, components, drawing, false, moves.get(`${layout}:all`));
        const joint = fitInto(placed.content, width, height);
        const playable = components.querySelector("[data-control]") !== null;
        const whole = joint >= MIN_JOINT_SCALE ? "all" : "board";
        if (project !== components.dataset.view) componentsOnly = undefined;
        project = components.dataset.view;
        // Components that cannot be operated say nothing without their wires.
        shown = whole === "all" && !playable || !(componentsOnly ?? (whole === "board" || project === "components")) ? whole : "components";
        toggle.hidden = whole === "all" && !playable;
        toggle.textContent = shown === "components" ? (whole === "all" ? "Show wiring" : "Board") : "Components only";
        key = `${layout}:${shown}`;
        if (shown === "all") fit = toCentre(placed.content, Math.max(MIN_JOINT_SCALE, joint));
        else if (shown !== "components") {
          fit = toCentre(placed.board, drawing.fit);
        } else {
          root.setAttribute("data-compact", "");
          // Leave room for the button that brings the board back.
          const room = { width, height: height - TOGGLE_HEIGHT };
          placed = placeConnectedComponents(art, components, drawing, room, moves.get(key));
          fit = toCentre(placed.content, Math.max(0.5, fitInto(placed.content, room.width, room.height)));
          fit.y -= TOGGLE_HEIGHT / 2;
        }
        scene = placed;
        restore.hidden = !moves.get(key)?.size;
      }
      changes.takeRecords();
      draw(views.get(key) ?? fit, false);
    }
    const changes = new MutationObserver(records => {
      // An LED also replaces parts of the drawing, which moves nothing.
      if (records.some(({ type, addedNodes, removedNodes }) => type === "attributes" ||
        [...addedNodes, ...removedNodes].some(node => node instanceof Element && (node.matches(LAYOUT) || node.querySelector(LAYOUT))))) measure();
    });
    measure();
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(measure) : undefined;
    observer?.observe(root);
    observer?.observe(art);
    changes.observe(root, { attributes: true, childList: true, subtree: true, attributeFilter: ["viewBox", "data-pinout", "data-wire", "data-linked", "data-view", "data-x", "data-y", "data-layout", "hidden"] });

    function command(name: string) {
      switch (name) {
        case "+": case "=": draw(zoomAt(view, origin, 1.25)); break;
        case "-": draw(zoomAt(view, origin, 0.8)); break;
        case "0": views.delete(key); draw(fit, false); break;
        case "components": componentsOnly = shown !== "components"; measure(); break;
        case "layout": moves.delete(key); views.delete(key); measure(); break;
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
    /** The component or the board that a drag starting here moves. Undefined for the background. */
    function movable(target: Element): HTMLElement | undefined {
      if (!components || components.hidden || shown === "board") return undefined;
      const component = target.closest<HTMLElement>(".component");
      if (component || !art.contains(target)) return component ?? undefined;
      // Without background around the board, a drag has to move the view.
      const box = art.getBoundingClientRect();
      return box.width < width || box.height < height ? art : undefined;
    }
    function move(element: HTMLElement, x: number, y: number) {
      // Keep the view although the size of the scene changes.
      views.set(key, view);
      const moved: Moves = moves.get(key) ?? new Map();
      const from = moved.get(movedId(element)) ?? origin;
      moves.set(key, moved.set(movedId(element), { x: from.x + x / view.scale, y: from.y + y / view.scale }));
      measure();
    }

    root.addEventListener("keydown", e => {
      const arrow = ({ ArrowLeft: [-16, 0], ArrowRight: [16, 0], ArrowUp: [0, -16], ArrowDown: [0, 16] } as Record<string, [number, number]>)[e.key];
      const thing = arrow && e.shiftKey && movable(e.target as Element);
      if (thing) {
        e.preventDefault();
        move(thing, ...arrow);
        return;
      }
      // The arrow keys operate a joystick that has the focus.
      if (e.key.startsWith("Arrow") && (e.target as Element).closest(".connected-components")) return;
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
    let held: HTMLElement | undefined;
    let start = origin;
    root.addEventListener("pointerdown", e => {
      if (e.button > 1 || (e.target as Element).closest(".pico-board-footer, .component-pad button")) return;
      if (e.button === 1) e.preventDefault();
      if (!points.size) {
        start = { x: e.clientX, y: e.clientY };
        dragging = false;
        held = e.button === 0 ? movable(e.target as Element) : undefined;
      } else {
        dragging = true;
        held = undefined;
      }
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
      if (held) {
        move(held, after.x - before.x, after.y - before.y);
        return;
      }
      if (points.size === 1 && e.pointerType === "touch" && view.scale * scene.width <= width && view.scale * scene.height <= height) return;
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
      if (!(art.contains(target) || target.matches(".connected-components button")) || !target.matches(":focus-visible")) return;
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
      root.removeAttribute("data-compact");
      if (components) components.style.transform = "";
    };
  }, [board, inactive, views, moves]);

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
      <div className="connected-components-commands">
        <button data-command="layout" className="layout-reset" hidden>Reset layout</button>
        <button data-command="components" className="connected-components-toggle" hidden>Board</button>
      </div>
    </div>}
  </>;
}
